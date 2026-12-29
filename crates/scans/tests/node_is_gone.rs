//! The Node server, Prisma and the proxy to them are history: only history names them.
use std::fs;

use brightboost_scans::{files, root};
use regex::Regex;

const NAMES: &str = r#"(?i:prisma)|backend/|\bNODE_(?:UPSTREAM|ROUTES)\b|Dockerfile\.(?:backend|frontend)|docker-compose|\bExpress (?:app|backend|server)\b|["']express["']"#;

/// Where the names stay, each with its reason. A path, or a folder with its `/`.
const HISTORY: [(&str, &str); 16] = [
    ("port/", "the record of the port"),
    ("docs/port/", "the record of the port"),
    (
        "docs/games/",
        "designs, dated: each says how its game was planned on Node",
    ),
    (
        "docs/pilot/pilot-readiness.md",
        "a dated audit of the Node server",
    ),
    (
        "crates/server/README.md",
        "says which behavior of Express and Prisma is kept, and why",
    ),
    ("crates/scans/README.md", "names this rule"),
    ("crates/parity/", "compares with the last Node server"),
    ("crates/tools/", "builds and starts the last Node server"),
    (".github/workflows/parity.yml", "runs that comparison"),
    ("crates/engine/oracle/", "asks two kept files of Node"),
    (
        "crates/server/tests/",
        "goldens recorded from Node; databases Prisma built",
    ),
    (
        "crates/server/src/release.rs",
        "takes over a database Prisma built",
    ),
    (".sqlx/", "the queries of release.rs"),
    (
        "crates/server/src/schema.rs",
        "leaves Prisma's table out of the comparison",
    ),
    (
        "crates/server/src/db.rs",
        "drops the URL parameters only Prisma knows",
    ),
    ("crates/scans/tests/", "this rule and the kept files"),
];

fn is_under(file: &str, path: &str) -> bool {
    file == path || (path.ends_with('/') && file.starts_with(path))
}

/// What is wrong, given files as (path, text). In Rust a comment may say which behavior of Node a
/// line keeps, because that is its reason.
fn problems(sources: &[(String, String)], except: impl Fn(&str) -> bool) -> Vec<String> {
    let names = Regex::new(NAMES).expect("a constant pattern");
    let mut out = Vec::new();
    for (file, text) in sources.iter().filter(|(file, _)| !except(file)) {
        for (number, line) in text.lines().enumerate() {
            let comment = line.trim_start().starts_with("//");
            let said = match file.ends_with(".rs") {
                true if comment => "",
                true => line.split(" // ").next().unwrap_or(line),
                false => line,
            };
            if let Some(name) = names.find(said) {
                out.push(format!("{file}:{}: {}", number + 1, name.as_str()));
            }
        }
    }
    out
}

fn is_history(file: &str) -> bool {
    HISTORY.iter().any(|(path, _)| is_under(file, path))
}

/// The exceptions without which nothing would be reported.
fn unneeded<'a>(history: &[(&'a str, &str)], sources: &[(String, String)]) -> Vec<&'a str> {
    let paths = history.iter().map(|(path, _)| *path);
    paths
        .filter(|path| problems(sources, |file| !is_under(file, path)).is_empty())
        .collect()
}

fn repository() -> Vec<(String, String)> {
    let read = |file: String| {
        let text = fs::read_to_string(root().join(&file)).ok()?;
        Some((file, text))
    };
    files().into_iter().filter_map(read).collect()
}

#[test]
fn only_history_names_the_node_server() {
    let problems = problems(&repository(), is_history);
    assert!(problems.is_empty(), "\n{}", problems.join("\n"));
}

#[test]
fn every_exception_is_still_needed() {
    let sources = repository();
    assert_eq!(unneeded(&HISTORY, &sources), Vec::<&str>::new());
    let planted = [
        HISTORY[0],
        ("crates/shared/", "planted"),
        ("gone.rs", "planted"),
    ];
    assert_eq!(unneeded(&planted, &sources), ["crates/shared/", "gone.rs"]);
}

#[test]
fn a_planted_name_is_reported() {
    let source = |file: &str, text: &str| (file.to_owned(), text.to_owned());
    let planted = [
        source(
            "a.ts",
            "import x from \"express\";\n// express and nothing else",
        ),
        source("b.yml", "ok\nrun: npx prisma generate"),
        source("scripts/c.mjs", "cd backend/src"),
        source(
            "crates/server/src/d.rs",
            "// as Prisma does\nvar(\"NODE_UPSTREAM\") // x",
        ),
        source("crates/server/src/e.rs", "(\"http://a\", \"NODE_ROUTES\")"),
        source("package.json", "docker-compose up; -f Dockerfile.backend"),
        source("crates/server/src/release.rs", "\"_prisma_migrations\""),
        source("docs/port/PLAN.md", "Prisma"),
        source("SETUP.md", "Run\n`npx prisma db seed`"),
        source("docs/ops/runbook.md", "in `backend/src/utils/staff.ts`"),
    ];
    assert_eq!(
        problems(&planted, is_history),
        [
            "a.ts:1: \"express\"",
            "b.yml:2: prisma",
            "scripts/c.mjs:1: backend/",
            "crates/server/src/d.rs:2: NODE_UPSTREAM",
            "crates/server/src/e.rs:1: NODE_ROUTES",
            "package.json:1: docker-compose",
            "SETUP.md:2: prisma",
            "docs/ops/runbook.md:1: backend/",
        ]
    );
}
