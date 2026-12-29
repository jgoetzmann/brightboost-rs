//! `engine trace < cases.jsonl` prints each case's result and full trace; `engine bench < cases.jsonl` times runs.
use std::{io::{BufRead, Write}, time::{Duration, Instant}};
#[global_allocator] static A: mimalloc::MiMalloc = mimalloc::MiMalloc;
fn main() {
    let mode = std::env::args().nth(1).unwrap(); let mut out = std::io::BufWriter::new(std::io::stdout());
    for l in std::io::stdin().lock().lines() { let c: greatwork::Case = serde_json::from_str(&l.unwrap()).unwrap();
        if mode == "trace" { let (t, r) = greatwork::trace(&c.level, &c.program); assert_eq!(serde_json::to_string(&r).unwrap(), serde_json::to_string(&greatwork::run(&c.level, &c.program)).unwrap()); writeln!(out, "{}\t{}", serde_json::to_string(&r).unwrap(), t).unwrap(); }
        else { let t = Instant::now(); let mut n = 0u64; let mut ticks = 0; while t.elapsed() < Duration::from_millis(400) { ticks = std::hint::black_box(greatwork::run(&c.level, &c.program)).cycles; n += 1; } writeln!(out, "{} {:.3}", ticks, t.elapsed().as_secs_f64() * 1e6 / n as f64).unwrap(); } }
}
