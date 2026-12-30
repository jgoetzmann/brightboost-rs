//! `cargo bright check`: the checks that the changed files can fail, and no others.
use std::{collections::BTreeSet, path::Path, process::Command};

use brightboost_parity::Result;

use crate::{args::Args, node, root};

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

const SERVER: &str = "crates/server/src/";

/// What a test of the server writes.
const WRITTEN: &str = "src/types/api.ts";

/// The corpus file of a route file, such as `teacherPrep` of `routes/teacher_prep.rs`; all of Pathways'
/// begin alike. `None` for what several routes use.
fn cases_of(root: &Path, source: &str) -> Option<String> {
    let route = source.strip_prefix("routes/")?;
    if route.starts_with("pathways/") {
        return Some("pathways".to_owned());
    }
    let mut words = route.strip_suffix(".rs")?.split('_');
    let mut name = words.next()?.to_owned();
    for word in words {
        name.push_str(&word[..1].to_uppercase());
        name.push_str(&word[1..]);
    }
    let file = root.join(format!("{CORPUS}{name}.toml"));
    file.is_file().then(|| name + "/")
}

/// The commands to run, in order, cheapest first.
fn plan(root: &Path, changed: &[String]) -> Vec<Vec<String>> {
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
    if under("port/") {
        // The recorded hashes are those of the server that ours is compared with.
        step(&["cargo", "bright", "sync", node::last()]);
        step(&["cargo", "bright", "ledger"]);
    }
    if under("src/shared/") {
        step(&["node", "crates/engine/oracle/run.mjs"]);
    }
    if under(WRITTEN) && !everything && !crates.contains("server") {
        step(&[
            "cargo",
            "test",
            "-p",
            "brightboost-server",
            "--lib",
            "types",
        ]);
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
    let node = ["cargo", "bright", "parity", "--right", "node"];
    if whole {
        step(&node);
    }
    if whole || files.contains("planted") {
        step(&["cargo", "bright", "planted"]);
    }
    let sources = changed.iter().filter_map(|f| f.strip_prefix(SERVER));
    let mut ours: BTreeSet<Option<String>> = sources.map(|f| cases_of(root, f)).collect();
    // A new case has to be steady on Node, and our server has to pass it.
    for file in files.iter().filter(|f| **f != "planted") {
        let name = format!("{file}/");
        if !whole {
            step(&[&node[..], &[&name]].concat());
        }
        ours.insert(Some(name));
    }
    if ours.contains(&None) {
        step(&["cargo", "bright", "parity"]);
    } else {
        for name in ours.iter().flatten() {
            step(&["cargo", "bright", "parity", name]);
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
    let steps = plan(&root()?, &changed);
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
        let root = root().expect("the repository");
        plan(&root, &changed).iter().map(|s| s.join(" ")).collect()
    }

    #[test]
    fn a_change_runs_what_it_can_break() {
        let scans = "cargo test -p brightboost-scans";
        assert_eq!(
            lines(&["docs/i18n.md"]),
            ["node scripts/docs-check.mjs", scans]
        );
        assert_eq!(
            lines(&["port/routes.toml"]),
            [
                scans,
                &format!("cargo bright sync {}", node::last()),
                "cargo bright ledger"
            ]
        );
        assert_eq!(
            lines(&["src/shared/progression/lagoon.ts"]),
            [
                scans,
                "node crates/engine/oracle/run.mjs",
                "npm run typecheck",
                "npm run lint"
            ]
        );
        assert_eq!(
            lines(&["crates/parity/corpus/pulse.toml"]),
            [
                "cargo fmt --check",
                "cargo clippy --all-targets -- -D warnings",
                "cargo test -p brightboost-scans -p brightboost-parity",
                "cargo bright parity --right node pulse/",
                "cargo bright parity pulse/",
            ]
        );
        let harness = lines(&[
            "crates/parity/src/rows.rs",
            "crates/parity/corpus/pulse.toml",
        ]);
        assert_eq!(
            harness[3..],
            [
                "cargo bright parity --right node",
                "cargo bright planted",
                "cargo bright parity pulse/",
            ]
        );
        assert_eq!(
            lines(&[
                "crates/server/src/routes/teacher_prep.rs",
                "crates/server/src/routes/pathways/work.rs",
            ])[3..],
            [
                "cargo bright parity pathways",
                "cargo bright parity teacherPrep/",
            ]
        );
        assert_eq!(
            lines(&[
                "crates/server/src/routes/pd.rs",
                "crates/server/src/services/slack.rs",
            ])[3..],
            ["cargo bright parity"]
        );
        let types = "cargo test -p brightboost-server --lib types".to_owned();
        assert!(lines(&["src/types/api.ts"]).contains(&types));
        assert!(!lines(&["src/types/api.ts", "crates/server/src/db.rs"]).contains(&types));
        assert!(lines(&["Cargo.lock"]).contains(&"cargo test".to_owned()));
        assert!(lines(&["src/App.tsx"]).contains(&"npm run lint".to_owned()));
    }
}
