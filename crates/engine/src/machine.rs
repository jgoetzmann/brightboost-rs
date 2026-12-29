//! A machine that has been checked, and what it costs (`types.ts`, `scoring.ts`).
use crate::{
    board::{ArmShape, Axial, Bounds},
    chemistry::{Element, Glyph},
    molecule::Molecule,
    validation::{InvalidMachine, LevelFields, check},
};
use alloc::{string::String, vec::Vec};
use brightboost_shared::{js::Value, string_enum};

string_enum! {
    pub enum Mode { Target = "target", Open = "open" }
}
string_enum! {
    /// One instruction, one tick.
    pub enum Chip {
        Grab = "GRAB",
        Drop = "DROP",
        RotateCw = "ROTATE_CW",
        RotateCcw = "ROTATE_CCW",
        Wait = "WAIT",
        Reset = "RESET",
        Repeat = "REPEAT",
    }
}

/// A cell someone wrote down. JavaScript hands their object on, so a trace shows their key order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub at: Axial,
    /// `{"r":…,"q":…}` rather than the usual order.
    pub r_first: bool,
}

#[derive(Clone, Debug)]
pub struct Arm {
    pub id: i32,
    pub shape: ArmShape,
    pub(crate) anchor_r_first: bool,
    /// Where it points when the run starts, and where RESET returns it.
    pub facing: i32,
    /// Its tape. An arm without one never moves.
    pub chips: Vec<Chip>,
}

#[derive(Clone, Copy, Debug)]
pub struct PlacedGlyph {
    pub id: i32,
    pub glyph: Glyph,
}

#[derive(Clone, Copy, Debug)]
pub struct Dispenser {
    pub id: i32,
    pub at: Place,
    pub element: Element,
}

/// TypeScript's `track` is not here: validation refuses every one.
#[derive(Clone, Debug)]
pub enum Part {
    Arm(Arm),
    Glyph(PlacedGlyph),
    Dispenser(Dispenser),
    Acceptor { id: i32, at: Place },
}

impl Part {
    #[must_use]
    pub const fn id(&self) -> i32 {
        match self {
            Self::Arm(arm) => arm.id,
            Self::Glyph(glyph) => glyph.id,
            Self::Dispenser(dispenser) => dispenser.id,
            Self::Acceptor { id, .. } => *id,
        }
    }

    /// `partCost`.
    #[must_use]
    pub const fn cost(&self) -> i32 {
        const EACH_EXTRA_REACH: i32 = 10;
        match self {
            Self::Arm(arm) => {
                let grabbers = match arm.shape.grabbers {
                    1 => 20,
                    2 | 3 => 30,
                    _ => 40,
                };
                grabbers + EACH_EXTRA_REACH * (arm.shape.reach - 1)
            }
            Self::Glyph(placed) => placed.glyph.kind.def().cost,
            Self::Dispenser(_) | Self::Acceptor { .. } => 0,
        }
    }
}

/// What a target level asks for.
#[derive(Clone, Debug)]
pub struct Goal {
    pub molecule: Molecule,
    pub count: i32,
    pub canonical: String,
}

impl Goal {
    pub(crate) fn new(molecule: Molecule, count: i32) -> Self {
        Self {
            canonical: molecule.canonicalize(),
            molecule,
            count,
        }
    }
}

/// A level and a program that passed every check. There is no other way to make one, so a simulation never
/// meets a bad part.
#[derive(Clone, Debug)]
pub struct Machine {
    /// Set in target mode only.
    pub(crate) goal: Option<Goal>,
    pub(crate) max_ticks: i32,
    pub(crate) bounds: Bounds,
    /// Which of `minQ`, `maxQ`, `minR`, `maxR` the level wrote first, second, third and last.
    pub(crate) bounds_order: [u8; 4],
    /// Sorted.
    pub(crate) walls: Vec<Axial>,
    /// The level's fixed parts, then the learner's.
    pub(crate) parts: Vec<Part>,
    pub(crate) instructions: i32,
}

impl Machine {
    /// `assertMachine`: checks a `LevelSpec` and a `MachineSpec`.
    ///
    /// # Errors
    /// Every finding, in TypeScript's order.
    pub fn parse(level: &Value, program: &Value) -> Result<Self, InvalidMachine> {
        check(LevelFields::Json(level), program)
    }

    #[must_use]
    pub const fn goal(&self) -> Option<&Goal> {
        self.goal.as_ref()
    }

    #[must_use]
    pub const fn max_ticks(&self) -> i32 {
        self.max_ticks
    }

    #[must_use]
    pub const fn bounds(&self) -> Bounds {
        self.bounds
    }

    #[must_use]
    pub fn parts(&self) -> &[Part] {
        &self.parts
    }

    /// `totalCost`, fixed parts included.
    #[must_use]
    pub fn cost(&self) -> i32 {
        self.parts.iter().map(Part::cost).sum()
    }

    /// `countInstructions`: chips on every tape.
    #[must_use]
    pub const fn instructions(&self) -> i32 {
        self.instructions
    }
}
