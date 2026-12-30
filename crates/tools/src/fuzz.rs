//! `cargo bright fuzz`.
use std::{collections::BTreeMap, sync::Arc};

use brightboost_parity::{
    Result,
    compare::Difference,
    corpus::load_names,
    fuzz::{self, Options},
    world::{CRATE_DIR, World},
};

use crate::{
    args::Args,
    parity::{OURS, block_on, chosen, setup},
};

pub const OPTIONS: &[&str] = &[
    "seed",
    "count",
    "case",
    "left",
    "right",
    "rust-bin",
    "jobs",
    "node-root",
    "node-ref",
    "pg",
    "template",
    "prefix",
    "ports",
    "all",
    "show",
    "plant",
    "pooler",
];

/// About a minute.
const DEFAULT_COUNT: u64 = 1500;
/// A pair of servers and its databases for each processor.
const DEFAULT_JOBS: usize = 4;
/// Of cases that look alike.
const SHOWN: usize = 2;
/// Of one case. The first say the most.
const FACTS: usize = 4;

pub fn fuzz(args: &Args) -> Result<bool> {
    let number = |name: &str, otherwise: u64| args.get(name).map_or(Ok(otherwise), str::parse);
    let mut setup = setup(args, None, OURS)?;
    if args.get("jobs").is_none() {
        setup.options.jobs = DEFAULT_JOBS;
    }
    let seed = number("seed", 1)?;
    let cases = match args.get("case") {
        Some(all) => all
            .split(',')
            .map(str::parse)
            .collect::<std::result::Result<_, _>>()?,
        None => (0..number("count", DEFAULT_COUNT)?).collect(),
    };
    let names = load_names(&setup.settings.root.join(CRATE_DIR).join("corpus"))?;
    let options = Options {
        run: setup.options,
        seed,
        cases,
        plant: args.has("plant"),
    };
    let all = setup.scenarios;
    let scenarios = chosen(all.clone(), &args.words);
    let _cluster = setup.cluster;
    let (ledger, settings) = (setup.ledger, setup.settings);
    let report = block_on(async {
        let world = Arc::new(World::build(settings).await?);
        let report = fuzz::fuzz(&world, &ledger, scenarios, &all, &names, &options).await;
        world.close().await?;
        report
    })?;
    for line in &report.shown {
        println!("{line}\n");
    }
    let mut alike: BTreeMap<&str, Vec<&fuzz::Found>> = BTreeMap::new();
    for found in &report.found {
        alike.entry(&found.alike).or_default().push(found);
    }
    let words: String = args.words.iter().map(|w| format!(" '{w}'")).collect();
    for all in alike.values() {
        let shown = if args.has("all") { usize::MAX } else { SHOWN };
        let mut cases: Vec<u64> = all.iter().map(|found| found.case).collect();
        cases.dedup();
        for case in cases.iter().take(shown) {
            let of_case: Vec<_> = all.iter().filter(|found| found.case == *case).collect();
            if let Some(first) = of_case.first() {
                println!("{}\n  {}", first.difference.scenario, first.difference.at);
            }
            for found in of_case.iter().take(FACTS) {
                let Difference {
                    what, left, right, ..
                } = &found.difference;
                println!("  {what}\n    left:  {left}\n    right: {right}");
            }
            if of_case.len() > FACTS {
                println!("  and {} facts more", of_case.len() - FACTS);
            }
            println!("  again: cargo bright fuzz --seed {seed} --case {case}{words}\n");
        }
        if cases.len() > shown {
            println!(
                "  and {} more like it: {:?}\n",
                cases.len() - shown,
                &cases[shown..]
            );
        }
    }
    let mut missed: BTreeMap<&str, usize> = BTreeMap::new();
    for why in &report.missed {
        *missed.entry(why).or_default() += 1;
    }
    for (why, cases) in missed {
        println!("not reached by {cases} cases: {why}");
    }
    println!("what was changed: cases, answered, refused by a handler, failed");
    for (kind, fate) in &report.kinds {
        println!(
            "{:6} {:6} {:6} {:6}  {kind}",
            fate.all, fate.answered, fate.refused_late, fate.failed
        );
    }
    for (entry, n) in &report.explained {
        println!("{n} times different on purpose: {entry}");
    }
    if args.get("case").is_none() {
        println!("endpoints without a case: {}", report.untouched.join(", "));
    }
    println!(
        "seed {seed}: {} cases on {} endpoints, {} of them answered at least once, {} kinds of difference, {} not reached, {:.1} s",
        report.cases,
        report.routes.len(),
        report
            .routes
            .values()
            .filter(|(_, answered)| *answered > 0)
            .count(),
        alike.len(),
        report.missed.len(),
        report.elapsed.as_secs_f64()
    );
    if options.plant {
        // All it did, and nothing else.
        let known = |found: &fuzz::Found| report.planted.contains(&found.case);
        let found = !report.found.is_empty() && report.found.iter().all(known);
        let verdict = if found { "reported" } else { "MISSED  " };
        println!("{verdict}  of two fields with one name the first counts");
        return Ok(found);
    }
    Ok(report.found.is_empty() && report.missed.is_empty() && report.cases > 0)
}
