//! The commands that work on the database of `DATABASE_URL`, or on a running server. The deploy runs
//! most of them too, as `brightboost-server <command>`; both call the same functions.

use std::process::ExitCode;

use brightboost_parity::Result;
use brightboost_server::jobs::{backfill::backfill, ledger, seed, target};

use crate::{args::Args, e2e, parity::runtime, verify};

/// Runs the command, if it is one of these. The exit code tells a refusal from "could not tell".
pub fn run(raw: impl Iterator<Item = String>) -> Result<Option<ExitCode>> {
    let mut raw = raw.peekable();
    let command = raw.next().unwrap_or_default();
    let ended = match command.as_str() {
        "seed" => {
            let args = Args::parse(raw, &["e2e", "reset", "forget"])?;
            let reset = args.has("reset");
            if args.has("e2e") {
                let settings = e2e::Settings::from_env();
                let say = |line: &str| println!("[e2e-seed] {line}");
                if args.has("forget") {
                    runtime()?.block_on(e2e::forget(&settings, say))
                } else {
                    runtime()?.block_on(e2e::seed(&settings, reset, say))
                }
            } else if args.has("forget") {
                return Err("--forget is about the accounts of --e2e".into());
            } else {
                let mut settings = target::Settings::from_env();
                if reset {
                    settings.reset = Some("true".to_owned());
                }
                runtime()?.block_on(seed::seed(&settings, |line| println!("[seed] {line}")))
            }
        }
        "backfill" => {
            Args::parse(raw, &[])?;
            let url = std::env::var("DATABASE_URL").ok();
            let say = |line: &str| println!("[backfill] {line}");
            runtime()?.block_on(backfill(url.as_deref(), say))
        }
        // Without `check` it is the ledger of the routes.
        "ledger" if raw.next_if_eq("check").is_some() => {
            let args = Args::parse(raw, &["repair"])?;
            let url = std::env::var("DATABASE_URL").ok();
            let say = |line: &str| println!("[ledger] {line}");
            runtime()?.block_on(ledger::check(url.as_deref(), args.has("repair"), say))
        }
        "verify" => {
            let args = Args::parse(raw, verify::OPTIONS)?;
            runtime()?.block_on(verify::run(&args, |line| println!("{line}")))
        }
        _ => return Ok(None),
    };
    Ok(Some(match ended {
        Ok(()) => ExitCode::SUCCESS,
        Err(target::Refusal { code, reason }) => {
            eprintln!("[{command}] {reason}");
            code.into()
        }
    }))
}
