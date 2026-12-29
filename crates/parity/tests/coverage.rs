//! The coverage report on a small server: branches taken, missed and explained, of a read and a write.
use std::{
    fs,
    io::Write as _,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use brightboost_parity::{Result, ledger::node_binary};

const SERVER: &str = r#""use strict";
const handler = (req, res) => {
    if (req.query.a)
        res.end("a");
    const both = req.query.a && req.query.b;
    return pick(both, undefined);
};
function pick(value, other = "none") {
    return value ? value : other;
}
app.get("/x", auth, handler);
app.post("/x", auth, (req, res) => { res.end("posted"); });
app.listen(1, () => { console.log("only where it starts"); });
"#;

/// `app` calls the first handler with these queries, and the second one if `posts`.
fn covered_by(
    dir: &Path,
    queries: &str,
    posts: bool,
    unreached: &str,
    more_routes: &str,
) -> Result<(bool, String)> {
    let src = dir.join("backend/dist/src");
    fs::create_dir_all(&src)?;
    fs::write(dir.join("package.json"), "{}")?;
    fs::write(src.join("server.js"), SERVER)?;
    fs::write(dir.join("unreached.json"), unreached)?;
    fs::write(
        dir.join("start.cjs"),
        format!(
            "globalThis.auth = () => 0;
             globalThis.app = {{ get: (_p, _a, h) => {{
               for (const query of {queries}) console.log(h({{ query }}, {{ end() {{}} }}));
             }}, post: (_p, _a, h) => {{ if ({posts}) h({{}}, {{ end() {{}} }}); }}, listen() {{}} }};
             require('./backend/dist/src/server.js');"
        ),
    )?;
    let coverage = dir.join("v8");
    let _ = fs::remove_dir_all(&coverage);
    let here = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("branches");
    let run = Command::new(node_binary()?)
        .arg("-r")
        .arg(here.join("hook.cjs"))
        .arg(dir.join("start.cjs"))
        .env("NODE_V8_COVERAGE", &coverage)
        .env("PARITY_COVERAGE_ROOT", dir)
        .output()?;
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    // The rewritten file still returns what the original does.
    assert!(String::from_utf8_lossy(&run.stdout).starts_with("none\n"));
    let mut report = Command::new(node_binary()?)
        .arg(here.join("report.mjs"))
        .args([dir, &coverage, &dir.join("unreached.json")])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let routes = format!(
        r#"[{{ "method": "GET", "path": "/x", "source": "backend/src/server.ts" }},
            {{ "method": "POST", "path": "/x", "source": "backend/src/server.ts" }}{more_routes}]"#
    );
    report
        .stdin
        .take()
        .ok_or("no input")?
        .write_all(routes.as_bytes())?;
    let out = report.wait_with_output()?;
    Ok((
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    ))
}

#[test]
#[ignore = "needs Node 20 and the Node server's packages (`cargo bright node`); parity.yml runs it"]
fn a_branch_is_missed_until_a_request_takes_it() -> Result<()> {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let dir = std::env::temp_dir().join(format!("parity-coverage-{}", std::process::id()));
    fs::create_dir_all(&dir)?;
    let dir = dir.canonicalize()?;
    // The report takes its parser from the packages of the server that it measures.
    let node = std::env::var_os("BB_NODE_ROOT")
        .map_or_else(|| repository.join("target/node-final"), PathBuf::from);
    std::os::unix::fs::symlink(
        node.join("node_modules").canonicalize()?,
        dir.join("node_modules"),
    )?;

    let (good, text) = covered_by(&dir, "[{}]", false, "[]", "")?;
    assert!(!good);
    for missed in [
        "server.js:3 if",
        "server.js:5 && right side",
        "server.js:9 ? yes",
        "server.js:12 called",
    ] {
        assert!(text.contains(missed), "{missed} is not in\n{text}");
    }
    assert!(!text.contains("server.js:13"), "{text}");

    let (good, text) = covered_by(&dir, "[{}, { a: 1, b: 2 }]", true, "[]", "")?;
    assert!(good, "{text}");

    // Taken by the first request, so the explanation is out of date.
    let stale = r#"[{ "file": "server.js", "branch": "else", "line": "if (req.query.a)", "reason": "never" }]"#;
    let (good, text) = covered_by(&dir, "[{}, { a: 1, b: 2 }]", true, stale, "")?;
    assert!(!good && text.contains("covered or gone"), "{text}");

    // An explained branch is not a problem.
    let known = r#"[
      { "file": "server.js", "branch": "if", "line": "if (req.query.a)", "reason": "why" },
      { "file": "server.js", "branch": "&& right side", "line": "const both = req.query.a && req.query.b;", "reason": "why" },
      { "file": "server.js", "branch": "? yes", "line": "return value ? value : other;", "reason": "why" }]"#;
    let (good, text) = covered_by(&dir, "[{}]", true, known, "")?;
    assert!(good, "{text}");

    // A route of the ledger that no handler serves was not measured.
    let other = r#", { "method": "PUT", "path": "/x", "source": "backend/src/server.ts" }"#;
    let (good, text) = covered_by(&dir, "[{}, { a: 1, b: 2 }]", true, "[]", other)?;
    assert!(
        !good && text.contains("no handler found for PUT /x"),
        "{text}"
    );
    fs::remove_dir_all(&dir)?;
    Ok(())
}
