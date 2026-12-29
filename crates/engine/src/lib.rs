//! The Great Work engine, ported from `src/shared/greatwork-engine`. See README.md for this crate's contract.
//!
//! ```
//! use brightboost_engine::{js::Value, studio::StudioDraft};
//!
//! let body = r#"{"v":1,"mode":"open","levelKey":null,"program":{"parts":[],"tapes":[]},
//!     "nameSeed":{"adj1":"a1.brave","adj2":"a2.sun","noun":"n.forge","poolLocale":"en"},"iterations":0}"#;
//! let draft = StudioDraft::parse(Value::parse(body)?)?;
//! let result = draft.verify(|| false)?;
//! assert_eq!((result.cycles, result.solved), (1, false));
//! # Ok::<(), Box<dyn core::error::Error>>(())
//! ```
#![no_std]
extern crate alloc;

use alloc::string::String;
pub mod board;
mod cells;
pub mod chemistry;
pub mod machine;
pub mod molecule;
pub mod sim;
pub mod studio;
pub mod studio_names;
mod trace;
pub mod validation;
mod write;

pub use brightboost_shared::js;
pub use machine::Machine;
pub use sim::{RunError, RunResult, Simulation};
pub use validation::{Finding, InvalidMachine};

/// `GREAT_WORK_ENGINE_VERSION`: saved with every verified run, so it stays the TypeScript engine's.
pub const VERSION: &str = "0.1.0-draft.720";
/// `GREAT_WORK_ENGINE_STUB_ID`: the health probe looks for it.
pub const STUB_ID: &str = "greatwork-engine-stub-730";

/// `describeGreatWorkEngine`.
#[must_use]
pub fn describe(id: &str, version: &str) -> String {
    [id, version].join("@")
}

/// `runMachine`, on a machine already checked.
#[must_use]
pub fn run(machine: &Machine) -> RunResult {
    let mut sim = Simulation::new(machine);
    while !sim.finished() {
        sim.step();
    }
    sim.into_result()
}
