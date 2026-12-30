//! `cargo bright traffic`.
use std::sync::Arc;

use brightboost_parity::{
    Result,
    school::School,
    server::Target,
    traffic::{self, PLANT},
    world::World,
};

use crate::{
    args::Args,
    parity::{OURS, block_on, setup},
};

pub const OPTIONS: &[&str] = &[
    "seed",
    "minutes",
    "pace",
    "clients",
    "plant",
    "left",
    "right",
    "rust-bin",
    "node-root",
    "node-ref",
    "pg",
    "template",
    "prefix",
    "ports",
    "shuffle",
    "pooler",
];

/// A lesson: every kind of session is in it, and it takes well under a minute.
const DEFAULT_MINUTES: u64 = 10;
/// The connections a browser full of children keeps open; more hardly ever fit together.
const DEFAULT_CLIENTS: usize = 16;

pub fn traffic(args: &Args) -> Result<bool> {
    let number = |name: &str, otherwise: u64| args.get(name).map_or(Ok(otherwise), str::parse);
    let pace = args.get("pace").map(str::parse::<u64>).transpose()?;
    if pace == Some(0) {
        return Err("--pace is how many times faster than the clock, from 1".into());
    }
    let mut setup = setup(args, None, OURS)?;
    let dir = traffic::dir(&setup.settings.root);
    setup.settings.people = Some(School::people(&dir)?);
    let options = traffic::Options {
        left: setup.options.left,
        right: setup.options.right,
        seed: number("seed", 1)?,
        minutes: number("minutes", DEFAULT_MINUTES)?,
        clients: args
            .get("clients")
            .map_or(Ok(DEFAULT_CLIENTS), str::parse)?,
        pace,
        plant: args.has("plant").then_some(&PLANT),
    };
    if [&options.left, &options.right]
        .iter()
        .any(|t| matches!(t, Target::Url(_)))
    {
        return Err("traffic writes, so it needs servers and databases of its own".into());
    }
    let school = School::load(&dir)?;
    let (ledger, settings) = (setup.ledger, setup.settings);
    let _cluster = setup.cluster;
    let report = block_on(async {
        let world = Arc::new(World::build(settings).await?);
        let report = traffic::traffic(&world, &ledger, &school, &options).await;
        world.close().await?;
        report
    })?;
    println!("{report}");
    println!("the same traffic again: --seed {}", options.seed);
    if let Some(plant) = options.plant {
        let found = report.differences.iter().any(|d| {
            let mut named = plant.found_as.iter();
            named.any(|f| d.what.starts_with(f))
        });
        let verdict = if found { "reported" } else { "MISSED  " };
        println!("{verdict}  {}", plant.name);
        return Ok(found);
    }
    Ok(report.differences.is_empty() && report.requests > 0)
}
