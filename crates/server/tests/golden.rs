//! `js` and `zod` against what Node 20 and Zod 3.25 answered (`golden/gen.mjs`).

use brightboost_server::db::Json;
use brightboost_server::js::{self, Js};
use brightboost_server::services::{creation_rules::check, games::report_schema};
use brightboost_server::zod::{
    Issue, Schema, any, array, boolean, enumeration, flatten, literal, number, object, record,
    string, tuple, union,
};

const JS: &str = include_str!("golden/js.json");
const JSONB: &str = include_str!("golden/jsonb.json");
const ZOD: &str = include_str!("golden/zod.json");
const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;

fn rows(text: &str) -> Vec<Vec<Js>> {
    let all = js::parse(text).expect("golden file is JSON");
    let rows = all.as_arr().expect("rows");
    rows.iter()
        .map(|r| r.as_arr().expect("row").to_vec())
        .collect()
}

fn report(kind: &str, failures: &[String], total: usize) {
    assert!(total > 500, "{kind}: only {total} cases");
    assert!(
        failures.is_empty(),
        "{kind}: {} of {total} differ\n{}",
        failures.len(),
        failures[..failures.len().min(12)].join("\n")
    );
}

/// The text as it is sent. Half a character in a golden file is read as NUL, and
/// Node sends one, in the message of an error, as U+FFFD.
fn sent(golden: &str) -> String {
    golden.replace('\0', "\u{fffd}")
}

#[test]
fn json_parse_and_stringify_match_node() {
    let rows = rows(JS);
    let mut failures = Vec::new();
    for row in &rows {
        let text = row[0].as_str().expect("text");
        let (ok, got) = match js::parse(text) {
            Ok(v) => (1.0, js::stringify_string(&v)),
            Err(e) => (0.0, sent(&e)),
        };
        let want = sent(row[2].as_str().expect("text"));
        if row[1].as_f64() != Some(ok) || want != got {
            failures.push(format!("{text:?}\n  node {want}\n  rust {got}"));
        }
    }
    report("JSON", &failures, rows.len());
}

#[test]
fn a_stored_jsonb_is_sent_as_node_sends_it() {
    let rows = rows(JSONB);
    let mut failures = Vec::new();
    let mut taken_apart = 0;
    for row in &rows {
        let [text, node] = [0, 1].map(|i| row[i].as_str().expect("text"));
        let sent = js::stringify_string(&Json(text.to_owned()));
        if sent != node {
            failures.push(format!("{text}\n  node {node}\n  rust {sent}"));
        }
        taken_apart += usize::from(js::respell_pg_json(text).is_none());
    }
    report("jsonb", &failures, rows.len());
    assert!(taken_apart > 0 && taken_apart < rows.len(), "one way only");
}

fn slug() -> Schema {
    string()
        .min_msg(1, "Slug is required")
        .max_msg(8, "Slug too long")
        .regex(
            |s| {
                !s.is_empty()
                    && s.bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            },
            Some("Invalid slug"),
        )
}

fn reading() -> Schema {
    number().int().min(0).max(6)
}

fn field(v: &Js, key: &str) -> f64 {
    v.get(key).and_then(Js::as_f64).expect("a number")
}

fn super_refined(v: &Js, issues: &mut Vec<Issue>) {
    if field(v, "a") > 3.0 {
        let text = format!("a is {}", js::number_to_string(field(v, "a")));
        issues.push(Issue::custom(vec!["a".into()], text));
    }
    if v.get("b").is_some() {
        issues.push(Issue::custom(vec!["b".into()], "no b"));
    }
}

fn schema(name: &str) -> Schema {
    match name {
        "string" => string(),
        "lengths" => string().min(2).max(4),
        "exact" => string().length(3, None),
        "exactMsg" => string().length(3, Some("three")),
        "trimmed" => string().trim().min_msg(1, "Required text").max(5),
        "lower" => string()
            .email(Some("Invalid email"))
            .max_msg(20, "Email too long")
            .lowercase(),
        "email" => string().email(None),
        "uuid" => string().uuid(None),
        "datetime" => string().datetime(None),
        "plainRegex" => string().regex(
            |s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase()),
            None,
        ),
        "slug" => slug(),
        "number" => number(),
        "count" => number().int().nonnegative().max_msg(100, "too many"),
        "positive" => number().int().positive().at_most(MAX_SAFE_INTEGER, None),
        "range" => reading(),
        "half" => number().at_least(0.5, None).at_most(1.5, None),
        "boolean" => boolean(),
        "unknown" => any(),
        "literal" => literal("yes"),
        "literalNumber" => literal(3),
        "literalTrue" => literal(true),
        "enum" => enumeration(&["AI", "QUANTUM", "BIOTECH"]),
        "one" => enumeration(&["only"]),
        "nullable" => enumeration(&["fixed", "module"]).nullable(),
        "nullish" => string().max(4).optional().nullable(),
        "defaulted" => number().int().optional().default(0),
        "caught" => string().max(3).catch("x"),
        "array" => array(string().max(3)).min(1).max(3),
        "arrayMsg" => array(number())
            .min_msg(2, "two please")
            .max_msg(3, "three at most"),
        "arrayLength" => array(boolean()).length(2, None),
        "tuple" => tuple([reading(), reading()]),
        "record" => record(number().max(5)),
        "union" => union([string().email(None).max(20).optional(), literal("")]),
        "unionTypes" => union([number().int(), string().max(3), object([("a", number())])]),
        "object" => object([
            ("slug", slug()),
            ("id", string().max(5).optional()),
            ("n", number().int().optional().default(0)),
            ("done", boolean().optional()),
        ]),
        "strict" => object([("a", number()), ("b", string().optional())]).strict(),
        "loose" => object([("a", number()), ("b", string().optional())]).passthrough(),
        "partial" => object([("a", number()), ("b", string())]).partial(),
        "nested" => object([
            (
                "list",
                array(
                    object([
                        ("a", tuple([reading(), reading()])),
                        ("kind", enumeration(&["p", "q"])),
                    ])
                    .strict(),
                )
                .max(2),
            ),
            ("extra", record(any()).optional()),
        ]),
        "refined" => object([("a", number()), ("b", number())])
            .refine(|v| field(v, "a") < field(v, "b"), Some("a before b")),
        "refinedPlain" => string().refine(|v| v.as_str() != Some("bad"), None),
        "refinedPath" => object([("a", number().max(5)), ("b", number())]).refine_at(
            |v| field(v, "a") < field(v, "b"),
            "a before b",
            &["b"],
        ),
        "superRefined" => object([(
            "inner",
            object([("a", number()), ("b", any().optional())]).super_refine(super_refined),
        )]),
        other => panic!("golden file names an unknown schema {other}"),
    }
}

#[test]
fn zod_issues_match_zod() {
    let rows = rows(ZOD);
    let mut failures = Vec::new();
    for row in &rows {
        let name = row[0].as_str().expect("text");
        let value = (row[1].as_f64() == Some(1.0)).then_some(&row[2]);
        let (ok, got) = match schema(name).parse_opt(value) {
            Ok(v) => (1.0, js::stringify_string(&v)),
            Err(issues) => (0.0, js::stringify_string(&(&issues, flatten(&issues)))),
        };
        let want = row[4].as_str().expect("text");
        if row[3].as_f64() != Some(ok) || want != got {
            failures.push(format!("{name} {value:?}\n  zod  {want}\n  rust {got}"));
        }
    }
    report("Zod", &failures, rows.len());
}

fn pairs(text: &str, run: fn(&str) -> Option<String>) {
    let all = js::parse(text).expect("golden file is JSON");
    let rows = all.as_arr().expect("rows");
    assert!(rows.len() > 10);
    let mut failures = Vec::new();
    for row in rows {
        let row = row.as_arr().expect("row");
        let input = row[0].as_str().expect("text");
        let got = run(input);
        if row[1].as_str().map(sent) != got {
            failures.push(format!("{input:?}\n  node {:?}\n  rust {got:?}", row[1]));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn query_strings_match_qs() {
    pairs(include_str!("golden/query.json"), |q| {
        Some(js::stringify_string(
            &brightboost_server::http::query::parse(q),
        ))
    });
}

#[test]
fn refused_bodies_match_body_parser() {
    pairs(include_str!("golden/strict.json"), js::strict_error);
}

/// What a child makes in the workshop is checked twice: by the client while they build it
/// (`src/components/games/__tests__/WorkshopModel.test.ts` reads this file too), and here.
#[test]
fn the_workshop_is_judged_as_the_client_judges_it() {
    let rows = rows(include_str!("golden/workshop.json"));
    for row in &rows {
        let [Js::Str(kind), content, Js::Bool(good)] = &row[..] else {
            panic!("a kind, its content and a verdict: {row:?}");
        };
        let accepted = report_schema(kind).map_or_else(
            || check(kind, Some(content)).is_ok(),
            |schema| schema.parse(content).is_ok(),
        );
        assert_eq!(accepted, *good, "{kind} {content:?}");
    }
    assert!(rows.len() > 15, "{} cases", rows.len());
}

/// Node answers deeper ones too, and Prisma stores 128 (`port/differences.md`).
#[test]
fn nesting_ends_before_the_stack_does() {
    let nested = |depth: usize| "[".repeat(depth) + &"]".repeat(depth);
    let test = move || {
        let deepest = js::parse(&nested(2_000)).expect("a value");
        let copy = brightboost_shared::js::Value::from(&deepest.clone());
        assert_eq!(js::stringify_string(&deepest), copy.stringify());
        assert!(js::parse(&nested(2_001)).is_err());
    };
    let thread = std::thread::Builder::new().stack_size(js::STACK / 2);
    thread
        .spawn(test)
        .expect("a thread")
        .join()
        .expect("no panic");
}
