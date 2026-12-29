//! Classroom experiments: the sports field and the gear train (`workshop.ts`). Only the controlled choices are
//! saved; results are derived again when work is opened.
use super::Band;
use crate::js::{Value, number::round};

crate::string_enum! {
    pub enum Sport { Dash = "dash", Jump = "jump", Toss = "toss" }
}
crate::string_enum! {
    pub enum Thought { Shorter = "shorter", Same = "same", Farther = "farther" }
}
crate::string_enum! {
    pub enum Pace { Slow = "slow", Same = "same", Fast = "fast" }
}

pub const SETTINGS: [u8; 3] = [0, 1, 2];
/// Launch angles for the toss, in degrees, by setting.
pub const ANGLES: [u8; 3] = [15, 30, 45];
/// The transfer question: reach 14 with the power fixed at 60.
pub const TRANSFER_TARGET: f64 = 14.0;
pub const TRANSFER_POWER: f64 = 60.0;
pub const WHEELS: [u8; 3] = [8, 12, 16];
pub const PARTNER_GOALS: [f64; 3] = [0.5, 1.0, 2.0];

/// The highest power a saved card may hold.
const FULL_POWER: f64 = 100.0;
/// A score loses one point for each twentieth of the event's range between the flag and the landing.
const SCORE_STEPS: f64 = 20.0;
const TOP_SCORE: f64 = 10.0;

/// `Math.sin(2 * angle * Math.PI / 180)` for each setting and `Math.sin(Math.PI / 3)`, as V8 computes them.
/// Written out because a platform's `sin` may differ in the last bit; the differential test reads V8's again.
const SIN_DOUBLE_ANGLE: [f64; 3] = [0.499_999_999_999_999_94, 0.866_025_403_784_438_6, 1.0];
const SIN_60: f64 = 0.866_025_403_784_438_6;

impl Sport {
    /// The flag each event aims for.
    #[must_use]
    pub const fn goal(self) -> f64 {
        match self {
            Self::Dash => 4.5,
            Self::Jump => 1.4,
            Self::Toss => 10.0,
        }
    }

    /// The least and greatest distance power alone can give.
    #[must_use]
    pub const fn scale(self) -> [f64; 2] {
        match self {
            Self::Dash => [3.0, 6.0],
            Self::Jump => [0.8, 2.0],
            Self::Toss => [0.0, 20.0],
        }
    }
}

fn round_to_tenth(x: f64) -> f64 {
    round(x * 10.0) / 10.0
}

/// The distance one try gives. `setting` is an index into [`SETTINGS`].
///
/// # Panics
/// On a setting above 2, which the type in TypeScript rules out.
#[must_use]
pub fn reading(event: Sport, power: f64, setting: u8) -> f64 {
    let [low, high] = event.scale();
    let base = low + ((high - low) * power) / 100.0;
    match event {
        Sport::Toss => round_to_tenth((base * SIN_DOUBLE_ANGLE[usize::from(setting)]) / SIN_60),
        Sport::Dash => round_to_tenth(base + (f64::from(setting) - 1.0) * 0.5),
        Sport::Jump => round_to_tenth(base + (f64::from(setting) - 1.0) * 0.2),
    }
}

/// Signed distance from the flag, to a tenth.
#[must_use]
pub fn error_from_flag(value: f64, flag: f64) -> f64 {
    round_to_tenth(value - flag)
}

/// 0 to 10.
#[must_use]
pub fn score_distance(event: Sport, value: f64) -> f64 {
    let [low, high] = event.scale();
    let miss = error_from_flag(value, event.goal()).abs() * SCORE_STEPS / (high - low);
    let score = TOP_SCORE - round(miss);
    // `Math.max(0, score)`, which passes `NaN` on.
    if score < 0.0 { 0.0 } else { score }
}

/// Driver, idler, output: tooth counts.
pub type Train = [u8; 3];

/// A repair puzzle: find the wheel that makes the train turn at `goal`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Machine {
    pub drive: u8,
    /// Which end is missing: 2 the output, 0 the driver.
    pub gap: u8,
    pub middle: u8,
    pub goal: f64,
}

/// Signed turns for one clockwise input turn. The idler reverses direction and cannot change the final ratio.
#[must_use]
pub fn mesh([driver, idler, output]: Train) -> [f64; 3] {
    let [driver, idler, output] = [driver, idler, output].map(f64::from);
    [1.0, -driver / idler, driver / output]
}

#[must_use]
pub const fn train(machine: Machine, wheel: u8) -> Train {
    if machine.gap == 2 {
        [machine.drive, machine.middle, wheel]
    } else {
        [wheel, machine.middle, machine.drive]
    }
}

/// The wheels that repair this machine.
pub fn repairs(machine: Machine) -> impl Iterator<Item = u8> {
    WHEELS
        .into_iter()
        .filter(move |wheel| mesh(train(machine, *wheel))[2] == machine.goal)
}

#[must_use]
pub fn pace(turns: f64) -> Pace {
    if turns > 1.0 {
        Pace::Fast
    } else if turns == 1.0 {
        Pace::Same
    } else {
        Pace::Slow
    }
}

#[must_use]
pub fn ratio_label(ratio: f64) -> &'static str {
    const LABELS: [(f64, &str); 6] = [
        (1.0, "1"),
        (0.5, "½"),
        (2.0, "2"),
        (1.5, "1½"),
        (4.0 / 3.0, "1⅓"),
        (0.75, "¾"),
    ];
    LABELS
        .iter()
        .find(|(value, _)| *value == ratio)
        .map_or("⅔", |(_, label)| label)
}

const fn puzzle(drive: u8, middle: u8, gap: u8, goal: f64) -> Machine {
    Machine {
        drive,
        gap,
        middle,
        goal,
    }
}

const K2_ROUNDS: [Machine; 7] = [
    puzzle(12, 8, 2, 1.0),
    puzzle(16, 12, 2, 2.0),
    puzzle(8, 12, 2, 0.5),
    puzzle(16, 8, 2, 1.0),
    puzzle(8, 16, 0, 2.0),
    puzzle(16, 12, 0, 0.5),
    puzzle(8, 12, 0, 1.0),
];
const G35_ROUNDS: [Machine; 7] = [
    K2_ROUNDS[0],
    K2_ROUNDS[1],
    K2_ROUNDS[2],
    puzzle(12, 16, 2, 1.5),
    puzzle(16, 8, 0, 0.75),
    puzzle(12, 8, 0, 4.0 / 3.0),
    puzzle(8, 16, 2, 2.0 / 3.0),
];

#[must_use]
pub const fn gear_rounds(band: Band) -> &'static [Machine; 7] {
    match band {
        Band::K2 => &K2_ROUNDS,
        Band::G35 => &G35_ROUNDS,
    }
}

/// The puzzle a saved pair stands for: a 12-tooth idler and a missing output wheel.
#[must_use]
pub const fn from_pair(drive: u8, goal: f64) -> Machine {
    puzzle(drive, 12, 2, goal)
}

/// A version 1 record for a known band with these fields and no others.
fn is_record(value: &Value, fields: &[&str]) -> bool {
    value
        .fields()
        .is_some_and(|own| own.len() == fields.len() + 2)
        && value.get("v").and_then(Value::number) == Some(1.0)
        && Band::from_value(value.get("band")).is_some()
        && fields.iter().all(|field| value.get(field).is_some())
}

/// Is this a saved field card?
#[must_use]
pub fn valid_card(card: &Value) -> bool {
    is_record(card, &["event", "power", "setting", "thought"])
        && Sport::from_value(card.get("event")).is_some()
        && card
            .get("power")
            .and_then(Value::number)
            .is_some_and(|p| crate::js::number::is_integer(p) && (0.0..=FULL_POWER).contains(&p))
        && one_of(card.get("setting"), &SETTINGS).is_some()
        && Thought::from_value(card.get("thought")).is_some()
}

/// Is this a saved gear machine, broken by its fault and either unrepaired or repaired by the one right wheel?
#[must_use]
pub fn valid_machine(machine: &Value) -> bool {
    if !is_record(machine, &["drive", "fault", "goal", "fix"]) {
        return false;
    }
    let goal = machine.get("goal").and_then(Value::number);
    let (Some(drive), Some(fault), Some(goal)) = (
        one_of(machine.get("drive"), &WHEELS),
        one_of(machine.get("fault"), &WHEELS),
        goal.filter(|goal| PARTNER_GOALS.contains(goal)),
    ) else {
        return false;
    };
    let mut possible = repairs(from_pair(drive, goal));
    let (Some(wheel), None) = (possible.next(), possible.next()) else {
        return false;
    };
    wheel != fault
        && match machine.get("fix") {
            Some(Value::Null) => true,
            fix => one_of(fix, &[wheel]).is_some(),
        }
}

fn one_of(value: Option<&Value>, choices: &[u8]) -> Option<u8> {
    let x = value?.number()?;
    choices.iter().copied().find(|c| f64::from(*c) == x)
}
