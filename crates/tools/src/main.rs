//! `cargo bright`: the commands a contributor runs. `README.md` is the contract.
use std::{path::PathBuf, process::ExitCode};

use brightboost_parity::{
    Result,
    ledger::{LEDGER_FILE, Ledger, live_router},
};

mod args;
mod bench;
mod check;
mod e2e;
mod finishes;
mod fuzz;
mod jobs;
mod local;
mod node;
mod parity;
mod postgres;
mod traffic;
mod types;
mod undo;
mod verify;

use args::Args;

const USAGE: &str = "\
cargo bright check              run the checks your changes can fail   --since REF   --list
cargo bright local              start the servers on a seeded database, with generated keys
    --port N   --reset   --fixtures
cargo bright parity [text]      replay the corpus on Node and on our server; only scenarios whose name has the text
    --left node|URL   --right rust|node|URL   --rust-bin FILE   --jobs N   --list   --all
    --shuffle   --pooler   --write-statements   --show   --types, the client's types against each answer
cargo bright planted            prove that the harness reports each planted difference
cargo bright fuzz [text]        requests of the corpus with something changed, on both servers
    --seed N   --count N   --case N[,N…], only these   --all   --show   --plant, a bug it must report
cargo bright bench [name]       CPU, throughput and latency of both servers on the same requests
    --seconds N   --rounds N   --clients N   --delay-ms N, added to every trip to the database
    --every, one request for each ported read   --gate N[,NAME=N…], fail under N times or at a slower median
    --plant, Node's handlers instead of ours, which a gate must refuse
cargo bright finishes           many learners finish activities at once, and every ledger must add up
    --count N   --node-count N, to compare   --clients N   --delay-ms N   --gate N
cargo bright traffic            a made-up school, its answers and rows compared on both servers
    --seed N   --minutes N   --pace N times the clock, without it as fast as they answer
    --clients N at once   --right rust|node   --plant, a bug it must report
cargo bright undo               puts Node in our place while learners finish activities, and us in its place again
    --count N   --clients N   --plant, an undo that never puts Node there
cargo bright coverage           which branches of the endpoints the corpus never takes
cargo bright ledger [--write]   compare port/routes.toml with the live router, or write it
cargo bright seed               write the curriculum and the demo accounts to DATABASE_URL
    --reset, empty its tables first   --e2e, the accounts of the browser tests instead
    --e2e --forget, only take back what those accounts finished
cargo bright backfill           pay for work in Pathways from before there was XP
cargo bright ledger check       whether every learner on DATABASE_URL has what their work earned
    --repair, put right what is not
cargo bright node               build the last Node server, once, and print where it is
    --node-ref TAG|COMMIT, another one   --commit, print only which one it is
cargo bright verify URL         sign in to a running server as each role, read, finish an activity
    --admin, --teacher, --student, --learner EMAIL:PASSWORD, test accounts
cargo bright sync COMMIT        name the routes whose source in a commit is not the one they were ported from

Everything that needs a database takes --pg URL, or starts a Postgres of its own.
";

fn root() -> Result<PathBuf> {
    let mut dir = std::env::current_dir()?;
    while !dir.join("port").is_dir() || !dir.join("crates").is_dir() {
        if !dir.pop() {
            return Err("run this inside the repository".into());
        }
    }
    Ok(dir)
}

/// Prints each problem and says whether there were none.
fn verdict(problems: &[String], good: &str) -> bool {
    for p in problems {
        println!("{p}");
    }
    if problems.is_empty() {
        println!("{good}");
    }
    problems.is_empty()
}

fn ledger(args: &Args) -> Result<bool> {
    let root = root()?;
    let node_root = node::root(args)?;
    let live = live_router(&root, &node_root)?;
    if args.has("write") {
        let old = Ledger::load(&root).ok();
        let new = Ledger::from_live(&live, old.as_ref(), &node_root)?;
        std::fs::write(root.join(LEDGER_FILE), new.render())?;
        println!("{LEDGER_FILE}: {} routes", new.routes.len());
        return Ok(true);
    }
    let ledger = Ledger::load(&root)?;
    Ok(verdict(
        &ledger.check_against(&live),
        &format!(
            "the ledger matches the live router: {} routes",
            live.routes.len()
        ),
    ))
}

/// Where the Node server comes from.
const UPSTREAM: &str = "https://github.com/Bright-Bots-Initiative/brightboost";

/// The commit that `sync` looks at. There is no default: the last Node server of this repository has the
/// recorded sources, so with that one it would find nothing, whatever upstream did.
fn of_upstream(args: &Args) -> Result<&str> {
    match args.words.as_slice() {
        [commit] => Ok(commit),
        _ => Err(format!(
            "name one commit to compare with. For upstream's newest: `git fetch {UPSTREAM} main`, \
             then `cargo bright sync FETCH_HEAD`"
        )
        .into()),
    }
}

/// Fails when a source file of a commit is not the one a route was recorded from.
fn sync(args: &Args) -> Result<bool> {
    let name = of_upstream(args)?;
    let ledger = Ledger::load(&root()?)?;
    let tree = node::tree(name)?;
    let mut problems = Vec::new();
    for (file, routes) in ledger.stale(&tree) {
        problems.push(format!(
            "{file} of {name} is not the one of upstream {}. It serves:",
            ledger.upstream
        ));
        problems.extend(routes.iter().map(|r| format!("  {r}")));
    }
    if !problems.is_empty() {
        problems.push(
            "Port the change (or see that it changes nothing), then run `cargo bright ledger --write --node-ref` \
             with that commit"
                .into(),
        );
    }
    let files = ledger.blobs.len();
    Ok(verdict(
        &problems,
        &format!("the {files} source files of {name} are the recorded ones"),
    ))
}

fn run() -> Result<bool> {
    let mut raw = std::env::args().skip(1);
    let command = raw.next().unwrap_or_default();
    match command.as_str() {
        "ledger" => ledger(&Args::parse(raw, &["write", "node-root", "node-ref"])?),
        "node" => node::node(&Args::parse(raw, node::OPTIONS)?),
        "sync" => sync(&Args::parse(raw, &[])?),
        "check" => check::check(&Args::parse(raw, check::OPTIONS)?),
        "local" => local::local(&Args::parse(raw, local::OPTIONS)?),
        "parity" => parity::parity(&Args::parse(raw, parity::OPTIONS)?),
        "planted" => parity::planted(&Args::parse(raw, parity::OPTIONS)?),
        "bench" => bench::bench(&Args::parse(raw, bench::OPTIONS)?),
        "finishes" => finishes::finishes(&Args::parse(raw, finishes::OPTIONS)?),
        "traffic" => traffic::traffic(&Args::parse(raw, traffic::OPTIONS)?),
        "undo" => undo::undo(&Args::parse(raw, undo::OPTIONS)?),
        "fuzz" => fuzz::fuzz(&Args::parse(raw, fuzz::OPTIONS)?),
        "coverage" => parity::coverage(&Args::parse(raw, parity::OPTIONS)?),
        "" | "help" | "--help" => {
            print!("{USAGE}");
            Ok(true)
        }
        other => Err(format!("unknown command {other}\n{USAGE}").into()),
    }
}

fn main() -> ExitCode {
    match jobs::run(std::env::args().skip(1)) {
        Ok(None) => {}
        Ok(Some(ended)) => return ended,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    }
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_has_to_be_told_what_to_compare_with() {
        let args =
            |words: &[&str]| Args::parse(words.iter().map(|w| (*w).to_owned()), &[]).unwrap();
        assert_eq!(of_upstream(&args(&["FETCH_HEAD"])).unwrap(), "FETCH_HEAD");
        for wrong in [&[][..], &["main", "FETCH_HEAD"]] {
            let why = of_upstream(&args(wrong)).unwrap_err().to_string();
            assert!(why.contains("cargo bright sync FETCH_HEAD"), "{why}");
        }
    }
}
