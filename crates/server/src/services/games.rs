//! `backend/src/validation/gameSpecific.ts`: which game an activity runs, and
//! what each game may report about a play.

use std::sync::LazyLock;

use crate::js::{self, Js};
use crate::zod::{Schema, array, boolean, enumeration, literal, number, object, string};

/// The largest report kept, as JSON.
pub const MOST_BYTES: usize = 4096;
/// A day: a tab left open in the middle of a lap must not refuse the finish.
const LONGEST_RUN_S: f64 = 86_400.0;
/// Keys that name the same game: content written for an older version of it
/// runs in the current one, which reports its own key.
const ALIASES: [[&str; 2]; 3] = [
    ["boost_path_planner", "sequence_drag_drop"],
    ["rhymo_rhyme_rocket", "rhyme_ride_unity"],
    ["buddy_garden_sort", "bounce_buds_unity"],
];
const EVENTS: &[&str] = &["dash", "jump", "toss"];
const BANDS: &[&str] = &["k2", "g3_5"];

type Reports = Vec<(&'static str, Schema)>;

static REPORTS: LazyLock<Reports> = LazyLock::new(|| {
    let up_to = |max: usize| number().int().nonnegative().max(max);
    let run = || {
        object([
            (
                "time",
                number().at_least(0.0, None).at_most(LONGEST_RUN_S, None),
            ),
            ("bumps", up_to(10)),
            ("smoothness", up_to(100)),
        ])
        .strict()
        .nullable()
    };
    let path = string().regex(
        |s| (1..=4).contains(&s.len()) && s.bytes().all(|b| b"FSP_".contains(&b)),
        None,
    );
    let lagoon = object([
        ("v", literal(1.0)),
        ("band", enumeration(BANDS)),
        ("solved", array(path).min(9).max(10)),
        ("kept", up_to(999)),
        ("changed", up_to(9999)),
        ("ways", up_to(40)),
        ("reflection", enumeration(&["order", "peek", "again"])),
    ]);
    let lantern = object([
        ("examples", literal(4.0)),
        ("revisions", up_to(10_000)),
        ("reflection", enumeration(&["crown", "examples"])),
    ]);
    let sparbots = object([
        ("cardsKept", up_to(24)),
        ("revisions", up_to(10_000)),
        ("reflection", enumeration(&["examples", "clue", "change"])),
    ]);
    let gears = object([
        ("v", literal(2.0).optional()),
        ("correctCount", up_to(1000)),
        ("attempts", up_to(10_000)),
        ("requiredRounds", number().int().min(1).max(1000)),
    ]);
    let measure = object([
        ("dash", up_to(10)),
        ("jump", up_to(10)),
        ("toss", up_to(10)),
        ("impEvent", enumeration(EVENTS).nullable()),
        ("impScore", up_to(10)),
        ("exitCorrect", boolean()),
    ]);
    let quantum = object([
        ("maxStreak", up_to(200)),
        ("totalAttempted", up_to(10_000)),
        ("sectorsCleared", up_to(50)),
        ("powerUpsUsed", up_to(10_000)),
    ]);
    let tank = object([("totalChips", up_to(10_000)), ("retries", up_to(10_000))]);
    let race = object([
        (
            "upgrade",
            enumeration(&["grip", "speed", "steering"]).nullable(),
        ),
        ("run1", run()),
        ("run2", run()),
        ("exitCorrect", boolean()),
    ]);
    let planner = object([("attempts", up_to(10_000))]);
    vec![
        ("lupas_lagoon", lagoon.strict()),
        ("lantern_grove", lantern.strict()),
        ("sparbots", sparbots.strict()),
        ("gotcha_gears_unity", gears.strict().refine(possible, None)),
        ("move_measure", measure.strict()),
        ("quantum_quest", quantum.strict()),
        ("tank_trek", tank.strict()),
        ("qualify_tune_race", race.strict()),
        ("boost_path_planner", planner.strict()),
    ]
});

/// No more correct catches than rounds or attempts.
fn possible(report: &Js) -> bool {
    let count = |key| report.get(key).and_then(Js::as_f64).unwrap_or_default();
    count("correctCount") <= count("requiredRounds") && count("correctCount") <= count("attempts")
}

/// What a game may report, if it may report anything.
pub fn report_schema(key: &str) -> Option<&'static Schema> {
    REPORTS
        .iter()
        .find(|(name, _)| *name == key)
        .map(|(_, schema)| schema)
}

pub fn is_same_game(declared: &str, submitted: &str) -> bool {
    declared == submitted
        || ALIASES
            .iter()
            .any(|group| group.contains(&declared) && group.contains(&submitted))
}

/// What the server reads of an activity's stored content.
#[derive(Debug, Default, PartialEq)]
pub struct Declared {
    /// The game it runs in, if it names one.
    pub key: Option<String>,
    /// How many rounds it lists.
    pub rounds: usize,
}

impl Declared {
    pub fn read(content: Option<&str>) -> Self {
        let Some(content) = content.and_then(|text| js::parse(text).ok()) else {
            return Self::default();
        };
        Self {
            key: content
                .get("gameKey")
                .and_then(Js::as_str)
                .map(str::to_owned),
            rounds: content
                .get("rounds")
                .and_then(Js::as_arr)
                .map_or(0, <[_]>::len),
        }
    }
}

/// The game an activity declares in its stored content, if it declares one.
pub fn declared_key(content: Option<&str>) -> Option<String> {
    Declared::read(content).key
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_is_read_as_node_reads_it() {
        let accepts = |key: &str, text: &str| {
            let report = js::parse(text).unwrap_or(Js::Null);
            report_schema(key).is_some_and(|schema| schema.parse(&report).is_ok())
        };
        let gears = r#"{"correctCount":3,"attempts":4,"requiredRounds":3}"#;
        assert!(accepts("gotcha_gears_unity", gears));
        assert!(!accepts(
            "gotcha_gears_unity",
            r#"{"correctCount":4,"attempts":4,"requiredRounds":3}"#
        ));
        assert!(!accepts(
            "tank_trek",
            r#"{"totalChips":1,"retries":0,"x":1}"#
        ));
        assert!(!accepts("rhyme_ride_unity", "{}"));
    }

    #[test]
    fn older_keys_name_the_same_game() {
        assert!(is_same_game("sequence_drag_drop", "boost_path_planner"));
        assert!(!is_same_game("sequence_drag_drop", "bounce_buds_unity"));
    }

    #[test]
    fn content_that_is_not_json_declares_nothing() {
        assert_eq!(Declared::read(Some("<p>Read</p>")), Declared::default());
        let content = Declared::read(Some(r#"{"gameKey":"tank_trek","rounds":[1,2]}"#));
        assert_eq!(
            (content.key.as_deref(), content.rounds),
            (Some("tank_trek"), 2)
        );
    }
}
