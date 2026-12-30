//! What a workflow may not do: run an action that can change under us, hold a token that writes, or
//! call its check as another one is called.
use std::{collections::BTreeMap, fs};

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

const RUNBOOK: &str = "docs/ops/runbook.md";

/// Checks that the runbook's table leaves out, and why.
const NOT_IN_THE_TABLE: [&str; 7] = [
    // `ci-ok` fails when they do.
    "changes",
    "install",
    // Writes down what `review` found.
    "comment",
    // They run at night, and the page says so below the table.
    "rust-nightly",
    "timed",
    "fuzz",
    // Tests a site that somebody else runs, when a person asks for it with a label.
    "smoke",
];

/// What GitHub calls the checks of a workflow: its jobs, or the runs of a job that is named after them.
fn checks(text: &str) -> Vec<String> {
    let job = Regex::new(r"(?m)^  ([a-z][a-z0-9-]*):\s*$").expect("a constant pattern");
    let name = Regex::new(r"(?m)^    name:\s*(.+?)\s*$").expect("a constant pattern");
    let list = Regex::new(r"\[([^\]]*)\]").expect("a constant pattern");
    let Some((_, jobs)) = text.split_once("\njobs:\n") else {
        return Vec::new();
    };
    let starts: Vec<_> = job.captures_iter(jobs).collect();
    let mut out = Vec::new();
    for (n, start) in starts.iter().enumerate() {
        let from = start.get(0).map_or(0, |m| m.end());
        let to = starts
            .get(n + 1)
            .and_then(|next| next.get(0))
            .map_or(jobs.len(), |m| m.start());
        let body = &jobs[from..to];
        match name.captures(body).map(|found| found[1].to_owned()) {
            None => out.push(start[1].to_owned()),
            Some(name) if name == "${{ matrix.run }}" => {
                let runs = body
                    .lines()
                    .find(|line| line.trim_start().starts_with("run: ${{ fromJSON("))
                    .unwrap_or_default();
                let mut names: Vec<String> = list
                    .captures_iter(runs)
                    .flat_map(|found| found[1].split(',').map(str::to_owned).collect::<Vec<_>>())
                    .map(|word| word.trim().trim_matches('"').to_owned())
                    .collect();
                names.sort();
                names.dedup();
                out.extend(names);
            }
            Some(name) => out.push(name),
        }
    }
    out
}

/// Two checks of a pull request with one name, and what the runbook's table has too much or too little.
fn misnamed(workflows: &[(&str, &str)], runbook: &str) -> Vec<String> {
    let mut of: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for (file, text) in workflows {
        // One that only a person starts is not a check of anything.
        if text.contains("\n  pull_request:") || text.contains("\n  push:") {
            for check in checks(text) {
                of.entry(check).or_default().push(file);
            }
        }
    }
    let table = runbook.split_once("| Check ").map_or("", |(_, rest)| {
        rest.split("\n\n").next().unwrap_or_default()
    });
    let quoted = Regex::new(r"`([^`]+)`").expect("a constant pattern");
    let listed: Vec<String> = table
        .lines()
        .skip(2)
        .filter_map(|line| line.split('|').nth(1))
        .flat_map(|cell| {
            quoted
                .captures_iter(cell)
                .map(|found| found[1].to_owned())
                .collect::<Vec<_>>()
        })
        .collect();
    let mut out: Vec<String> = of
        .iter()
        .filter(|(_, files)| files.len() > 1)
        .map(|(check, files)| format!("{check} is the name of a check in {}", files.join(" and ")))
        .collect();
    out.extend(
        listed
            .iter()
            .filter(|check| !of.contains_key(*check))
            .map(|check| format!("{RUNBOOK} lists {check}, which no workflow has")),
    );
    out.extend(
        of.keys()
            .filter(|check| !listed.contains(check) && !NOT_IN_THE_TABLE.contains(&check.as_str()))
            .map(|check| format!("{RUNBOOK} does not list {check}")),
    );
    out.extend(
        NOT_IN_THE_TABLE
            .iter()
            .filter(|check| !of.contains_key(**check))
            .map(|check| format!("{check} is left out of {RUNBOOK} and no longer there")),
    );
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

#[test]
fn every_check_has_a_name_of_its_own_and_a_row_in_the_runbook() {
    let read = |file: &str| fs::read_to_string(root().join(file)).expect("readable");
    let files: Vec<String> = files()
        .into_iter()
        .filter(|file| file.starts_with(".github/workflows/") && is_yaml(file))
        .collect();
    let texts: Vec<String> = files.iter().map(|file| read(file)).collect();
    let workflows: Vec<(&str, &str)> = files
        .iter()
        .map(String::as_str)
        .zip(texts.iter().map(String::as_str))
        .collect();
    let problems = misnamed(&workflows, &read(RUNBOOK));
    assert!(problems.is_empty(), "\n{}", problems.join("\n"));
}

#[test]
fn a_planted_name_is_reported() {
    let a = "on:\n  pull_request:\njobs:\n  rust:\n    steps: []\n  web:\n    steps: []\n  changes:\n  install:\n  comment:\n  smoke:\n  rust-nightly:\n";
    let b = "on:\n  push:\njobs:\n  all:\n    strategy:\n      matrix:\n        run: ${{ fromJSON(x && '[\"timed\"]' || '[\"corpus\",\"rust\"]') }}\n    name: ${{ matrix.run }}\n";
    let by_hand = "on:\n  workflow_dispatch:\njobs:\n  web:\n    steps: []\n";
    let page = "| Check | Red |\n| --- | --- |\n| `rust`, `coverage` | x `y` |\n| `web` | z |\n\n| `later` | z |\n";
    assert_eq!(checks(b), ["corpus", "rust", "timed"]);
    assert_eq!(
        misnamed(&[("a.yml", a), ("b.yml", b), ("c.yml", by_hand)], page),
        [
            "rust is the name of a check in a.yml and b.yml",
            "docs/ops/runbook.md lists coverage, which no workflow has",
            "docs/ops/runbook.md does not list corpus",
            "fuzz is left out of docs/ops/runbook.md and no longer there",
        ]
    );
}
