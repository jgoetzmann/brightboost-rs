//! `cargo bright parity` and `planted`.
use std::{
    path::PathBuf,
    process::{Command, Stdio},
    sync::Arc,
};

use brightboost_parity::{
    Result,
    corpus::{self, Scenario},
    ledger::{LEDGER_FILE, Ledger, live_router, node_binary},
    plant::PLANTS,
    postgres::Cluster,
    run::{self, DEFAULT_JOBS, Options, Report},
    server::Target,
    world::{CRATE_DIR, Settings, World},
};

use crate::{args::Args, local, node, postgres, root, types};

pub const OPTIONS: &[&str] = &[
    "left",
    "right",
    "rust-bin",
    "jobs",
    "list",
    "write-statements",
    "node-root",
    "node-ref",
    "pg",
    "template",
    "prefix",
    "ports",
    "shuffle",
    "pooler",
    "all",
    "show",
    "types",
];

/// Shown per run; the rest is counted.
const SHOWN_DIFFERENCES: usize = 40;
const SHOWN_SLOWEST: usize = 3;

pub fn runtime() -> Result<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?)
}

/// The settings, and the Postgres that has to outlive them if this command started one.
pub fn settings(args: &Args) -> Result<(Settings, Option<Cluster>)> {
    let ports = args.or_env("ports", "BB_PORTS", "21000-21199");
    let (from, to) = ports.split_once('-').ok_or("--ports is FROM-TO")?;
    let node_root = node::root(args)?;
    let prefix = args.or_env("prefix", "BB_DB_PREFIX", "");
    let (postgres, cluster) = postgres::ensure(args)?;
    let base_template = runtime()?.block_on(postgres::template(args, &postgres, &prefix))?;
    let settings = Settings {
        root: root()?,
        node_root,
        postgres,
        base_template,
        prefix,
        ports: from.parse()?..=to.parse()?,
        shuffle: args.has("shuffle"),
        pooler: args.has("pooler"),
        people: None,
    };
    Ok((settings, cluster))
}

/// Which server a side is when nobody says so. The left is the reference.
const LEFT: &str = "node";
/// The one that can be wrong. With Node here, a run is green whatever our server does.
pub const OURS: &str = "rust";
/// For the runs that are about Node or the harness itself.
const NODE_AGAIN: &str = "node";

fn target(args: &Args, side: &str, otherwise: &str) -> Result<Target> {
    Ok(match args.get(side).unwrap_or(otherwise) {
        "node" => Target::Node,
        "rust" => {
            let binary = local::binary(args)?;
            Target::Rust(
                std::fs::canonicalize(&binary)
                    .map_err(|e| format!("the Rust server {}: {e}", binary.display()))?,
            )
        }
        url if url.starts_with("http://") => Target::Url(url.to_owned()),
        other => {
            return Err(format!("--{side} is node, rust or an http:// URL, not {other}").into());
        }
    })
}

/// Runs to the end or to Ctrl-C. Returning, instead of dying, is what stops a Postgres of our own.
pub fn block_on<T>(work: impl Future<Output = Result<T>>) -> Result<T> {
    runtime()?.block_on(async {
        tokio::select! {
            done = work => done,
            _ = tokio::signal::ctrl_c() => Err("interrupted".into()),
        }
    })
}

pub struct Setup {
    pub settings: Settings,
    pub ledger: Arc<Ledger>,
    pub scenarios: Vec<Scenario>,
    pub options: Options,
    /// Stops when this is dropped, so it goes last.
    pub cluster: Option<Cluster>,
}

/// `right` is the server on that side unless `--right` names one.
pub fn setup(args: &Args, coverage: Option<PathBuf>, right: &str) -> Result<Setup> {
    let sides = (target(args, "left", LEFT)?, target(args, "right", right)?);
    let (settings, cluster) = settings(args)?;
    let ledger = Ledger::load(&settings.root)?;
    let scenarios = corpus::load(&settings.root, &ledger)?;
    let jobs = args.get("jobs").map_or(Ok(DEFAULT_JOBS), str::parse)?;
    Ok(Setup {
        ledger: Arc::new(ledger),
        scenarios,
        options: Options {
            left: sides.0,
            right: sides.1,
            jobs,
            coverage,
            show: args.has("show"),
            json: args.has("types"),
        },
        settings,
        cluster,
    })
}

/// Keeps scenarios whose name, or one of whose requests, contains the text.
pub fn chosen(scenarios: Vec<Scenario>, words: &[String]) -> Vec<Scenario> {
    let wanted = |s: &Scenario| {
        words.iter().all(|w| {
            s.name.contains(w) || s.actions.iter().any(|a| a.labels().any(|l| l.contains(w)))
        })
    };
    scenarios.into_iter().filter(wanted).collect()
}

pub async fn replay(setup: Setup) -> Result<Report> {
    let _cluster = setup.cluster;
    let world = Arc::new(World::build(setup.settings).await?);
    let report = run::corpus(&world, &setup.ledger, setup.scenarios, &setup.options).await;
    world.close().await?;
    report
}

pub fn print(report: &Report, all: bool) -> bool {
    let shown = if all { usize::MAX } else { SHOWN_DIFFERENCES };
    for answer in &report.answers {
        println!("{answer}");
    }
    for d in report.differences.iter().take(shown) {
        println!("{d}\n");
    }
    if report.differences.len() > shown {
        println!("and {} more", report.differences.len() - shown);
    }
    let mut times = report.times.clone();
    times.sort();
    for (time, name) in times.iter().rev().take(SHOWN_SLOWEST) {
        println!("{:5.1} s  {name}", time.as_secs_f64());
    }
    println!(
        "{} scenarios, {} requests to each server, {} differences, {:.1} s",
        report.scenarios,
        report.requests,
        report.differences.len(),
        report.elapsed.as_secs_f64()
    );
    report.differences.is_empty() && report.scenarios > 0
}

/// Whether the right server may not ask the database more than Node. Behind a pooler every
/// statement brings its transaction along, on Node several.
fn budgeted(setup: &Setup) -> bool {
    setup.options.right != Target::Node && !setup.settings.pooler
}

/// Prints the report. A corpus passes without a difference, and within Node's statements.
fn passed(report: &Report, all: bool, budgeted: bool) -> bool {
    let same = print(report, all);
    if budgeted && !report.dearer.is_empty() {
        println!("more statements than Node:\n{}", report.dearer.join("\n"));
        return false;
    }
    same
}

/// Neither a list nor Node's own statement counts need our server.
fn right_of_parity(args: &Args) -> &'static str {
    if args.has("list") || args.has("write-statements") {
        NODE_AGAIN
    } else {
        OURS
    }
}

pub fn parity(args: &Args) -> Result<bool> {
    let mut setup = setup(args, None, right_of_parity(args))?;
    setup.scenarios = chosen(setup.scenarios, &args.words);
    if args.has("list") {
        for s in &setup.scenarios {
            println!("{}{}", s.name, if s.own { "  (own server)" } else { "" });
        }
        return Ok(true);
    }
    let live = live_router(&setup.settings.root, &setup.settings.node_root)?;
    let stale = setup.ledger.check_against(&live);
    if !stale.is_empty() {
        println!("{}", stale.join("\n"));
        return Err(
            "port/routes.toml does not match the server; run `cargo bright ledger --write`".into(),
        );
    }
    let whole = args.words.is_empty();
    let (root, ledger) = (setup.settings.root.clone(), setup.ledger.clone());
    let node_root = setup.settings.node_root.clone();
    let pooler = setup.settings.pooler;
    let budgeted = budgeted(&setup);
    let report = block_on(replay(setup))?;
    let mut good = passed(&report, args.has("all"), budgeted);
    if args.has("types") {
        good &= types::judge(&root, &node_root, &report.json, whole)?;
    }
    if args.has("write-statements") {
        if !whole || !good || pooler {
            return Err(
                "statement counts are written from a whole corpus without differences \
                        and without a pooler"
                    .into(),
            );
        }
        let mut new = (*ledger).clone();
        for route in &mut new.routes {
            let key = route.key();
            let most = report.statements.get(&key);
            route.statements = most.and_then(|(n, _)| u32::try_from(*n).ok());
            route.measured_by = most.map(|(_, by)| by.clone());
        }
        std::fs::write(root.join(LEDGER_FILE), new.render())?;
    }
    Ok(good)
}

pub fn planted(args: &Args) -> Result<bool> {
    let setup = setup(args, None, NODE_AGAIN)?;
    let results = block_on(async {
        let world = Arc::new(World::build(setup.settings).await?);
        let results = run::planted(
            &world,
            &setup.ledger,
            &setup.scenarios,
            &setup.options,
            PLANTS,
        )
        .await;
        world.close().await?;
        results
    })?;
    let mut missed = 0;
    for (name, verdict) in &results {
        match verdict {
            Ok(first) => println!("reported  {name}\n    {}", first.replace('\n', "\n    ")),
            Err(why) => {
                missed += 1;
                println!("MISSED    {name}: {why}");
            }
        }
    }
    println!("{} planted, {missed} missed", results.len());
    Ok(missed == 0)
}

/// Runs the corpus as `parity` does, with coverage on, and reports the branches of the
/// endpoints it missed.
pub fn coverage(args: &Args) -> Result<bool> {
    let root = root()?;
    let dir = root.join("target/parity/coverage");
    if dir.exists() {
        std::fs::remove_dir_all(&dir)?;
    }
    std::fs::create_dir_all(&dir)?;
    let mut setup = setup(args, Some(dir.clone()), OURS)?;
    if setup.options.left != Target::Node {
        return Err("coverage is measured on Node, which is --left".into());
    }
    setup.scenarios = chosen(setup.scenarios, &args.words);
    let (ledger, node_root) = (setup.ledger.clone(), setup.settings.node_root.clone());
    let budgeted = budgeted(&setup);
    let whole = args.words.is_empty();
    let answers = block_on(replay(setup))?;
    let mut good = passed(&answers, args.has("all"), budgeted);
    if args.has("types") {
        good &= types::judge(&root, &node_root, &answers.json, whole)?;
    }
    let routes: Vec<_> = ledger
        .routes
        .iter()
        .map(|r| serde_json::json!({ "method": r.method, "path": r.path, "source": r.source }))
        .collect();
    let mut report = Command::new(node_binary()?)
        .arg(root.join(CRATE_DIR).join("branches/report.mjs"))
        .args([&node_root, &dir])
        .arg(root.join(CRATE_DIR).join("branches/unreached.json"))
        .stdin(Stdio::piped())
        .spawn()?;
    let input = report.stdin.take().ok_or("no input for the report")?;
    serde_json::to_writer(input, &routes)?;
    let explained = report.wait()?.success();
    if explained {
        std::fs::remove_dir_all(&dir)?;
    }
    Ok(good && explained)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_comparison_is_with_our_server_unless_somebody_says_otherwise() {
        let of = |raw: &[&str], otherwise| {
            let raw = raw.iter().map(|s| (*s).to_owned());
            let args = Args::parse(raw, OPTIONS).unwrap();
            let right = target(&args, "right", otherwise).unwrap();
            (right_of_parity(&args), matches!(right, Target::Rust(_)))
        };
        // Any file will do for a server: it is not started.
        let ours = format!("--rust-bin={}", std::env::current_exe().unwrap().display());
        assert_eq!(of(&[&ours, "pulse/"], OURS), ("rust", true));
        assert_eq!(of(&[&ours, "--right", "node"], OURS), ("rust", false));
        assert_eq!(of(&["--list"], NODE_AGAIN), ("node", false));
        assert_eq!(of(&["--write-statements"], NODE_AGAIN), ("node", false));
    }

    #[test]
    fn a_statement_too_many_fails_a_corpus_without_differences() {
        let mut report = Report {
            scenarios: 1,
            ..Report::default()
        };
        assert!(passed(&report, false, true));
        report.dearer.push("GET /api/modules: 3, Node 2".into());
        assert!(!passed(&report, false, true));
        assert!(
            passed(&report, false, false),
            "without a budget it is no fault"
        );
    }
}
