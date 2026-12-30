//! The client's files: every answer recorded from Node (`golden/files.mjs`), given again.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode};
use brightboost_server::app::{App, handle};
use brightboost_server::config::{Config, Mode};
use brightboost_server::db::Db;
use brightboost_server::http::files::pack;
use http_body_util::BodyExt;
use serde_json::Value;

/// What the clock and the connection decide.
const CHANCE: [&str; 6] = [
    "connection",
    "date",
    "keep-alive",
    "ratelimit-remaining",
    "ratelimit-reset",
    "transfer-encoding",
];

/// A folder that goes with the test.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("client-{name}-{}", std::process::id()));
        fs::create_dir_all(&path).expect("a folder");
        Self(path)
    }

    fn write(&self, name: &str, text: &str, written_ms: u64) {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().expect("a folder")).expect("its folder");
        fs::write(&path, text).expect("a file");
        let file = fs::File::options().append(true).open(&path);
        let when = UNIX_EPOCH + Duration::from_millis(written_ms);
        file.and_then(|f| f.set_modified(when)).expect("its date");
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).expect("removed");
    }
}

fn app(client: &Path) -> Arc<App> {
    let config = Config {
        mode: Mode::Production,
        // Nothing listens on port 1.
        database_url: "postgres://nobody@127.0.0.1:1/none".to_owned(),
        session_secret: "a-test-secret".to_owned(),
        origins: vec!["https://brightboost.org".to_owned()],
        client: Some(client.to_owned()),
        ..Config::default()
    };
    let pool = Db::new(&config.database_url, Duration::from_millis(50)).expect("a lazy pool");
    App::new(config, pool).expect("an app")
}

type Answer = (StatusCode, HeaderMap, Vec<u8>);

async fn ask(app: &Arc<App>, method: &str, target: &str, headers: &Value) -> Answer {
    let mut request = Request::builder()
        .method(method)
        .uri(target)
        .header("host", "bright.test");
    for (name, value) in headers.as_object().expect("headers") {
        request = request.header(name, value.as_str().expect("text"));
    }
    let request = request.body(Body::empty()).expect(target);
    let answer = handle(app.clone(), IpAddr::V4(Ipv4Addr::LOCALHOST), request).await;
    let (head, body) = answer.into_parts();
    let body = body.collect().await.expect("a body").to_bytes();
    (head.status, head.headers, body.to_vec())
}

fn unpacked(encoding: Option<&str>, body: &[u8]) -> Vec<u8> {
    let mut plain = Vec::new();
    match encoding {
        Some("br") => brotli::Decompressor::new(body, body.len().max(1)).read_to_end(&mut plain),
        Some("gzip") => flate2::read::GzDecoder::new(body).read_to_end(&mut plain),
        None => body.take(u64::MAX).read_to_end(&mut plain),
        Some(other) => panic!("nobody asked for {other}"),
    }
    .expect("what the header says it is");
    plain
}

fn texts(headers: &Value) -> BTreeMap<String, String> {
    let headers = headers.as_object().expect("headers");
    let text = |v: &Value| v.as_str().expect("text").to_owned();
    headers.iter().map(|(k, v)| (k.clone(), text(v))).collect()
}

#[tokio::test]
async fn the_client_is_served_as_node_serves_it() {
    let golden =
        fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/files.json"));
    let golden: Value = serde_json::from_str(&golden.expect("the recording")).expect("JSON");
    let files = golden["files"].as_object().expect("files");
    let folder = Folder::new("golden");
    let written = golden["written"].as_u64().expect("a time");
    for (name, text) in files {
        folder.write(name, text.as_str().expect("text"), written);
    }
    let told = pack(&folder.0).expect("packed");
    assert!(told.contains(" files: "), "{told}");
    let app = app(&folder.0);

    let mut wrong = Vec::new();
    let rows = golden["rows"].as_array().expect("rows");
    for row in rows {
        let [method, target, asked, status, sent, body] = &row.as_array().expect("a row")[..]
        else {
            panic!("a row of another shape: {row}");
        };
        let (method, target) = (method.as_str().expect("one"), target.as_str().expect("one"));
        let (got, headers, bytes) = ask(&app, method, target, asked).await;
        let mut want = texts(&golden["every"]);
        want.extend(texts(sent));
        let mut have: BTreeMap<String, String> = headers
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_str().expect("text").to_owned()))
            .collect();
        let encoding = have.get("content-encoding").cloned();
        // For a client that knows deflate alone, a file travels as it is.
        if want.get("content-encoding").is_some_and(|e| e == "deflate") {
            want.remove("content-encoding");
            want.insert("content-length".to_owned(), bytes.len().to_string());
        }
        // Node announces an empty body as one of unknown length, and an empty 204,
        // which has none, as one of length 0.
        if bytes.is_empty() && !want.contains_key("content-length") {
            have.remove("content-length");
        }
        if got == StatusCode::NO_CONTENT {
            want.remove("content-length");
        }
        for name in CHANCE {
            want.remove(name);
            have.remove(name);
        }
        let body = match body {
            Value::Object(file) => &files[file["file"].as_str().expect("a name")],
            body => body,
        };
        // The recording holds bytes, one a character.
        let text = body.as_str().expect("text");
        let is_file = row[5].is_object();
        let body: Vec<u8> = if is_file {
            text.as_bytes().to_vec()
        } else {
            text.chars()
                .map(|c| u8::try_from(u32::from(c)).expect("a byte"))
                .collect()
        };
        let plain = unpacked(encoding.as_deref(), &bytes);
        let mut problems = Vec::new();
        if Some(u64::from(got.as_u16())) != status.as_u64() {
            problems.push(format!("{got}, not {status}"));
        }
        for name in want.keys().chain(have.keys()).collect::<BTreeSet<_>>() {
            let (want, have) = (want.get(name), have.get(name));
            if want != have {
                problems.push(format!("{name}: {have:?}, not {want:?}"));
            }
        }
        if body != plain {
            let text = String::from_utf8_lossy;
            problems.push(format!("{:?}, not {:?}", text(&plain), text(&body)));
        }
        if !problems.is_empty() {
            wrong.push(format!(
                "{method} {target} {asked}\n  {}",
                problems.join("\n  ")
            ));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} of {}:\n{}",
        wrong.len(),
        rows.len(),
        wrong.join("\n")
    );
}

#[tokio::test]
async fn without_a_client_the_server_answers_the_api_alone() {
    let folder = Folder::new("empty");
    let app = app(&folder.0);
    let (status, _, body) = ask(&app, "GET", "/", &serde_json::json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, br#"{"status":"ok","service":"backend"}"#);
    let (status, ..) = ask(&app, "GET", "/teacher", &serde_json::json!({})).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn nothing_outside_the_folder_is_ever_served() {
    let folder = Folder::new("inside");
    folder.write("secret.txt", "outside", 1);
    folder.write("dist/index.html", "home", 1);
    folder.write("dist/.packed/index.html.br", "packed", 1);
    let app = app(&folder.0.join("dist"));
    for target in [
        "/../secret.txt",
        "/%2e%2e/secret.txt",
        "/..%2fsecret.txt",
        "/x/../../secret.txt",
        "/%2e%2e%2f%2e%2e%2fsecret.txt",
        "/.packed/index.html.br",
        "//secret.txt",
    ] {
        let (_, _, body) = ask(&app, "GET", target, &serde_json::json!({})).await;
        assert_eq!(body, b"home", "{target}");
    }
}

/// Node would compress it, and a player that asked for these bytes would get others.
#[tokio::test]
async fn a_part_is_never_compressed() {
    let folder = Folder::new("part");
    let text = "0123456789".repeat(500);
    folder.write("index.html", "home", 1);
    folder.write("game.js", &text, 1);
    pack(&folder.0).expect("packed");
    let app = app(&folder.0);
    let whole = serde_json::json!({ "accept-encoding": "br" });
    let (_, headers, _) = ask(&app, "GET", "/game.js", &whole).await;
    assert_eq!(headers["content-encoding"], "br");
    let part = serde_json::json!({ "accept-encoding": "br", "range": "bytes=1005-3004" });
    let (status, headers, body) = ask(&app, "GET", "/game.js", &part).await;
    assert_eq!(status, StatusCode::PARTIAL_CONTENT);
    assert!(!headers.contains_key("content-encoding"));
    assert_eq!(headers["content-length"], "2000");
    assert_eq!(headers["content-range"], "bytes 1005-3004/5000");
    assert_eq!(body, &text.as_bytes()[1005..3005]);
}
