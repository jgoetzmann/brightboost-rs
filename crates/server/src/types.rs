//! `src/types/api.ts`: what each endpoint answers, in TypeScript, for the client. `ts-rs` writes it from the
//! types that the handlers name, so it is only here for the tests: the server that runs knows nothing of it.
//!
//! After a change of an answer, `BB_WRITE_GOLDEN=1 cargo test -p brightboost-server --lib types` writes the file anew.

use std::any::{TypeId, type_name};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use brightboost_parity::ledger::Ledger;
use brightboost_parity::scratch::golden;
use brightboost_parity::snapshot::differences;
use ts_rs::{Config, TS, TypeVisitor};

use crate::db::{Date, Json};
use crate::http::reply::{Either, Typed};
use crate::http::route::Route;
use crate::js::{Js, Obj, Table};
use crate::routes;

const FILE: &str = "src/types/api.ts";
/// Every enum of the database, one on a line.
const SCHEMA: &str = include_str!("../../../migrations/schema.txt");

const PRETTIER_WIDTH: usize = 80;

const HEAD: &str = "\
// What the server answers, by endpoint: a 2xx, not a refusal. A test writes this file from the types of the server's
// handlers and fails when it is out of date (crates/server/src/types.rs): do not edit it here.
// Free JSON is `unknown`. `?` is a key that may be missing, `null` one that is there without a value.
";

/// Endpoints whose 2xx is no JSON, or that have none.
const WITHOUT: [(&str, &str); 10] = [
    ("OPTIONS *", "a preflight has no body"),
    ("POST /api/signup/student", REFUSES),
    ("POST /api/auth/home-access/enable", REFUSES),
    ("POST /api/pathways/teams", REFUSES),
    ("POST /api/pathways/teams/join", REFUSES),
    ("POST /api/donations/receipts", NO_BODY),
    (
        "DELETE /api/pathways/facilitator/cohorts/:id/invites/:inviteId",
        NO_BODY,
    ),
    (
        "DELETE /api/pathways/facilitator/cohorts/:id/learners/:userId",
        NO_BODY,
    ),
    (
        "GET /api/pathways/facilitator/cohorts/:id/export",
        "a CSV file",
    ),
    ("GET /api/teacher/resources/:id/print", "a page to print"),
];
const REFUSES: &str = "refuses everybody";
const NO_BODY: &str = "204";

/// The types of the answers so far, by their names in TypeScript.
#[derive(Default)]
pub struct Types {
    declared: BTreeMap<String, Declared>,
    seen: BTreeSet<TypeId>,
}

struct Declared {
    rust: &'static str,
    text: String,
}

/// A number is a number: none of ours gets near 2^53.
fn config() -> Config {
    Config::new().with_large_int("number")
}

impl Types {
    /// What `T` is called, once it and all it holds are declared. Nothing for `()`, which is no JSON.
    pub fn name<T: Typed + ?Sized + 'static>(&mut self) -> Option<String> {
        self.visit::<T>();
        (TypeId::of::<T>() != TypeId::of::<()>()).then(|| T::name(&config()))
    }
}

impl TypeVisitor for Types {
    /// Two Rust types may share a name while they say the same.
    fn visit<T: TS + ?Sized + 'static>(&mut self) {
        if !self.seen.insert(TypeId::of::<T>()) {
            return;
        }
        // Only a type that was derived has a file of its own, and so a name.
        if T::output_path().is_some() {
            let (name, text, rust) = (T::ident(&config()), T::decl(&config()), type_name::<T>());
            if let Some(known) = self.declared.get(&name) {
                assert_eq!(
                    known.text, text,
                    "{name} is {} and {rust}: give one another name with #[ts(rename = \"…\")]",
                    known.rust
                );
                return;
            }
            self.declared.insert(name, Declared { rust, text });
        }
        T::visit_dependencies(self);
        T::visit_generics(self);
    }
}

/// Types that `ts-rs` cannot know, by what they print.
macro_rules! prints {
    ($($type:ty => $text:literal),* $(,)?) => {$(
        impl TS for $type {
            type WithoutGenerics = Self;
            type OptionInnerType = Self;
            fn name(_: &Config) -> String {
                $text.to_owned()
            }
            fn inline(config: &Config) -> String {
                Self::name(config)
            }
        }
    )*};
}
prints! {
    Date => "string",
    Js => "unknown",
    Json => "unknown",
    Obj => "Record<string, unknown>",
}

/// Types made of others.
macro_rules! made_of {
    ($type:ty, $($part:ident)*, $config:ident => $text:expr) => {
        impl<$($part: TS),*> TS for $type {
            type WithoutGenerics = Self;
            type OptionInnerType = Self;
            fn name($config: &Config) -> String {
                $text
            }
            fn inline(config: &Config) -> String {
                Self::name(config)
            }
            fn visit_dependencies(visitor: &mut impl TypeVisitor)
            where
                Self: 'static,
            {
                $($part::visit_dependencies(visitor);)*
            }
            fn visit_generics(visitor: &mut impl TypeVisitor)
            where
                Self: 'static,
            {
                $(
                    visitor.visit::<$part>();
                    $part::visit_generics(visitor);
                )*
            }
        }
    };
}
made_of!(Table<V>, V, config => format!("Record<string, {}>", V::name(config)));
made_of!(Either<A, B>, A B, config => format!("{} | {}", A::name(config), B::name(config)));

/// `export type A = …;` or a field of an interface, as Prettier writes it: the members of a union each get a line
/// when one line is too short for them all.
fn declaration(indent: usize, name: &str, sign: &str, value: &str) -> Vec<String> {
    let margin = " ".repeat(indent);
    let members = members(value);
    let line = format!("{margin}{name}{sign} {value};");
    if members.len() == 1 || (!value.contains('{') && line.len() <= PRETTIER_WIDTH) {
        return laid_out(&line);
    }
    let mut lines = vec![format!("{margin}{name}{sign}")];
    for member in members {
        let inside = laid_out(member).into_iter().enumerate();
        lines.extend(inside.map(|(at, line)| {
            let start = if at == 0 { "  | " } else { "    " };
            format!("{margin}{start}{line}")
        }));
    }
    if let Some(last) = lines.last_mut() {
        last.push(';');
    }
    lines
}

/// The parts of a union.
fn members(union: &str) -> Vec<&str> {
    let (mut depth, mut start, mut found) = (0, 0, Vec::new());
    for (at, letter) in union.char_indices() {
        match letter {
            '{' | '[' | '<' | '(' => depth += 1,
            '}' | ']' | '>' | ')' => depth -= 1,
            '|' if depth == 0 => {
                found.push(union[start..at].trim());
                start = at + 1;
            }
            _ => {}
        }
    }
    found.push(union[start..].trim());
    found
}

/// Objects with a field on each line.
fn laid_out(text: &str) -> Vec<String> {
    let mut lines = vec![String::new()];
    let mut depth = 0;
    let mut rest = text.to_owned();
    let start = |lines: &mut Vec<String>, depth: usize| lines.push("  ".repeat(depth));
    while let Some(letter) = rest.chars().next() {
        if let Some(comment) = rest.strip_prefix("/**").and_then(|r| r.split_once("*/")) {
            let (inside, after) = (comment.0.to_owned(), comment.1.trim_start().to_owned());
            let words: Vec<&str> = inside
                .lines()
                .map(|l| l.trim().trim_start_matches("* "))
                .collect();
            if let Some(line) = lines.last_mut() {
                line.push_str(&format!("/** {} */", words.join(" ").trim()));
            }
            start(&mut lines, depth);
            rest = after;
            continue;
        }
        rest.remove(0);
        let line = lines.last_mut().expect("a line");
        match letter {
            '{' => {
                line.push('{');
                depth += 1;
                start(&mut lines, depth);
                rest = rest.trim_start().to_owned();
            }
            ',' if depth > 0 && !inside_brackets(line) => {
                line.push(';');
                start(&mut lines, depth);
                rest = rest.trim_start().to_owned();
            }
            '}' => {
                depth -= 1;
                *line = "  ".repeat(depth) + "}";
            }
            '\n' => {}
            letter => line.push(letter),
        }
    }
    lines
}

/// Whether a comma here parts what is in `[…]` or `<…>`.
fn inside_brackets(line: &str) -> bool {
    let count = |of: &[char]| line.matches(of).count();
    count(&['[', '<']) > count(&[']', '>'])
}

/// `enum BenchmarkKind: PRE, POST`: a column of that type holds nothing else.
fn enums() -> impl Iterator<Item = (&'static str, String)> {
    let lines = SCHEMA.lines().filter_map(|line| line.strip_prefix("enum "));
    lines.filter_map(|line| {
        let (name, values) = line.split_once(": ")?;
        let values: Vec<String> = values.split(", ").map(|v| format!("\"{v}\"")).collect();
        Some((name, values.join(" | ")))
    })
}

/// The file, and what is wrong with the lists.
fn file(ledger: &Ledger, table: &[Route], without: &[(&str, &str)]) -> (Vec<String>, Vec<String>) {
    let mut types = Types::default();
    let mut wrong = Vec::new();
    let mut answers = vec!["export interface Answers {".to_owned()];
    for key in ledger.routes.iter().map(|route| route.key()) {
        let route = table
            .iter()
            .find(|r| format!("{} {}", r.method, r.path) == key);
        let name = route.and_then(|route| (route.says)(&mut types));
        let excused = without.iter().any(|(route, _)| *route == key);
        match (name, excused) {
            (Some(name), false) => {
                answers.extend(declaration(2, &format!("\"{key}\""), ":", &name))
            }
            (None, true) => {}
            (None, false) => wrong.push(format!("{key} has no type and no reason in WITHOUT")),
            (Some(_), true) => wrong.push(format!("{key} has a type and needs no reason")),
        }
    }
    answers.push("}".into());
    for (route, _) in without {
        if !ledger.routes.iter().any(|r| r.key() == *route) {
            wrong.push(format!("{route} is not an endpoint"));
        }
    }
    let mut lines: Vec<String> = HEAD.lines().map(str::to_owned).collect();
    let mut add = |more: Vec<String>| {
        lines.push(String::new());
        lines.extend(more);
    };
    let mut all: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (name, values) in enums() {
        let used = types.declared.values().any(|t| {
            t.text
                .split(|c: char| !c.is_alphanumeric())
                .any(|word| word == name)
        });
        if used {
            assert!(
                !types.declared.contains_key(name),
                "{name} is an enum of the database"
            );
            all.insert(
                name.to_owned(),
                declaration(0, &format!("export type {name}"), " =", &values),
            );
        }
    }
    for (name, declared) in &types.declared {
        let (left, value) = declared.text.split_once(" = ").expect("type A = …;");
        let value = value.trim_end_matches(';');
        all.insert(
            name.clone(),
            declaration(0, &format!("export {left}"), " =", value),
        );
    }
    add(answers);
    all.into_values().for_each(add);
    (lines, wrong)
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn table() -> Vec<Route> {
    routes::public()
        .into_iter()
        .chain(routes::private())
        .collect()
}

#[test]
fn every_endpoint_says_what_it_answers() {
    let ledger = Ledger::load(&root()).expect("a ledger");
    let (lines, wrong) = file(&ledger, &table(), &WITHOUT);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    golden(&root().join(FILE), &lines);
}

/// An endpoint that nobody described, a reason that nobody needs, and one for an endpoint that is gone.
#[test]
fn planted_gaps_are_reported() {
    let ledger = Ledger::load(&root()).expect("a ledger");
    let mut without = WITHOUT.to_vec();
    without.retain(|(route, _)| *route != "POST /api/pathways/teams");
    without.extend([("GET /health", ""), ("GET /api/gone", "")]);
    let (_, wrong) = file(&ledger, &table(), &without);
    let want = [
        "GET /health has a type and needs no reason",
        "POST /api/pathways/teams has no type and no reason in WITHOUT",
        "GET /api/gone is not an endpoint",
    ];
    assert_eq!(wrong, want);
}

/// One field has another name: the file is out of date, at that line only.
#[test]
fn a_planted_change_of_an_answer_is_reported() {
    #[derive(TS)]
    #[ts(rename = "Health")]
    #[expect(dead_code, reason = "only its description counts")]
    struct Renamed {
        status: String,
        engine: String,
    }
    let ledger = Ledger::load(&root()).expect("a ledger");
    let mut table = table();
    let (before, _) = file(&ledger, &table, &WITHOUT);
    let health = table.iter_mut().find(|route| route.path == "/health");
    health.expect("a probe").says = Types::name::<Renamed>;
    let (after, _) = file(&ledger, &table, &WITHOUT);
    let found = differences(&before, &after);
    assert!(!found.is_empty());
    assert!(
        found
            .iter()
            .all(|l| l.to_lowercase().contains("engine: string;")),
        "{found:?}"
    );
}

#[test]
#[should_panic(expected = "give one another name")]
fn two_types_cannot_share_a_name() {
    mod other {
        #[derive(ts_rs::TS)]
        #[expect(dead_code, reason = "only its description counts")]
        pub struct Deleted {
            gone: bool,
        }
    }
    let mut types = Types::default();
    for route in table() {
        (route.says)(&mut types);
    }
    types.name::<other::Deleted>();
}

/// `ts-rs` does not say `?` for a key that `serde` leaves out, unless it is told.
#[test]
fn a_key_that_may_be_missing_says_so() {
    let mut fields = 0;
    let mut wrong = Vec::new();
    for file in rust_files(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src")) {
        let text = std::fs::read_to_string(&file).expect("read");
        fields += text.matches(LEFT_OUT).count();
        wrong.extend(silent(&text).map(|line| format!("{}:{line}", file.display())));
    }
    assert!(fields > 20, "{fields} of them");
    // The claims of a token are no answer.
    wrong.retain(|line| !line.contains("/src/auth.rs:"));
    assert!(wrong.is_empty(), "no ts(optional):\n{}", wrong.join("\n"));

    let planted = "#[serde(skip_serializing_if = \"Option::is_none\")]\n    a: Option<u8>,\n";
    assert_eq!(silent(planted).collect::<Vec<_>>(), [1]);
}

const LEFT_OUT: &str = "#[serde(skip_serializing_if";

/// The lines that leave a key out where the attributes of the field have no `optional`.
fn silent(text: &str) -> impl Iterator<Item = usize> {
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let mut found = Vec::new();
    for (at, _) in lines
        .iter()
        .enumerate()
        .filter(|(_, l)| l.starts_with(LEFT_OUT))
    {
        let mut more = lines[at + 1..].iter().take_while(|l| l.starts_with("#["));
        if !more.any(|l| l.contains("optional")) {
            found.push(at + 1);
        }
    }
    found.into_iter()
}

fn rust_files(folder: &std::path::Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(folder).expect("a folder") {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            found.extend(rust_files(&path));
        } else if path.extension().is_some_and(|e| e == "rs") {
            found.push(path);
        }
    }
    found.sort();
    found
}
