//! `docs/repository-secrets.md` names every environment variable the code reads, and nothing else.
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
};

use brightboost_scans::{files, root};
use regex::Regex;

const PAGE: &str = "docs/repository-secrets.md";

/// Set by the system, the shell, GitHub or Vite, never by us.
const PROVIDED: [&str; 14] = [
    "BASH_SOURCE",
    "DEV",
    "GITHUB_BASE_REF",
    "GITHUB_ENV",
    "GITHUB_OUTPUT",
    "GITHUB_TOKEN",
    "HOME",
    "LOCALAPPDATA",
    "MODE",
    "PATH",
    "PIPESTATUS",
    "PROD",
    "PROGRAMFILES",
    "TMPDIR",
];

/// Read from the environment, but not settings anybody chooses.
const NOT_SETTINGS: [(&str, &str); 5] = [
    (
        "PARITY_COVERAGE_ROOT",
        "the harness passes it to the server it starts",
    ),
    ("SID", "a browser spec passes it to its own child process"),
    (
        "CYPRESS_E3_STUDENT_TOKEN",
        "a browser spec stores it for its next step",
    ),
    (
        "CYPRESS_E3_STUDENT_USER",
        "a browser spec stores it for its next step",
    ),
    (
        "BB_VITEST_PATH_HAS_SPACE",
        "vitest.workspace.ts asks to keep it out of these tables",
    ),
];

/// Tests set what they read, and the Unity projects are built elsewhere.
fn skipped(file: &str) -> bool {
    file.contains("__tests__/")
        || file.contains(".test.")
        || file.starts_with("unity-")
        || file.starts_with("crates/scans/")
}

struct Readers {
    script: Vec<Regex>,
    destructured: Regex,
    cypress: Regex,
    rust: Vec<Regex>,
    prisma: Regex,
    workflow: Regex,
    shell: Regex,
    assigned: Regex,
    name: Regex,
}

impl Readers {
    fn new() -> Self {
        let r = |p: &str| Regex::new(p).expect("a constant pattern");
        Self {
            script: vec![
                r(r"(?:process|import\.meta(?: as any\))?)\.env\??\.([A-Z][A-Z0-9_]*)\b"),
                r(r#"process\.env\[["']([A-Z][A-Z0-9_]*)["']\]"#),
                // const ALLOW_PRODUCTION_ENV = "SEED_ALLOW_PRODUCTION"; … env[ALLOW_PRODUCTION_ENV]
                r(r#"_ENV = "([A-Z][A-Z0-9_]*)""#),
            ],
            destructured: r(r"\{([^{}]*)\}\s*=\s*(?:process|import\.meta)\.env\b"),
            cypress: r(r#"Cypress\.env\(\s*["']([A-Z][A-Z0-9_]*)["']"#),
            rust: vec![
                r(r#"env::var(?:_os)?\(\s*"([A-Z][A-Z0-9_]*)""#),
                r(r#"or_env\(\s*"[^"]*",\s*"([A-Z][A-Z0-9_]*)""#),
            ],
            prisma: r(r#"env\("([A-Z][A-Z0-9_]*)"\)"#),
            workflow: r(r"\b(?:secrets|vars)\.([A-Z][A-Z0-9_]*)"),
            shell: r(r"\$\{?([A-Z][A-Z0-9_]{2,})\b"),
            assigned: r(r"(?m)(?:^|[\s;(])([A-Z][A-Z0-9_]*)="),
            name: r(r"\b[A-Z][A-Z0-9_]*\b"),
        }
    }

    /// The variables one file reads.
    fn read_by(&self, file: &str, text: &str) -> BTreeSet<String> {
        let all =
            |r: &Regex| -> Vec<String> { r.captures_iter(text).map(|c| c[1].to_owned()).collect() };
        let mut out = BTreeSet::new();
        match file.rsplit('.').next() {
            Some("ts" | "tsx" | "js" | "mjs" | "cjs" | "jsx" | "html") => {
                self.script.iter().for_each(|r| out.extend(all(r)));
                for inside in all(&self.destructured) {
                    out.extend(self.name.find_iter(&inside).map(|m| m.as_str().to_owned()));
                }
                // Cypress takes the prefix off what it reads from the environment.
                out.extend(
                    all(&self.cypress)
                        .into_iter()
                        .map(|n| format!("CYPRESS_{n}")),
                );
            }
            Some("rs") => self.rust.iter().for_each(|r| out.extend(all(r))),
            Some("prisma") => out.extend(all(&self.prisma)),
            Some("yml" | "yaml") => out.extend(all(&self.workflow)),
            Some("sh") => {
                let own = all(&self.assigned);
                out.extend(all(&self.shell).into_iter().filter(|n| !own.contains(n)));
            }
            _ => {}
        }
        out.retain(|n| {
            !PROVIDED.contains(&n.as_str()) && !NOT_SETTINGS.iter().any(|(name, _)| n == name)
        });
        out
    }
}

/// The names in backticks on the page.
fn listed(page: &str) -> BTreeSet<String> {
    let name = Regex::new(r"`([A-Z][A-Z0-9]*_[A-Z0-9_]+|PORT)`").expect("a constant pattern");
    name.captures_iter(page).map(|c| c[1].to_owned()).collect()
}

/// What is wrong, given every file as (path, text).
fn problems(page: &str, sources: &[(String, String)]) -> Vec<String> {
    let readers = Readers::new();
    let listed = listed(page);
    let mut read: BTreeMap<String, String> = BTreeMap::new();
    for (file, text) in sources.iter().filter(|(f, _)| !skipped(f)) {
        for name in readers.read_by(file, text) {
            read.entry(name).or_insert_with(|| file.clone());
        }
    }
    let missing = read
        .iter()
        .filter(|(n, _)| {
            // Cypress also gets names from its configuration, without the prefix.
            let plain = n.strip_prefix("CYPRESS_").unwrap_or(n);
            !listed.contains(*n) && !listed.contains(plain)
        })
        .map(|(n, file)| format!("{n} is read by {file} and is not on {PAGE}"));
    let words: BTreeSet<&str> = sources
        .iter()
        .filter(|(f, _)| !f.contains(".env"))
        .flat_map(|(_, text)| readers.name.find_iter(text).map(|m| m.as_str()))
        .collect();
    let unread = listed
        .iter()
        .filter(|n| {
            !words.contains(n.as_str()) && !words.contains(n.trim_start_matches("CYPRESS_"))
        })
        .map(|n| format!("{n} is on {PAGE} and nothing reads it"));
    missing.chain(unread).collect()
}

const KINDS: [&str; 11] = [
    "ts", "tsx", "js", "jsx", "mjs", "cjs", "html", "rs", "prisma", "sh", "yml",
];

#[test]
fn the_page_and_the_code_name_the_same_variables() {
    let sources: Vec<_> = files()
        .into_iter()
        .filter(|f| f.rsplit('.').next().is_some_and(|e| KINDS.contains(&e)))
        .filter_map(|f| Some((f.clone(), fs::read_to_string(root().join(&f)).ok()?)))
        .collect();
    let page = fs::read_to_string(root().join(PAGE)).expect("the page exists");
    let problems = problems(&page, &sources);
    assert!(problems.is_empty(), "\n{}", problems.join("\n"));
}

#[test]
fn a_planted_variable_is_reported_in_every_language() {
    let source = |file: &str, text: &str| (file.to_owned(), text.to_owned());
    let page = "`LISTED_ONE` and `GONE_ONE`";
    let planted = [
        source("a.ts", "process.env.LISTED_ONE; process.env.PLANTED_DOT"),
        source("b.mjs", "process.env['PLANTED_INDEX']"),
        source("c.tsx", "const { PLANTED_A, VITE_B } = import.meta.env;"),
        source("d.rs", "std::env::var(\"PLANTED_RUST\")"),
        source("e.sh", "OWN=1; echo $OWN ${PLANTED_SHELL:-x} $PATH"),
        source("f.yml", "key: ${{ secrets.PLANTED_SECRET }}"),
        source("g.prisma", "url = env(\"PLANTED_PRISMA\")"),
        source("h.cy.ts", "Cypress.env(\"PLANTED\")"),
        source("x/__tests__/a.ts", "process.env.ONLY_A_TEST"),
    ];
    let problems = problems(page, &planted);
    let named: Vec<&str> = problems
        .iter()
        .filter_map(|p| p.split(' ').next())
        .collect();
    assert_eq!(
        named,
        [
            "CYPRESS_PLANTED",
            "PLANTED_A",
            "PLANTED_DOT",
            "PLANTED_INDEX",
            "PLANTED_PRISMA",
            "PLANTED_RUST",
            "PLANTED_SECRET",
            "PLANTED_SHELL",
            "VITE_B",
            "GONE_ONE",
        ]
    );
}
