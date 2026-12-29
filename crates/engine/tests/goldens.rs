//! The shipped machines, against what the TypeScript engine answered (`oracle/goldens.mjs` writes the file).
use brightboost_engine::{Machine, Simulation, js::Value};

/// `greatWorkGoldens` ships this many machines.
const GOLDENS: usize = 14;

#[test]
fn every_golden_gives_the_typescript_trace_and_result() {
    let mut checked = 0;
    for line in include_str!("goldens.tsv").lines() {
        let [name, case, result, trace] = line.split('\t').collect::<Vec<_>>()[..] else {
            panic!("a golden line has four fields");
        };
        let case = Value::parse(case).unwrap();
        let machine =
            Machine::parse(case.get("level").unwrap(), case.get("program").unwrap()).unwrap();
        let mut sim = Simulation::new(&machine);
        let mut ticks = Vec::new();
        while !sim.finished() {
            sim.step();
            let mut tick = String::new();
            sim.write_tick_result(&mut tick);
            ticks.push(tick);
        }
        assert_eq!(format!("[{}]", ticks.join(",")), trace, "trace of {name}");
        assert_eq!(sim.into_result().stringify(), result, "result of {name}");
        checked += 1;
    }
    assert_eq!(checked, GOLDENS);
}
