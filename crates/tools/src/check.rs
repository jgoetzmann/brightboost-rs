//! `cargo bright check`: the checks that the changed files can fail, and no others.
use std::{collections::BTreeSet, process::Command};

use brightboost_parity::Result;

use crate::{args::Args, root};

pub const OPTIONS: &[&str] = &["since", "list"];

/// Lockfiles and settings that every crate is built with.
const ALL_CRATES: [&str; 4] = [
    "Cargo.toml",
    "Cargo.lock",
    "clippy.toml",
    "rust-toolchain.toml",
];

const CORPUS: &str = "crates/parity/corpus/";

/// What every scenario depends on.
const WHOLE_CORPUS: [&str; 3] = [
    "crates/parity/src/",
    "crates/parity/fixtures/",
    "crates/parity/corpus/_names.toml",
];

/// The commands to run, in order, cheapest first.
fn plan(changed: &[String]) -> Vec<Vec<String>> {
    let under = |folder: &str| changed.iter().any(|f| f.starts_with(folder));
    let mut steps: Vec<Vec<String>> = Vec::new();
    let mut step = |words: &[&str]| steps.push(words.iter().map(|w| (*w).to_owned()).collect());
    if changed.iter().any(|f| f.ends_with(".md")) {
        step(&["node", "scripts/docs-check.mjs"]);
    }
    let everything = changed.iter().any(|f| ALL_CRATES.contains(&f.as_str()));
    let crates: BTreeSet<&str> = changed
        .iter()
        .filter_map(|f| f.strip_prefix("crates/")?.split('/').next())
        .collect();
    if everything || !crates.is_empty() {
        step(&["cargo", "fmt", "--check"]);
        step(&["cargo", "clippy", "--all-targets", "--", "-D", "warnings"]);
    }
    if everything {
        step(&["cargo", "test"]);
    } else {
        let mut test = vec![
            "cargo".to_owned(),
            "test".into(),
            "-p".into(),
            "brightboost-scans".into(),
        ];
        for name in crates.iter().filter(|c| **c != "scans") {
            test.extend(["-p".into(), format!("brightboost-{name}")]);
        }
        step(&test.iter().map(String::as_str).collect::<Vec<_>>());
    }
    if under("backend/") || under("shared/") || under("port/") {
        step(&["cargo", "bright", "sync"]);
        step(&["cargo", "bright", "ledger"]);
    }
    if under("src/") {
        step(&["npm", "run", "typecheck"]);
        step(&["npm", "run", "lint"]);
    }
    let files: BTreeSet<&str> = changed
        .iter()
        .filter_map(|f| f.strip_prefix(CORPUS)?.strip_suffix(".toml"))
        .collect();
    let whole = changed
        .iter()
        .any(|f| WHOLE_CORPUS.iter().any(|w| f.starts_with(w)));
    if whole {
        step(&["cargo", "bright", "parity"]);
    }
    if whole || files.contains("planted") {
        step(&["cargo", "bright", "planted"]);
    }
    if !whole {
        for file in files.iter().filter(|f| **f != "planted") {
            step(&["cargo", "bright", "parity", &format!("{file}/")]);
        }
    }
    steps
}

fn git(args: &[&str]) -> Result<String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(root()?)
        .output()?;
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr);
        return Err(format!("git {}: {why}", args.join(" ")).into());
    }
    Ok(String::from_utf8(out.stdout)?)
}

pub fn check(args: &Args) -> Result<bool> {
    let since = args.get("since").unwrap_or("origin/main");
    let base = git(&["merge-base", since, "HEAD"])
        .map_err(|e| format!("{e}Name the branch you started from with --since."))?;
    let changed: Vec<String> = [
        git(&["diff", "--name-only", base.trim()])?,
        git(&["ls-files", "--others", "--exclude-standard"])?,
    ]
    .iter()
    .flat_map(|t| t.lines().map(str::to_owned).collect::<Vec<_>>())
    .collect();
    let steps = plan(&changed);
    println!("{} files changed since {since}", changed.len());
    let mut failed = Vec::new();
    for step in &steps {
        let line = step.join(" ");
        println!("\n$ {line}");
        if args.has("list") {
            continue;
        }
        let good = Command::new(&step[0])
            .args(&step[1..])
            .current_dir(root()?)
            .status()?
            .success();
        if !good {
            failed.push(line);
        }
    }
    for line in &failed {
        println!("failed: {line}");
    }
    Ok(failed.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(changed: &[&str]) -> Vec<String> {
        let changed: Vec<String> = changed.iter().map(|s| (*s).to_owned()).collect();
        plan(&changed).iter().map(|s| s.join(" ")).collect()
    }

    #[test]
    fn a_change_runs_what_it_can_break() {
        let scans = "cargo test -p brightboost-scans";
        assert_eq!(
            lines(&["docs/i18n.md"]),
            ["node scripts/docs-check.mjs", scans]
        );
        assert_eq!(
            lines(&["backend/src/routes/pulse.ts"]),
            [scans, "cargo bright sync", "cargo bright ledger"]
        );
        assert_eq!(
            lines(&["crates/parity/corpus/pulse.toml"]),
            [
                "cargo fmt --check",
                "cargo clippy --all-targets -- -D warnings",
                "cargo test -p brightboost-scans -p brightboost-parity",
                "cargo bright parity pulse/",
            ]
        );
        let harness = lines(&[
            "crates/parity/src/rows.rs",
            "crates/parity/corpus/pulse.toml",
        ]);
        assert_eq!(
            harness[3..],
            ["cargo bright parity", "cargo bright planted"]
        );
        assert!(lines(&["Cargo.lock"]).contains(&"cargo test".to_owned()));
        assert!(lines(&["src/App.tsx"]).contains(&"npm run lint".to_owned()));
    }
}
