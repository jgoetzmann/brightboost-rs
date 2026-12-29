//! `backend/src/validation/schemas.ts`: the shapes several routes share.

use std::sync::LazyLock;

use crate::http::reply::{Stop, refuse};
use crate::js::{self, Js};
use crate::services::games;
use crate::zod::{
    Issue, Schema, any, array, boolean, enumeration, first_message, number, object, string, tuple,
};

/// A day. No play or checkpoint is longer.
const LONGEST_PLAY_S: usize = 86_400;
/// `Number.MAX_SAFE_INTEGER`.
const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;
pub const BANDS: &[&str] = &["k2", "g3_5"];

/// What the body holds; refused with the first complaint if it does not fit.
pub fn parsed(schema: &Schema, body: &Js) -> Result<Js, Stop> {
    match schema.parse(body) {
        Ok(parsed) => Ok(parsed),
        Err(issues) => refuse(400, first_message(&issues)),
    }
}

fn only(text: &str, allowed: fn(u8) -> bool) -> bool {
    !text.is_empty() && text.bytes().all(allowed)
}

/// Text that cannot open an HTML tag.
pub fn safe_string() -> Schema {
    string().regex(
        |s| !s.contains(['<', '>']),
        Some("Input cannot contain HTML characters (< or >)"),
    )
}

pub static ID: LazyLock<Schema> = LazyLock::new(|| {
    string()
        .min_msg(1, "ID is required")
        .max_msg(50, "ID too long")
        .regex(
            |s| only(s, |b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'),
            Some("Invalid ID format"),
        )
});

pub static SLUG: LazyLock<Schema> = LazyLock::new(|| {
    string()
        .min_msg(1, "Slug is required")
        .max_msg(100, "Slug too long")
        .regex(
            |s| {
                only(s, |b| {
                    b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'
                })
            },
            Some("Invalid slug format (only lowercase, numbers, hyphens)"),
        )
});

pub static LEVEL: LazyLock<Schema> = LazyLock::new(|| {
    string()
        .min_msg(1, "Level is required")
        .max_msg(20, "Level too long")
        .regex(
            |s| only(s, |b| b.is_ascii_alphanumeric() || b == b'-'),
            Some("Invalid level format (only alphanumeric and hyphens)"),
        )
});

/// A person's name.
pub fn name() -> Schema {
    safe_string()
        .min_msg(1, "Name is required")
        .max_msg(100, "Name too long")
}

/// Seconds of play or of answering.
pub fn time_spent() -> Schema {
    number()
        .int()
        .nonnegative()
        .max_msg(LONGEST_PLAY_S, "Time spent cannot exceed 24 hours")
}

pub static CHECKPOINT: LazyLock<Schema> = LazyLock::new(|| {
    object([
        ("studentId", string().max(100)),
        ("moduleSlug", SLUG.clone()),
        ("lessonId", string().max(100)),
        ("activityId", string().max(100)),
        ("timeSpentS", time_spent()),
        ("completed", boolean().optional()),
    ])
});

/// A finished activity. What a game says about itself is checked against that
/// game's own schema, and refused for a game that has none.
pub static COMPLETION: LazyLock<Schema> = LazyLock::new(|| {
    let count = |max| number().int().nonnegative().max(max).optional();
    let reading = || number().int().min(0).max(6);
    let field_report = object([
        ("conditionId", enumeration(&["normal", "storm", "mixed"])),
        ("prediction", enumeration(&["mesh", "reed", "close"])),
        ("inflowMatched", boolean()),
        ("intervalMatched", boolean()),
        ("trials", array(tuple([reading(), reading()])).min(1).max(5)),
        (
            "controlAnswer",
            enumeration(&["fixed", "module", "value"]).nullable(),
        ),
        (
            "claimAnswer",
            enumeration(&["mesh", "reed", "close", "drink"]),
        ),
    ]);
    let saved_machine = object([
        ("id", string().uuid(None)),
        (
            "revision",
            number().int().positive().at_most(MAX_SAFE_INTEGER, None),
        ),
    ]);
    let key = string().regex(
        is_game_key,
        Some("gameKey must be snake_case ascii (max 50)"),
    );
    let result = object([
        ("gameKey", key.optional()),
        ("score", count(10_000)),
        ("total", count(10_000)),
        ("streakMax", count(10_000)),
        ("roundsCompleted", count(1000)),
        ("reedlightReport", field_report.strict().optional()),
        ("greatWorkSave", saved_machine.strict().optional()),
        ("gameSpecific", any().optional()),
    ]);
    object([
        ("attemptId", string().uuid(None).optional()),
        ("gradeBand", enumeration(BANDS).optional()),
        ("moduleSlug", SLUG.clone()),
        ("lessonId", string().max(100).optional().nullable()),
        (
            "activityId",
            string().min_msg(1, "Activity ID required").max(100),
        ),
        ("timeSpentS", time_spent().optional().default(0.0)),
        ("result", result.super_refine(game_report).optional()),
    ])
});

/// `/^[a-z][a-z0-9_]{0,49}$/`.
fn is_game_key(text: &str) -> bool {
    text.len() <= 50
        && text.starts_with(|c: char| c.is_ascii_lowercase())
        && only(text, |b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'
        })
}

fn game_report(result: &Js, issues: &mut Vec<Issue>) {
    let Some(report) = result.get("gameSpecific") else {
        return;
    };
    let key = result.get("gameKey").and_then(Js::as_str);
    let message = match key.filter(|key| !key.is_empty()) {
        None => "gameSpecific requires gameKey".to_owned(),
        Some(key) => match games::report_schema(key) {
            None => format!("gameSpecific not accepted for gameKey \"{key}\""),
            Some(schema)
                if js::stringify(report).len() > games::MOST_BYTES
                    || schema.parse(report).is_err() =>
            {
                format!("gameSpecific failed validation for gameKey \"{key}\"")
            }
            Some(_) => return,
        },
    };
    issues.push(Issue::custom(vec!["gameSpecific".into()], message));
}

/// `z.string().max(40).datetime({ offset: true })`.
pub static TIMESTAMP: LazyLock<Schema> = LazyLock::new(|| string().max(40).datetime_with_offset());
