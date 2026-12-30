//! Lists whose order no query decides. Postgres gives their rows as they lie on the disk, and where a
//! row lies depends on which of several writers came first. What is in them is compared, their order is
//! not.
use std::collections::BTreeSet;

use serde_json::Value;

/// The keys of an object, which JavaScript keeps in the order they were first written.
const KEYS: &str = "{}";
/// The lines of an answer that is not JSON.
const LINES: &str = "lines";

/// By endpoint and place in the answer; `*` is any item of a list and any key. `--shuffle` finds the
/// ones that are missing here.
const UNSORTED: &[(&str, &str)] = &[
    ("GET /api/auth/cohort-roster/:code", "/students"),
    ("GET /api/avatar/me", "/avatar/unlockedAbilities"),
    ("GET /api/classes/by-code/:code", "/students"),
    // By the time of the last change, which two machines share.
    ("GET /api/creations", ""),
    ("GET /api/experiments/:id/results", KEYS),
    ("GET /api/get-progress", "/progress"),
    ("GET /api/module-catalog/families", "/*/variants"),
    // By family and band, which two versions share.
    ("GET /api/module-catalog/variants", ""),
    // By level, which many share.
    ("GET /api/modules", ""),
    ("GET /api/pathways/challenges", KEYS),
    ("GET /api/pathways/cohorts/:id", "/enrollments"),
    (
        "GET /api/pathways/facilitator/cohort/:id/progress",
        "/learners",
    ),
    (
        "GET /api/pathways/facilitator/cohorts/:id/challenges",
        "/perStudent",
    ),
    ("GET /api/pathways/facilitator/cohorts/:id/export", LINES),
    ("GET /api/pathways/facilitator/learners", ""),
    ("GET /api/pathways/facilitator/learners", "/*/cohorts"),
    (
        "GET /api/pathways/facilitator/reports/weekly",
        "/inactiveLearners",
    ),
    ("GET /api/pathways/facilitator/tracks", "/*/cohorts"),
    ("GET /api/pathways/glossary/me/stats", "/viewedSlugs"),
    ("GET /api/pathways/student/home", "/enrollments"),
    ("GET /api/pathways/student/milestones", ""),
    ("GET /api/progress", ""),
    ("GET /api/teacher/courses/:courseId", "/students"),
    ("GET /api/teacher/courses/:courseId/login-cards", "/cards"),
    // By date, which two sessions of one day share.
    ("GET /api/teacher/pd-sessions", ""),
    ("GET /api/teacher/reports/impact", "/completionByModule"),
    (
        "POST /api/avatar/select-archetype",
        "/avatar/unlockedAbilities",
    ),
];

fn is_unsorted(route: &str, place: &str) -> bool {
    UNSORTED.iter().any(|(its, pattern)| {
        let steps = |of: &str| of.matches('/').count();
        let mut both = place.split('/').zip(pattern.split('/'));
        *its == route && steps(place) == steps(pattern) && both.all(|(n, p)| p == "*" || n == p)
    })
}

/// Whether two bodies are the same but for the order of lists that have none. The error names the
/// places where another order decides, or is empty when something else differs.
pub fn same_but_for_order(route: &str, left: &str, right: &str) -> Result<(), BTreeSet<String>> {
    let mut places = BTreeSet::new();
    let parsed = |text| serde_json::from_str::<Value>(text).ok();
    let same = match (parsed(left), parsed(right)) {
        (Some(left), Some(right)) => {
            if left == right {
                places.insert(KEYS.to_owned());
            }
            compare(&left, &right, "", &mut places)
        }
        _ => {
            places.insert(LINES.to_owned());
            sorted(left.lines()) == sorted(right.lines())
        }
    };
    // Another order has the same bytes; another spelling of the same value has not.
    if !same || sorted(left.bytes()) != sorted(right.bytes()) {
        return Err(BTreeSet::new());
    }
    places.retain(|place| !is_unsorted(route, place));
    if places.is_empty() {
        Ok(())
    } else {
        Err(places)
    }
}

/// Notes each list that is in another order. False when anything else differs.
fn compare(left: &Value, right: &Value, at: &str, places: &mut BTreeSet<String>) -> bool {
    match (left, right) {
        (Value::Object(l), Value::Object(r)) => {
            l.len() == r.len()
                && l.iter().all(|(key, value)| {
                    let there = r.get(key);
                    there.is_some_and(|other| compare(value, other, &format!("{at}/{key}"), places))
                })
        }
        (Value::Array(l), Value::Array(r)) => {
            let (l_keys, r_keys) = (l.iter().map(canonical), r.iter().map(canonical));
            let in_place = l.len() == r.len() && l_keys.clone().eq(r_keys.clone());
            let (mut l, mut r): (Vec<_>, Vec<_>) =
                (l_keys.zip(l).collect(), r_keys.zip(r).collect());
            if !in_place {
                places.insert(at.to_owned());
                l.sort_by(|a, b| a.0.cmp(&b.0));
                r.sort_by(|a, b| a.0.cmp(&b.0));
            }
            let at = format!("{at}/*");
            l.len() == r.len()
                && l.iter()
                    .zip(&r)
                    .all(|(l, r)| l.0 == r.0 && compare(l.1, r.1, &at, places))
        }
        _ => left == right,
    }
}

/// A value as text, with every list in it sorted.
fn canonical(value: &Value) -> String {
    match value {
        Value::Array(items) => format!("[{}]", sorted(items.iter().map(canonical)).join(",")),
        Value::Object(fields) => {
            let fields = fields
                .iter()
                .map(|(k, v)| format!("{k:?}:{}", canonical(v)));
            format!("{{{}}}", sorted(fields).join(","))
        }
        plain => plain.to_string(),
    }
}

fn sorted<T: Ord>(items: impl Iterator<Item = T>) -> Vec<T> {
    let mut items: Vec<T> = items.collect();
    items.sort();
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROUTE: &str = "GET /api/get-progress";

    fn places(route: &str, left: &str, right: &str) -> Vec<String> {
        let places = same_but_for_order(route, left, right).expect_err("a difference");
        places.into_iter().collect()
    }

    #[test]
    fn only_a_named_list_may_be_in_another_order() {
        let one = r#"{"user":[1,2],"progress":[{"id":1},{"id":2}]}"#;
        let two = r#"{"user":[1,2],"progress":[{"id":2},{"id":1}]}"#;
        assert_eq!(same_but_for_order(ROUTE, one, two), Ok(()));
        assert_eq!(places("GET /api/creations", one, two), ["/progress"]);
        let other_list = one.replace("[1,2]", "[2,1]");
        assert_eq!(places(ROUTE, one, &other_list), ["/user"]);
    }

    #[test]
    fn a_star_is_one_step_and_no_more() {
        let tracks = "GET /api/pathways/facilitator/tracks";
        assert!(is_unsorted(tracks, "/cyber-launch/cohorts"));
        for other in [
            "/cyber-launch",
            "/cohorts",
            "/cyber-launch/cohorts/*",
            "/a/b/cohorts",
            "",
        ] {
            assert!(!is_unsorted(tracks, other), "{other}");
        }
        assert!(!is_unsorted("GET /api/student/courses", ""));
    }

    #[test]
    fn another_row_is_a_difference_and_not_an_order() {
        let one = r#"{"progress":[{"id":1},{"id":2}]}"#;
        for other in [
            r#"{"progress":[{"id":3},{"id":1}]}"#,
            r#"{"progress":[{"id":2},{"id":1},{"id":1}]}"#,
            r#"{"progress":[{"id":2},{"id":1}],"more":1}"#,
            r#"{"progress":2}"#,
            "no JSON",
        ] {
            assert!(places(ROUTE, one, other).is_empty(), "{other}");
        }
    }

    #[test]
    fn a_list_in_a_list_and_the_keys_have_names_too() {
        let one = r#"[{"id":1,"of":[1,2]},{"id":2,"of":[3,4]}]"#;
        let two = r#"[{"id":2,"of":[3,4]},{"id":1,"of":[2,1]}]"#;
        assert_eq!(places("", one, two), ["", "/*/of"]);
        assert_eq!(places("", r#"{"a":1,"b":2}"#, r#"{"b":2,"a":1}"#), [KEYS]);
        assert_eq!(places("", "a\nb\n", "b\na\n"), [LINES]);
        assert!(places("", "a\nb\n", "b\nc\n").is_empty());
        let spelled_otherwise = places("", r#"{"a":"é"}"#, r#"{"a":"\u00e9"}"#);
        assert!(spelled_otherwise.is_empty());
    }
}
