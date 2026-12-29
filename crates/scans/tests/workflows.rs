//! What a workflow may not do: run an action that can change under us, or hold a token that writes.
use std::fs;

use brightboost_scans::{files, root};
use regex::Regex;

/// May write, and why. The path, then the permission.
const WRITES: [(&str, &str); 2] = [
    // Only the job that posts the comment has these, and it runs no code of the pull request.
    (".github/workflows/pr-review-bot.yml", "pull-requests"),
    (".github/workflows/pr-review-bot.yml", "issues"),
];

fn problems(file: &str, text: &str) -> Vec<String> {
    let uses = Regex::new(r#"uses:\s*["']?([^\s#"']+)"#).expect("a constant pattern");
    let pinned = Regex::new(r"^(?:\./.*|[^@]+@[0-9a-f]{40})$").expect("a constant pattern");
    let write = Regex::new(r"(?m)^\s*([a-z-]+):\s*(write(?:-all)?)\b").expect("a constant pattern");
    let mut out: Vec<String> = uses
        .captures_iter(text)
        .filter(|found| !pinned.is_match(&found[1]))
        .map(|found| format!("{file}: {} is not pinned by commit", &found[1]))
        .collect();
    out.extend(
        write
            .captures_iter(text)
            .filter(|found| !WRITES.contains(&(file, &found[1])))
            .map(|found| format!("{file}: {} may write", &found[1])),
    );
    // Without this block GitHub decides what the token may do. An action has no token of its own.
    if file.contains("/workflows/") && !text.lines().any(|line| line.starts_with("permissions:")) {
        out.push(format!("{file}: does not say what its token may do"));
    }
    out
}

fn is_yaml(file: &str) -> bool {
    file.ends_with(".yml") || file.ends_with(".yaml")
}

#[test]
fn actions_are_pinned_and_tokens_read_only() {
    let found: Vec<String> = files()
        .into_iter()
        .filter(|file| file.starts_with(".github/") && is_yaml(file))
        .filter(|file| !file.contains("ISSUE_TEMPLATE"))
        .collect();
    assert!(found.len() > 5, "too few workflows to judge");
    let problems: Vec<String> = found
        .iter()
        .flat_map(|file| {
            problems(
                file,
                &fs::read_to_string(root().join(file)).expect("readable"),
            )
        })
        .collect();
    assert!(problems.is_empty(), "\n{}", problems.join("\n"));
}

#[test]
fn a_planted_slip_is_reported() {
    let text = "jobs:\n  a:\n    permissions:\n      contents: write\n    steps:\n      - uses: actions/checkout@v4\n      - uses: \"a/quoted@v1\"\n      - uses: 'a/single@v1'\n      - uses: ./.github/actions/node-deps\n      - uses: a/b@11bd71901bbe5b1630ceea73d27597364c9af683 # v4";
    assert_eq!(
        problems(".github/workflows/a.yml", text),
        [
            ".github/workflows/a.yml: actions/checkout@v4 is not pinned by commit",
            ".github/workflows/a.yml: a/quoted@v1 is not pinned by commit",
            ".github/workflows/a.yml: a/single@v1 is not pinned by commit",
            ".github/workflows/a.yml: contents may write",
            ".github/workflows/a.yml: does not say what its token may do",
        ]
    );
    assert!(is_yaml(".github/workflows/a.yaml"));
    assert_eq!(
        problems(".github/workflows/b.yml", "permissions: write-all"),
        [".github/workflows/b.yml: permissions may write"]
    );
}
