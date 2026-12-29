//! `bench < cases`: for each line of `{"level":…,"program":…}`, how long a run takes. Run it through
//! `bench/bench.mjs`, which times the TypeScript on the same cases.
//!
//! Prints a line for each case: ticks, then microseconds for a check and a run, then for a run alone.
use brightboost_engine::{Machine, js::Value, run};
use std::{
    error::Error,
    hint::black_box,
    io::BufRead,
    time::{Duration, Instant},
};

/// Long enough to outlast a scheduling hiccup, short enough to repeat.
const SAMPLE: Duration = Duration::from_millis(40);

/// Mean microseconds a call over one sample.
fn time<T>(mut work: impl FnMut() -> T) -> f64 {
    /// Calls between looks at the clock, which costs as much as a short run.
    const BATCH: u32 = 16;
    let (start, mut calls) = (Instant::now(), 0);
    while start.elapsed() < SAMPLE {
        for _ in 0..BATCH {
            black_box(work());
        }
        calls += BATCH;
    }
    start.elapsed().as_secs_f64() * 1e6 / f64::from(calls)
}

fn main() -> Result<(), Box<dyn Error>> {
    for line in std::io::stdin().lock().lines() {
        let case = Value::parse(&line?)?;
        let (Some(level), Some(program)) = (case.get("level"), case.get("program")) else {
            return Err("a case needs a level and a program".into());
        };
        let machine = Machine::parse(level, program)?;
        let ticks = run(&machine).cycles;
        let whole = time(|| Machine::parse(black_box(level), black_box(program)).map(|m| run(&m)));
        let alone = time(|| run(black_box(&machine)));
        println!("{ticks} {whole} {alone}");
    }
    Ok(())
}
