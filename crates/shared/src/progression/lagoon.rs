//! Lupa's Lagoon: the one-qubit path model shared by the game and the progress writer (`lagoon.ts`).
//!
//! A bead is a fresh qubit, a path a row of stones. Flip is X, Swirl is H, Peek measures part-way. X and H map
//! the four states a bead can reach onto themselves, so the table is exact and needs no amplitudes.
use super::Band;
use crate::js::number::to_uint32;
use alloc::{string::String, vec::Vec};
use core::f64::consts::FRAC_1_SQRT_2;

pub const LAGOON_MODEL_VERSION: f64 = 1.0;
/// A bead draws at most once for each slot and once more for the end reading.
pub const MAX_SLOTS: usize = 4;

crate::string_enum! {
    pub enum Stone { Flip = "flip", Swirl = "swirl", Peek = "peek" }
}
crate::string_enum! {
    /// |0⟩, |1⟩, |+⟩ and |−⟩, up to a global phase.
    pub enum Bead { Zero = "zero", One = "one", Plus = "plus", Minus = "minus" }
}
crate::string_enum! {
    /// What a path can show at its end.
    pub enum Outcomes { Zero = "zero", One = "one", Both = "both" }
}
crate::string_enum! {
    pub enum Reflection { Order = "order", Peek = "peek", Again = "again" }
}
crate::string_enum! {
    /// What `checkLagoonEvidence` answers.
    pub enum EvidenceVerdict {
        Ok = "ok",
        WrongVersion = "wrongVersion",
        WrongCount = "wrongCount",
        WrongPath = "wrongPath",
    }
}

/// A slot on the path: a stone or nothing.
pub type Slot = Option<Stone>;

/// What a reading shows: `true` for 1.
pub type Bit = bool;

const fn settled(bit: Bit) -> Bead {
    if bit { Bead::One } else { Bead::Zero }
}

/// A Flip (X) on a bead no one is looking at.
#[must_use]
pub const fn flip(bead: Bead) -> Bead {
    match bead {
        Bead::Zero => Bead::One,
        Bead::One => Bead::Zero,
        same @ (Bead::Plus | Bead::Minus) => same,
    }
}

/// A Swirl (H) on a bead no one is looking at.
#[must_use]
pub const fn swirl(bead: Bead) -> Bead {
    match bead {
        Bead::Zero => Bead::Plus,
        Bead::One => Bead::Minus,
        Bead::Plus => Bead::Zero,
        Bead::Minus => Bead::One,
    }
}

/// The state as `[amplitude of 0, amplitude of 1]`.
#[must_use]
pub const fn amplitudes(bead: Bead) -> [f64; 2] {
    match bead {
        Bead::Zero => [1.0, 0.0],
        Bead::One => [0.0, 1.0],
        Bead::Plus => [FRAC_1_SQRT_2, FRAC_1_SQRT_2],
        Bead::Minus => [FRAC_1_SQRT_2, -FRAC_1_SQRT_2],
    }
}

/// X on an amplitude pair.
#[must_use]
pub const fn flip_matrix([a, b]: [f64; 2]) -> [f64; 2] {
    [b, a]
}

/// H on an amplitude pair.
#[must_use]
pub fn swirl_matrix([a, b]: [f64; 2]) -> [f64; 2] {
    [FRAC_1_SQRT_2 * (a + b), FRAC_1_SQRT_2 * (a - b)]
}

/// Born's rule: the chance that a reading shows 1.
#[must_use]
pub const fn chance_of_one_now(bead: Bead) -> f64 {
    match bead {
        Bead::Zero => 0.0,
        Bead::One => 1.0,
        Bead::Plus | Bead::Minus => 0.5,
    }
}

/// The exact chance that the end reading is 1. A Peek splits a swirled bead into two equal halves, so the sum
/// stays exact in binary fractions.
#[must_use]
pub fn chance_of_one(start: Bit, path: &[Slot]) -> f64 {
    // Only four states exist, so branches that meet can be merged: all weights are exact.
    let mut weight = [0.0; Bead::ALL.len()];
    weight[settled(start) as usize] = 1.0;
    for stone in path.iter().flatten() {
        let mut next = [0.0; Bead::ALL.len()];
        for bead in Bead::ALL {
            let here = weight[*bead as usize];
            match stone {
                Stone::Flip => next[flip(*bead) as usize] += here,
                Stone::Swirl => next[swirl(*bead) as usize] += here,
                Stone::Peek => {
                    let one = chance_of_one_now(*bead);
                    next[Bead::Zero as usize] += here * (1.0 - one);
                    next[Bead::One as usize] += here * one;
                }
            }
        }
        weight = next;
    }
    Bead::ALL
        .iter()
        .map(|bead| weight[*bead as usize] * chance_of_one_now(*bead))
        .sum()
}

#[must_use]
pub fn outcomes_of(start: Bit, path: &[Slot]) -> Outcomes {
    let one = chance_of_one(start, path);
    if one == 0.0 {
        Outcomes::Zero
    } else if one == 1.0 {
        Outcomes::One
    } else {
        Outcomes::Both
    }
}

/// Seeded variation, version 1: the same seed, bead and step always give the same value in `[0, 1)`.
#[must_use]
pub fn lagoon_draw(seed: f64, bead: f64, step: f64) -> f64 {
    const TWO_32: f64 = 4_294_967_296.0;
    let mut x = to_uint32(seed)
        ^ to_uint32(bead + 1.0).wrapping_mul(0x9E37_79B1)
        ^ to_uint32(step + 1.0).wrapping_mul(0x85EB_CA6B);
    x = (x ^ (x >> 16)).wrapping_mul(0x21F0_AAAD);
    x = (x ^ (x >> 15)).wrapping_mul(0x735A_2D97);
    x ^= x >> 15;
    f64::from(x) / TWO_32
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BeadRun {
    /// The bead after each slot. An empty slot repeats the last state.
    pub trace: Vec<Bead>,
    /// What was seen at each slot that held a Peek.
    pub peeks: Vec<Option<Bit>>,
    pub result: Bit,
}

/// Sends one fresh bead down a path. `bead` is the learner's running count.
#[must_use]
pub fn send_bead(start: Bit, path: &[Slot], seed: f64, bead: f64) -> BeadRun {
    let read = |state: Bead, step: usize| match state {
        Bead::Zero => false,
        Bead::One => true,
        Bead::Plus | Bead::Minus => lagoon_draw(seed, bead, step as f64) >= 0.5,
    };
    let mut state = settled(start);
    let mut trace = Vec::with_capacity(path.len());
    let mut peeks = Vec::with_capacity(path.len());
    for (step, stone) in path.iter().enumerate() {
        let mut seen = None;
        match stone {
            Some(Stone::Peek) => {
                let bit = read(state, step);
                seen = Some(bit);
                state = settled(bit);
            }
            Some(Stone::Flip) => state = flip(state),
            Some(Stone::Swirl) => state = swirl(state),
            None => {}
        }
        trace.push(state);
        peeks.push(seen);
    }
    BeadRun {
        trace,
        peeks,
        result: read(state, MAX_SLOTS),
    }
}

/// F, S and P in slot order, `_` for an empty slot.
#[must_use]
pub fn encode_path(path: &[Slot]) -> String {
    let letter = |slot: &Slot| match slot {
        Some(Stone::Flip) => 'F',
        Some(Stone::Swirl) => 'S',
        Some(Stone::Peek) => 'P',
        None => '_',
    };
    path.iter().map(letter).collect()
}

/// Reads up to [`MAX_SLOTS`] letters. Anything else is `None`.
#[must_use]
pub fn decode_path(code: &str) -> Option<Vec<Slot>> {
    if code.len() > MAX_SLOTS {
        return None;
    }
    code.bytes()
        .map(|letter| match letter {
            b'F' => Some(Some(Stone::Flip)),
            b'S' => Some(Some(Stone::Swirl)),
            b'P' => Some(Some(Stone::Peek)),
            b'_' => Some(None),
            _ => None,
        })
        .collect()
}

/// The path without its empty slots.
#[must_use]
pub fn stones_of(code: &str) -> String {
    code.replace('_', "")
}

/// A wish: what the path must show, and the stones it must use.
#[derive(Clone, Copy, Debug)]
pub struct Target {
    pub want: Outcomes,
    pub need: &'static [Stone],
}

#[derive(Clone, Copy, Debug)]
pub struct Station {
    pub id: &'static str,
    pub start: Bit,
    pub slots: usize,
    /// The stones this place offers.
    pub tray: &'static [Stone],
    /// The pictured starting path.
    pub example: &'static str,
    /// When set, these stones exactly, no more and no fewer.
    pub exact: Option<&'static [Stone]>,
    pub targets: &'static [Target],
}

const fn want(want: Outcomes, need: &'static [Stone]) -> Target {
    Target { want, need }
}

use Stone::{Flip, Peek, Swirl};

/// The trail in teaching order.
pub const TRAIL: [Station; 6] = [
    Station {
        id: "landing",
        start: false,
        slots: 1,
        tray: &[Flip],
        example: "_",
        exact: None,
        targets: &[want(Outcomes::One, &[])],
    },
    Station {
        id: "falls",
        start: false,
        slots: 3,
        tray: &[Flip],
        example: "FF_",
        exact: None,
        targets: &[want(Outcomes::One, &[])],
    },
    Station {
        id: "sands",
        start: false,
        slots: 2,
        tray: &[Swirl, Flip],
        example: "__",
        exact: None,
        targets: &[want(Outcomes::Both, &[])],
    },
    Station {
        id: "pool",
        start: false,
        slots: 3,
        tray: &[Swirl, Flip],
        example: "S__",
        exact: None,
        targets: &[want(Outcomes::Zero, &[Swirl])],
    },
    Station {
        id: "point",
        start: false,
        slots: 3,
        tray: &[Swirl, Peek, Flip],
        example: "S_S",
        exact: None,
        targets: &[want(Outcomes::Both, &[Peek])],
    },
    Station {
        id: "bridge",
        start: false,
        slots: 3,
        tray: &[Swirl, Flip],
        example: "SSF",
        exact: Some(&[Swirl, Swirl, Flip]),
        targets: &[want(Outcomes::One, &[]), want(Outcomes::Zero, &[])],
    },
];

const FAR_LIGHT_K2: Station = Station {
    id: "light",
    start: true,
    slots: 3,
    tray: &[Flip, Swirl],
    example: "___",
    exact: None,
    targets: &[want(Outcomes::Zero, &[]), want(Outcomes::Both, &[])],
};
const FAR_LIGHT_G35: Station = Station {
    id: "light",
    start: true,
    slots: 3,
    tray: &[Flip, Swirl, Peek],
    example: "___",
    exact: None,
    targets: &[
        want(Outcomes::Zero, &[Swirl]),
        want(Outcomes::Both, &[Peek]),
        want(Outcomes::One, &[Swirl]),
    ],
};

/// The independent challenge. Its beads start as 1, which the trail never uses.
#[must_use]
pub const fn far_light(band: Band) -> &'static Station {
    match band {
        Band::K2 => &FAR_LIGHT_K2,
        Band::G35 => &FAR_LIGHT_G35,
    }
}

/// The whole trail for a band, the challenge last.
pub fn trail_for(band: Band) -> impl Iterator<Item = &'static Station> {
    TRAIL.iter().chain([far_light(band)])
}

/// Does this path grant this wish? Decided from the stones alone, by exact arithmetic.
#[must_use]
pub fn grants(station: &Station, target: &Target, code: &str) -> bool {
    let Some(path) = decode_path(code) else {
        return false;
    };
    let stones = || path.iter().flatten();
    path.len() == station.slots
        && stones().all(|stone| station.tray.contains(stone))
        && station.exact.is_none_or(|exact| {
            Stone::ALL.iter().all(|stone| {
                stones().filter(|s| *s == stone).count()
                    == exact.iter().filter(|s| *s == stone).count()
            })
        })
        && target.need.iter().all(|need| stones().any(|s| s == need))
        && outcomes_of(station.start, &path) == target.want
}

/// The part of a finished trail that is judged. `kept`, `changed`, `ways` and `reflection` are saved, not judged.
#[derive(Clone, Copy, Debug)]
pub struct LagoonEvidence<'a, S> {
    pub v: f64,
    pub band: Band,
    /// One kept path for each wish, in trail order.
    pub solved: &'a [S],
}

fn wishes(band: Band) -> impl Iterator<Item = (&'static Station, &'static Target)> {
    trail_for(band).flat_map(|station| station.targets.iter().map(move |target| (station, target)))
}

/// How many wishes a finished trail answers in this band.
#[must_use]
pub fn wish_count(band: Band) -> usize {
    wishes(band).count()
}

/// Evidence counts only when every kept path grants its wish.
#[must_use]
pub fn check_lagoon_evidence<S: AsRef<str>>(evidence: &LagoonEvidence<'_, S>) -> EvidenceVerdict {
    if evidence.v != LAGOON_MODEL_VERSION {
        return EvidenceVerdict::WrongVersion;
    }
    if evidence.solved.len() != wish_count(evidence.band) {
        return EvidenceVerdict::WrongCount;
    }
    let granted = wishes(evidence.band)
        .zip(evidence.solved)
        .all(|((station, target), code)| grants(station, target, code.as_ref()));
    if granted {
        EvidenceVerdict::Ok
    } else {
        EvidenceVerdict::WrongPath
    }
}
