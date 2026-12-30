//! The client's files: which one an address gets, as recorded from nginx (`golden/pages.mjs`), and how it is
//! sent, as recorded from Node (`golden/files.mjs`).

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
use brightboost_server::http::files::{Files, pack};
use brightboost_server::http::policy;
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

/// nginx sends these too. Nothing that a client needs has such a name.
const HIDDEN: [&str; 2] = ["/.env", "/games/x/Build/.gitkeep"];
/// Of the addresses that Node answers, those where it sends the file that nginx sends too.
const SENT_ALIKE: usize = 108;

/// The pages that every build has.
const PAGES: [(&str, &str); 3] = [
    ("index.html", "home"),
    ("app-shell.html", "app"),
    ("404.html", "missing"),
];

/// A folder that goes with the test.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("client-{name}-{}", std::process::id()));
        fs::create_dir_all(&path).expect("a folder");
        Self(path)
    }

    /// One with the pages of a build in `below`.
    fn with_pages(name: &str, below: &str) -> Self {
        let folder = Self::new(name);
        for (page, text) in PAGES {
            folder.write(&format!("{below}{page}"), text, 1);
        }
        folder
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

fn recorded(name: &str) -> Value {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden");
    let text = fs::read_to_string(folder.join(name)).expect("the recording");
    serde_json::from_str(&text).expect("JSON")
}

/// The files of the recordings.
fn recorded_client(name: &str, golden: &Value) -> Folder {
    let folder = Folder::with_pages(name, "");
    let written = golden["written"].as_u64().expect("a time");
    for (name, text) in golden["files"].as_object().expect("files") {
        folder.write(name, text.as_str().expect("text"), written);
    }
    folder
}

#[tokio::test]
async fn an_address_gets_the_page_that_nginx_gave_it() {
    let golden = recorded("files.json");
    let folder = recorded_client("pages", &golden);
    let app = app(&folder.0);
    let mut wrong = Vec::new();
    for (target, page) in recorded("pages.json").as_object().expect("addresses") {
        let page = page.as_array().expect("a status and a file");
        let (status, page) = (page[0].as_u64().expect("a status"), page[1].as_str());
        let (got, headers, body) = ask(&app, "GET", target, &serde_json::json!({})).await;
        // nginx refuses an address that no file can have, with a page of its own.
        if status == 400 {
            if !got.is_client_error() {
                wrong.push(format!("{target}: {got}"));
            }
            continue;
        }
        let (status, page) = if HIDDEN.contains(&target.as_str()) {
            (404, Some("404.html"))
        } else {
            (status, page)
        };
        let page = page.expect("a file or a place");
        let as_expected = if status == 301 {
            headers.get("location").is_some_and(|to| to == page)
        } else {
            let own = PAGES.iter().find(|(name, _)| *name == page);
            let own = own.map(|(_, text)| *text);
            let text = golden["files"][page].as_str().or(own).expect(page);
            body == text.as_bytes()
        };
        if u64::from(got.as_u16()) != status || !as_expected {
            wrong.push(format!("{target}: {got}, not {status} with {page}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[tokio::test]
async fn a_file_is_sent_as_node_sends_it() {
    let golden = recorded("files.json");
    let pages = recorded("pages.json");
    let files = golden["files"].as_object().expect("files");
    let folder = recorded_client("golden", &golden);
    let told = pack(&folder.0).expect("packed");
    assert!(told.contains(" files: "), "{told}");
    let app = app(&folder.0);

    let mut wrong = Vec::new();
    let mut alike = 0;
    let rows = golden["rows"].as_array().expect("rows");
    for row in rows {
        let [method, target, asked, status, sent, body] = &row.as_array().expect("a row")[..]
        else {
            panic!("a row of another shape: {row}");
        };
        let (method, target) = (method.as_str().expect("one"), target.as_str().expect("one"));
        let mut want = texts(&golden["every"]);
        want.extend(texts(sent));
        let is_read = matches!(method, "GET" | "HEAD");
        if is_read && !target.starts_with("/api/nothing") {
            // The file that Node took: its tag names it, also where the answer has no body.
            let file = files.keys().find(|name| {
                want.get("etag") == Some(&tag_of(files, name, &golden["written"]))
                    && pages[target] == serde_json::json!([200, name])
            });
            let Some(file) = file else { continue };
            alike += 1;
            want.insert("content-security-policy".to_owned(), policy::client(&[]));
            if file.starts_with("assets/") {
                let forever = "public, max-age=31536000, immutable";
                want.insert("cache-control".to_owned(), forever.to_owned());
            }
        }
        let (got, headers, bytes) = ask(&app, method, target, asked).await;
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
    assert_eq!(alike, SENT_ALIKE);
}

/// `ETag` as Node makes it, of what is in a file and when it was written.
fn tag_of(files: &serde_json::Map<String, Value>, name: &str, written: &Value) -> String {
    let size = files[name].as_str().expect("text").len();
    format!("W/\"{size:x}-{:x}\"", written.as_u64().expect("a time"))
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
    let folder = Folder::with_pages("inside", "dist/");
    folder.write("secret.txt", "outside", 1);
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
        let (status, _, body) = ask(&app, "GET", target, &serde_json::json!({})).await;
        assert_eq!(
            (status, &body[..]),
            (StatusCode::NOT_FOUND, &b"missing"[..]),
            "{target}"
        );
    }
}

/// Node would compress it, and a player that asked for these bytes would get others.
#[tokio::test]
async fn a_part_is_never_compressed() {
    let folder = Folder::with_pages("part", "");
    let text = "0123456789".repeat(500);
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

/// Vite names a file in `assets` after what is in it. Any other can change under its name.
#[tokio::test]
async fn only_a_file_named_after_its_content_is_kept() {
    let folder = Folder::with_pages("kept", "");
    for name in [
        "assets/app-1a2b.js",
        "logo.png",
        "games/x/Build/x.loader.js",
    ] {
        folder.write(name, "x", 1);
    }
    let app = app(&folder.0);
    for (target, kept) in [
        ("/assets/app-1a2b.js", "public, max-age=31536000, immutable"),
        ("/assets/gone-1a2b.js", "public, max-age=0"),
        ("/logo.png", "public, max-age=0"),
        ("/games/x/Build/x.loader.js", "public, max-age=0"),
        ("/", "public, max-age=0"),
    ] {
        let (_, headers, _) = ask(&app, "GET", target, &serde_json::json!({})).await;
        assert_eq!(headers["cache-control"], kept, "{target}");
    }
}

/// A build without the page of the app would show the front page to everybody who signs in.
#[test]
fn a_client_without_its_pages_is_no_client() {
    let folder = Folder::new("half");
    folder.write("index.html", "home", 1);
    let error = Files::open(&folder.0).expect_err("two pages are missing");
    assert!(
        error.ends_with("app-shell.html is missing: `npm run build`"),
        "{error}"
    );
}

/// The scripts in the pages themselves may run, and no other.
#[tokio::test]
async fn the_policy_names_the_scripts_of_the_pages() {
    let folder = Folder::with_pages("policy", "");
    let page = "<script>alert(1)</script>";
    folder.write("app-shell.html", page, 1);
    folder.write("es/index.html", page, 1);
    folder.write("report.html", "<script>alert(2)</script>", 1);
    let app = app(&folder.0);
    let (_, headers, _) = ask(&app, "GET", "/", &serde_json::json!({})).await;
    let policy = headers["content-security-policy"].to_str().expect("text");
    let hash = "'sha256-bhHHL3z2vDgxUt0W3dWQOrprscmda2Y5pLsLg4GF+pI='";
    assert_eq!(policy.matches("sha256").count(), 1);
    assert!(policy.contains(hash), "{policy}");
    let (_, headers, _) = ask(&app, "GET", "/health", &serde_json::json!({})).await;
    let policy = headers["content-security-policy"].to_str().expect("text");
    assert!(
        !policy.contains("wasm"),
        "the API's stays as it is: {policy}"
    );
}
