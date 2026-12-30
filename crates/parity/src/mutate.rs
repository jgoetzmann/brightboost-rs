//! One request of the corpus with one or two things changed that nobody wrote down.
//!
//! A change is made to the text of the request before `{{name}}` is filled in, so it is the same for
//! both servers although their ids are not.
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

use serde::de::IgnoredAny;

use crate::{
    corpus::{GUEST, Names, Spec},
    dice::Dice,
    http::Request,
    ledger::Ledger,
};

/// Texts longer than this are taken over from no other request.
const LONGEST_DONOR: usize = 400;
/// How much of a text a note shows.
const SHOWN: usize = 70;
/// The largest body the servers read.
const BODY_LIMIT: usize = 50 * 1024;

/// Values for a JSON field, whatever it held before.
const VALUES: &[&str] = &[
    "null",
    "true",
    "false",
    "0",
    "-0",
    "1",
    "-1",
    "1.5",
    "0.1",
    "1e-7",
    "1e21",
    "1e400",
    "1E3",
    "100000",
    "2147483647",
    "2147483648",
    "-2147483649",
    "9007199254740993",
    "\"\"",
    "\" \"",
    "\"0\"",
    "\"5\"",
    "\" 5 \"",
    "\"-1\"",
    "\"1.5\"",
    "\"1e3\"",
    "\"0x10\"",
    "\"true\"",
    "\"null\"",
    "\"undefined\"",
    "\"NaN\"",
    "[]",
    "[null]",
    "[[]]",
    "[1,2]",
    "[\"a\",\"b\"]",
    "{}",
    "{\"a\":{\"b\":[1]}}",
    "{\"length\":3}",
    "{\"toString\":1}",
    "\"\\u0000\"",
    "\"a\\u0000b\"",
    "\"\\ud800\"",
    "\"a\\udc00b\"",
    "\"\\ud83d\\ude00\"",
    "\"😀😀\"",
    "\"İ\"",
    "\"ß\"",
    "\"e\\u0301\"",
    "\"\u{202e}שלום\"",
    "\"\\ufeff\"",
    "\"\\u00a0\"",
    "\"<b>x</b>\"",
    "\"'; --\"",
    "\"2026-01-01\"",
    "\"2026-02-30\"",
    "\"2026-01-01T00:00:00Z\"",
    "\"2026-01-01T00:00:00.123456+02:00\"",
    "\"99999-01-01\"",
    "\"en\"",
    "\"constructor\"",
];

/// Names no endpoint asks for.
const EXTRA_FIELDS: &[&str] = &[
    "extra",
    "id",
    "role",
    "userId",
    "xp",
    "",
    "0",
    "toString",
    "length",
    "createdAt",
];

/// Values for a query key or a part of a path, as they go over the wire.
const ENCODED: &[&str] = &[
    "",
    "0",
    "-1",
    "1.5",
    "1e3",
    "2",
    "101",
    "2147483648",
    "99999999999999999999",
    "%20",
    "+",
    "%2B",
    "abc",
    "true",
    "false",
    "null",
    "undefined",
    "en",
    "ES",
    "%00",
    "a%00b",
    "%F0%9F%98%80",
    "%C4%B0",
    "%C3%9F",
    "e%CC%81",
    "%ff",
    "%c3",
    "%",
    "%zz",
    "%u0041",
    "%22",
    "%27",
    "%25",
    "%252F",
    "%2F",
    "a%2Fb",
    "a,b",
    "a;b",
    "2026-01-01",
    "2026-02-30",
    "2026-01-01T00%3A00%3A00Z",
    "constructor",
    ".",
    "%2e",
    "*",
    ":id",
    "[object%20Object]",
];

const CONTENT_TYPES: &[&str] = &[
    "none",
    "",
    "text/plain",
    "application/x-www-form-urlencoded",
    "application/json; charset=utf-8",
    "application/json;charset=UTF-8",
    "application/json; charset=\"utf-8\"",
    "application/json; charset=latin1",
    "application/json; charset=iso-8859-1",
    "application/json; charset=us-ascii",
    "application/json; charset=nonsense",
    "application/json; charset=",
    "application/json; charset=utf-16",
    "application/json;",
    "application/json; x",
    "application/json, text/plain",
    "APPLICATION/JSON",
    " application/json ",
    "application/vnd.api+json",
    "application/*",
    "json",
    "text/json",
    "multipart/form-data",
    "multipart/form-data; boundary=x",
];

/// Only the development sign-in reads it, and it is told a role that there is. Twice it would be none.
const ROLE: &str = "X-Role";

const HEADERS: &[(&str, &[&str])] = &[
    (
        "Accept-Encoding",
        &[
            "",
            "identity",
            "gzip",
            "GZIP",
            "x-gzip",
            "br",
            "deflate",
            "zstd",
            "*",
            "*;q=0",
            "gzip;q=0",
            "gzip;q=0.001",
            "gzip;q=0, *",
            "br;q=0.1, gzip;q=1",
            "br;q=1, gzip;q=1",
            "deflate, gzip",
            "identity;q=1, gzip;q=0.5",
            "identity;q=0",
            "gzip,,br",
            "gzip;q=x",
            "gzip; q=0.5",
            "gzip;level=1",
            "nonsense",
        ],
    ),
    (
        "Origin",
        &[
            "",
            "null",
            "https://one.example",
            "https://www.brightboost.org",
            "https://BRIGHTBOOST.org",
            "https://brightboost.org/",
            "http://brightboost.org",
            "https://brightboost.org:443",
            "https://nobody.example",
            "http://localhost:5173",
            "https://two.example",
        ],
    ),
    ("If-None-Match", &["*", "", "W/\"1\"", "\"1\", \"2\"", "x"]),
    (
        "If-Modified-Since",
        &[
            "Tue, 29 Dec 2099 00:00:00 GMT",
            "Thu, 01 Jan 1970 00:00:00 GMT",
            "x",
        ],
    ),
    (
        "Range",
        &[
            "bytes=0-0",
            "bytes=5-",
            "bytes=-5",
            "bytes=999999-",
            "bytes=0-1,3-4",
            "items=0-1",
            "x",
        ],
    ),
    (
        "Accept",
        &[
            "",
            "text/html",
            "*/*",
            "text/csv",
            "application/xml",
            "nonsense",
        ],
    ),
    ("Accept-Language", &["es", "vi-VN,vi;q=0.9", "zh-CN", ""]),
    ("Cache-Control", &["no-cache", "max-age=0"]),
    ("Host", &["localhost:3000", "PARITY.test:80", "a.b"]),
    (
        "X-Forwarded-For",
        &[
            "203.0.113.9, 198.51.100.7",
            "2001:db8::1",
            "2001:db8:0:1::1",
            // Not `::1`: Node counts that with every IPv4 address written as IPv6.
            "100::1",
            "203.0.113.9:4711",
            "[2001:db8::1]:80",
            "203.0.113.9,",
            ", ,",
        ],
    ),
    ("X-Forwarded-Proto", &["https", "http, https"]),
    ("X-Requested-With", &["XMLHttpRequest"]),
    ("X-HTTP-Method-Override", &["DELETE", "GET"]),
    (ROLE, &["admin"]),
    ("X-User-Id", &["px-admin"]),
    ("Cookie", &["token=x; a=b"]),
    (
        "Content-Encoding",
        &["identity", "gzip", "br", "deflate", "GZIP", "nonsense", ""],
    ),
    ("Access-Control-Request-Method", &["PUT", "TRACE", ""]),
    ("Access-Control-Request-Headers", &["x-a, X-B", ""]),
    ("User-Agent", &["", "curl/8"]),
    ("Referer", &["https://brightboost.org/x"]),
];

const METHODS: &[&str] = &[
    "GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS", "TRACE", "PROPFIND", "LINK",
];

/// What to send, and what is new about it.
pub(crate) struct Mutant {
    pub spec: Spec,
    /// Runs on both databases first.
    pub before: Option<String>,
    /// The last change, to the bytes that leave.
    pub after: Option<fn(&mut Request)>,
    pub changes: Vec<Change>,
}

pub(crate) struct Change {
    pub kind: &'static str,
    pub note: String,
}

/// Names and values the corpus uses, for requests they were not written for.
#[derive(Default)]
pub(crate) struct Donors {
    /// Raw JSON by field.
    values: BTreeMap<String, BTreeSet<String>>,
    fields: BTreeMap<String, BTreeSet<String>>,
    queries: BTreeMap<String, BTreeSet<String>>,
    query_values: BTreeMap<String, BTreeSet<String>>,
    params: BTreeMap<String, BTreeSet<String>>,
    users: Vec<String>,
    vars: BTreeSet<String>,
}

fn choose<'a, T>(dice: &mut Dice, all: impl IntoIterator<Item = &'a T>) -> Option<&'a T> {
    let all: Vec<&T> = all.into_iter().collect();
    dice.one(&all).copied()
}

fn short(text: &str) -> String {
    let shown: String = text.chars().take(SHOWN).collect();
    let more = text.chars().count().saturating_sub(SHOWN);
    let shown = shown.replace(char::is_control, "\u{fffd}");
    if more == 0 {
        shown
    } else {
        format!("{shown}… and {more} more")
    }
}

/// The parts of a target: the path, and the query if there is one.
fn split(target: &str) -> (&str, Option<&str>) {
    target
        .split_once('?')
        .map_or((target, None), |(path, query)| (path, Some(query)))
}

/// The first name in braces that a scenario saved, which no other scenario knows and which is not
/// the same on both servers.
fn saved<'a>(text: &'a str, vars: &BTreeSet<String>) -> Option<&'a str> {
    text.split("{{").skip(1).find_map(|rest| {
        let name = rest.split("}}").next().unwrap_or_default();
        (!name.contains(':') && !vars.contains(name)).then_some(name)
    })
}

impl Donors {
    pub fn new<'a>(
        specs: impl IntoIterator<Item = &'a Spec>,
        names: &Names,
        ledger: &Ledger,
    ) -> Self {
        let vars: BTreeSet<String> = names.vars.keys().cloned().collect();
        let mut out = Self {
            users: names.users.keys().cloned().collect(),
            vars: vars.clone(),
            ..Self::default()
        };
        let known = |text: &str| text.len() <= LONGEST_DONOR && saved(text, &vars).is_none();
        for spec in specs {
            let route = ledger.find(&spec.method, &spec.path);
            let key = route.map(crate::ledger::Route::key).unwrap_or_default();
            let (path, query) = split(&spec.path);
            if let Some(route) = route {
                for (name, value) in route.path.split('/').zip(path.split('/')) {
                    if let Some(name) = name.strip_prefix(':')
                        && known(value)
                    {
                        out.params
                            .entry(name.into())
                            .or_default()
                            .insert(value.into());
                    }
                }
            }
            for pair in query.into_iter().flat_map(|q| q.split('&')) {
                let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
                out.queries
                    .entry(key.clone())
                    .or_default()
                    .insert(name.into());
                if known(value) {
                    out.query_values
                        .entry(name.into())
                        .or_default()
                        .insert(value.into());
                }
            }
            let text = spec.body.as_ref().and_then(|b| std::str::from_utf8(b).ok());
            let Some(text) = text else { continue };
            for part in parts(text).into_iter().flatten() {
                let (Some(name), value) = (part.name(text), &text[part.value.clone()]) else {
                    continue;
                };
                if part.depth == 1 {
                    out.fields
                        .entry(key.clone())
                        .or_default()
                        .insert(name.into());
                }
                if known(value) {
                    out.values
                        .entry(name.into())
                        .or_default()
                        .insert(value.into());
                }
            }
        }
        out
    }

    /// A value for a field: of the same field elsewhere, or any.
    fn value(&self, dice: &mut Dice, name: Option<&str>) -> String {
        const ELSEWHERE: u64 = 25;
        const LONG: u64 = 6;
        let known = name.and_then(|name| self.values.get(name));
        if let Some(known) = known
            && dice.percent(Some(ELSEWHERE), false)
        {
            return choose(dice, known).cloned().unwrap_or_default();
        }
        if dice.percent(Some(LONG), false) {
            let units: [(&str, &[usize]); 4] = [
                ("x", &[41, 101, 201, 256, 501, 1001, 2001, 5001, 20_000]),
                ("é", &[51, 101, 201, 1001]),
                ("😀", &[26, 51, 101, 1001]),
                (" ", &[300]),
            ];
            let (unit, times) = units[dice.below(units.len())];
            return format!("\"{}\"", unit.repeat(times[dice.below(times.len())]));
        }
        VALUES[dice.below(VALUES.len())].to_owned()
    }
}

/// A value inside a JSON text.
#[derive(Debug, Clone)]
struct Part {
    /// With its quotes.
    key: Option<Range<usize>>,
    value: Range<usize>,
    depth: usize,
}

impl Part {
    fn name<'a>(&self, text: &'a str) -> Option<&'a str> {
        let key = self.key.clone()?;
        Some(&text[key.start + 1..key.end - 1])
    }

    fn start(&self) -> usize {
        self.key.as_ref().map_or(self.value.start, |key| key.start)
    }
}

/// Every value of a JSON text, the whole first. `None` when it is not one.
fn parts(text: &str) -> Option<Vec<Part>> {
    serde_json::from_str::<IgnoredAny>(text).ok()?;
    let mut scan = Scan {
        text: text.as_bytes(),
        at: 0,
        found: Vec::new(),
    };
    scan.value(None, 0);
    Some(scan.found)
}

/// Finds where values begin and end in a text that is known to be JSON.
struct Scan<'a> {
    text: &'a [u8],
    at: usize,
    found: Vec<Part>,
}

impl Scan<'_> {
    fn peek(&self) -> u8 {
        self.text.get(self.at).copied().unwrap_or_default()
    }

    fn skip(&mut self, what: impl Fn(u8) -> bool) {
        while self.at < self.text.len() && what(self.peek()) {
            self.at += 1;
        }
    }

    fn between(&mut self) {
        self.skip(|b| b.is_ascii_whitespace() || b == b',' || b == b':');
    }

    fn string(&mut self) -> Range<usize> {
        let start = self.at;
        self.at += 1;
        while self.peek() != b'"' {
            self.at += if self.peek() == b'\\' { 2 } else { 1 };
        }
        self.at += 1;
        start..self.at
    }

    fn value(&mut self, key: Option<Range<usize>>, depth: usize) {
        self.between();
        let (place, start) = (self.found.len(), self.at);
        self.found.push(Part {
            key,
            value: start..start,
            depth,
        });
        match self.peek() {
            b'"' => {
                self.string();
            }
            open @ (b'{' | b'[') => {
                self.at += 1;
                self.between();
                while !matches!(self.peek(), b'}' | b']') {
                    let key = (open == b'{').then(|| self.string());
                    self.value(key, depth + 1);
                    self.between();
                }
                self.at += 1;
            }
            _ => self.skip(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b)),
        }
        self.found[place].value.end = self.at;
    }
}

fn splice(text: &str, range: Range<usize>, with: &str) -> String {
    format!("{}{with}{}", &text[..range.start], &text[range.end..])
}

/// Takes a member or an item out, with one comma beside it.
fn without(text: &str, part: &Part) -> String {
    let (before, after) = (&text[..part.start()], &text[part.value.end..]);
    let rest = after.trim_start();
    if let Some(rest) = rest.strip_prefix(',') {
        return format!("{before}{rest}");
    }
    let before = before.trim_end();
    format!("{}{after}", before.strip_suffix(',').unwrap_or(before))
}

/// The text with only the first of the body's fields that have one name; JavaScript keeps the last.
/// `None` when no name comes twice.
pub(crate) fn first_of_equals(text: &str) -> Option<String> {
    let mut out = text.to_owned();
    loop {
        let mut fields: Vec<Part> = parts(&out)?.into_iter().filter(|p| p.depth == 1).collect();
        fields.sort_by_key(|part| part.value.start);
        let again = fields.iter().enumerate().find(|(i, part)| {
            let name = part.name(&out);
            name.is_some() && fields[..*i].iter().any(|p| p.name(&out) == name)
        });
        match again {
            Some((_, part)) => out = without(&out, part),
            None => return (out != text).then_some(out),
        }
    }
}

/// A string, or a number, that is nearly the one that was there.
fn nearly(dice: &mut Dice, raw: &str) -> String {
    if matches!(raw, "true" | "false" | "null") {
        return ["\"true\"", "\"\"", "0", "1", "null", "[true]"][dice.below(6)].to_owned();
    }
    let Some(text) = raw.strip_prefix('"').and_then(|r| r.strip_suffix('"')) else {
        return match dice.below(7) {
            0 => format!("-{raw}"),
            1 => format!("\"{raw}\""),
            2 => format!("[{raw}]"),
            3 => format!("{raw}.0"),
            4 => format!("{raw}.5"),
            5 => format!("{raw}e2"),
            _ => format!("{raw}0"),
        };
    };
    // A name in braces must stay one, and half of an escape is no JSON.
    let plain = !text.contains("{{") && !text.contains('\\');
    let new = match dice.below(if plain { 16 } else { 9 }) {
        0 => format!(" {text}"),
        1 => format!("{text} "),
        2 => format!("\\n{text}\\t"),
        3 => format!("\u{a0}{text}\u{feff}"),
        4 => format!("{text}\\u0000"),
        5 => format!("{text}\\ud83d"),
        6 => format!("{text}😀"),
        7 => format!("\u{202b}{text}"),
        8 => return format!("[{raw}]"),
        9 => format!("{text}\u{301}"),
        10 => text.to_uppercase(),
        11 => text.to_lowercase(),
        12 => text.chars().skip(1).collect(),
        13 => text.repeat(40),
        14 => text.replace(' ', "  "),
        _ => text.replace(['i', 'I'], "İ").replace('s', "ß"),
    };
    format!("\"{new}\"")
}

fn change_json(
    dice: &mut Dice,
    donors: &Donors,
    route: &str,
    text: &str,
) -> Option<(Change, String)> {
    let all = parts(text)?;
    let change = |kind, note| Change { kind, note };
    let inner: Vec<&Part> = all.iter().filter(|p| p.depth > 0).collect();
    // Fields of the body itself are read most, so half of the changes are there.
    let top: Vec<&Part> = inner.iter().copied().filter(|p| p.depth == 1).collect();
    let part = if dice.percent(Some(50), false) {
        dice.one(&top)
    } else {
        dice.one(&inner)
    };
    let named = |part: &Part| {
        part.name(text)
            .map_or("an item".to_owned(), |n| format!("{n:?}"))
    };
    let roll = dice.below(100);
    let (Some(part), false) = (part.copied(), roll >= 88) else {
        // A field that was not there.
        let object = all
            .iter()
            .find(|p| text[p.value.clone()].starts_with('{'))?;
        let known = donors.fields.get(route);
        let name = match known {
            Some(known) if dice.percent(Some(60), false) => choose(dice, known)?.clone(),
            _ => EXTRA_FIELDS[dice.below(EXTRA_FIELDS.len())].to_owned(),
        };
        let value = donors.value(dice, Some(&name));
        let empty = text[object.value.start + 1..].trim_start().starts_with('}');
        let comma = if empty { "" } else { "," };
        let at = object.value.start + 1;
        let new = splice(text, at..at, &format!("\"{name}\":{value}{comma}"));
        return Some((
            change("a field more", format!("{name:?}: {}", short(&value))),
            new,
        ));
    };
    let old = &text[part.value.clone()];
    Some(match roll {
        0..=13 => (change("a field left out", named(part)), without(text, part)),
        14..=50 => {
            let value = donors.value(dice, part.name(text));
            let note = format!("{} is {}", named(part), short(&value));
            (
                change("another value", note),
                splice(text, part.value.clone(), &value),
            )
        }
        51..=76 if !old.starts_with(['{', '[']) => {
            let value = nearly(dice, old);
            let note = format!("{} is {}", named(part), short(&value));
            (
                change("nearly the value", note),
                splice(text, part.value.clone(), &value),
            )
        }
        51..=76 => {
            let (note, value) = match dice.below(4) {
                0 => ("wrapped in an array", format!("[{old}]")),
                1 => ("as a text", serde_json::to_string(old).ok()?),
                2 => (
                    "empty",
                    if old.starts_with('{') {
                        "{}".into()
                    } else {
                        "[]".into()
                    },
                ),
                _ => ("wrapped in an object", format!("{{\"0\":{old}}}")),
            };
            let note = format!("{} {note}", named(part));
            (
                change("nearly the value", note),
                splice(text, part.value.clone(), &value),
            )
        }
        77..=83 => {
            let whole = &text[part.start()..part.value.end];
            let twin = match part.name(text) {
                Some(name) if dice.percent(Some(70), false) => {
                    format!("\"{name}\":{}", donors.value(dice, Some(name)))
                }
                _ => whole.to_owned(),
            };
            let at = if dice.percent(Some(50), false) {
                part.start()
            } else {
                part.value.end
            };
            let twin = if at == part.start() {
                format!("{twin},")
            } else {
                format!(",{twin}")
            };
            let note = format!("{} also as {}", named(part), short(&twin));
            (change("the same twice", note), splice(text, at..at, &twin))
        }
        _ => {
            let Some(name) = part.name(text) else {
                // An item many times over.
                let times = [2, 21, 51, 201][dice.below(4)];
                let more = format!(",{old}").repeat(times);
                let at = part.value.end;
                let note = format!("an item {times} times more");
                return Some((change("the same twice", note), splice(text, at..at, &more)));
            };
            let new = match dice.below(4) {
                0 => name.to_uppercase(),
                1 => format!("{name} "),
                2 => name.to_lowercase(),
                // The same name, written in another way.
                _ => name
                    .chars()
                    .map(|c| format!("\\u{:04x}", u32::from(c)))
                    .collect(),
            };
            let note = format!("{name:?} is called {new:?}");
            let key = part.key.clone()?;
            (
                change("another name", note),
                splice(text, key, &format!("\"{new}\"")),
            )
        }
    })
}

/// Changes to a body that do not care what is in it.
fn change_text(dice: &mut Dice, body: &[u8]) -> (Change, Vec<u8>) {
    let text = String::from_utf8_lossy(body).into_owned();
    let cut = |at: usize| {
        let at = (0..=at)
            .rev()
            .find(|at| text.is_char_boundary(*at))
            .unwrap_or(0);
        // Half of a name in braces could not be filled in.
        let whole = text[..at].matches("{{").count() == text[..at].matches("}}").count();
        if whole {
            text[..at].to_owned()
        } else {
            String::new()
        }
    };
    let nested = |deep: usize| format!("{{\"a\":{}1{}}}", "[".repeat(deep), "]".repeat(deep));
    // White space around JSON is free, so this tells where the limit is.
    let padded = |to: usize| format!("{text}{}", " ".repeat(to.saturating_sub(text.len())));
    let (note, new) = match dice.below(24) {
        0 => ("empty", String::new()),
        1 => ("null", "null".into()),
        2 => ("an array", "[]".into()),
        3 => ("an object", "{}".into()),
        4 => ("a number", "1".into()),
        5 => ("a text", "\"x\"".into()),
        6 | 7 => ("cut", cut(dice.below(text.len().max(1)))),
        8 => ("cut at the end", cut(text.len().saturating_sub(1))),
        9 => ("more after it", format!("{text}x")),
        10 => ("twice", format!("{text}{text}")),
        11 => ("in an array", format!("[{text}]")),
        12 => ("after a byte order mark", format!("\u{feff}{text}")),
        13 => ("after white space", format!(" \r\n\t{text}\n")),
        14 => ("after a space of no JSON", format!("\u{a0}{text}")),
        15 => ("in single quotes", text.replace('"', "'")),
        16 => (
            "with a comma at the end",
            text.trim_end_matches('}').to_owned() + ",}",
        ),
        17 => ("with a comment", format!("/**/{text}")),
        18 => ("NaN", text.replacen(':', ":NaN,\"b\":", 1)),
        19 => ("nested 100 deep", nested(100)),
        20 => ("as large as it may be", padded(BODY_LIMIT)),
        21 => ("one byte too large", padded(BODY_LIMIT + 1)),
        22 => (
            "a control character in it",
            text.replacen('"', "\"\u{1}", 1),
        ),
        _ => {
            let mut bytes = body.to_vec();
            if !text.contains("{{") {
                let at = bytes
                    .iter()
                    .rposition(|b| *b == b'"')
                    .unwrap_or(bytes.len());
                bytes.insert(at, 0xff);
            }
            let note = "a byte that is not UTF-8".into();
            return (
                Change {
                    kind: "another body",
                    note,
                },
                bytes,
            );
        }
    };
    (
        Change {
            kind: "another body",
            note: note.into(),
        },
        new.into_bytes(),
    )
}

fn change_query(
    dice: &mut Dice,
    donors: &Donors,
    route: &str,
    target: &str,
) -> Option<(Change, String)> {
    let (path, query) = split(target);
    let mut pairs: Vec<String> = query
        .into_iter()
        .flat_map(|q| q.split('&'))
        .map(str::to_owned)
        .collect();
    let value = |dice: &mut Dice, name: &str| {
        let known = donors.query_values.get(name);
        match known {
            Some(known) if dice.percent(Some(35), false) => choose(dice, known).cloned(),
            _ if dice.percent(Some(5), false) => Some("x".repeat(3000)),
            _ => Some(ENCODED[dice.below(ENCODED.len())].to_owned()),
        }
    };
    let there = pairs.len();
    let new_key = there == 0 || dice.percent(Some(20), false);
    let (at, name, old) = if new_key {
        let known = donors.queries.get(route);
        let name = match known {
            Some(known) if dice.percent(Some(70), false) => choose(dice, known)?.clone(),
            _ => choose(dice, donors.query_values.keys())?.clone(),
        };
        let old = value(dice, &name)?;
        pairs.push(format!("{name}={old}"));
        (there, name, old)
    } else {
        let at = dice.below(there);
        let (name, old) = pairs[at].split_once('=').unwrap_or((&pairs[at], ""));
        (at, name.to_owned(), old.to_owned())
    };
    let other = value(dice, &name)?;
    let (kind, new) = match dice.below(28) {
        0 | 1 if !new_key => ("a query key left out", String::new()),
        0..=9 => ("another query value", format!("{name}={other}")),
        10..=12 => ("a query key twice", format!("{name}={old}&{name}={other}")),
        13 => ("a query key twice", format!("{name}={other}&{name}={old}")),
        14 => ("a query array", format!("{name}[]={old}")),
        15 => ("a query array", format!("{name}[]={old}&{name}[]={other}")),
        16 => ("a query array", format!("{name}[0]={old}&{name}={other}")),
        17 => (
            "a query array",
            format!("{name}[21]={old}&{name}[3]={other}"),
        ),
        18 => ("a query object", format!("{name}[a]={old}")),
        19 => ("a query object", format!("{name}={other}&{name}[a]={old}")),
        20 => (
            "a query object",
            format!("{name}[a][b][c][d][e][f][g]={old}"),
        ),
        21 => ("a query object", format!("{name}[toString]={old}")),
        22 => ("a query key alone", name.clone()),
        23 => ("a query key nearly", format!("{name}[={old}")),
        24 => (
            "a query key nearly",
            format!("%{:02x}{}={old}", name.as_bytes().first()?, name.get(1..)?),
        ),
        25 => (
            "a query key nearly",
            format!("{}={old}", name.to_uppercase()),
        ),
        26 => ("a query key nearly", format!("&&{name}={old}={other}&=&")),
        _ => ("a query key nearly", format!("{name}={old};b=1")),
    };
    let note = if new.is_empty() { name } else { short(&new) };
    if new.is_empty() {
        pairs.remove(at);
    } else {
        pairs[at] = new;
    }
    let mark = if pairs.is_empty() { "" } else { "?" };
    Some((
        Change { kind, note },
        format!("{path}{mark}{}", pairs.join("&")),
    ))
}

fn change_path(
    dice: &mut Dice,
    donors: &Donors,
    ledger: &Ledger,
    method: &str,
    target: &str,
) -> Option<(Change, String)> {
    let (path, query) = split(target);
    let route = ledger.find(method, target)?;
    let segments: Vec<&str> = path.split('/').collect();
    let names: Vec<&str> = route.path.split('/').collect();
    let params: Vec<usize> = (1..names.len())
        .filter(|i| names[*i].starts_with(':'))
        .collect();
    let fixed: Vec<usize> = (1..names.len())
        .filter(|i| !names[*i].starts_with(':'))
        .collect();
    let put = |at: usize, with: &str| {
        let mut all: Vec<&str> = segments.clone();
        all[at] = with;
        all.join("/")
    };
    let roll = dice.below(if params.is_empty() { 40 } else { 100 });
    let (kind, new) = if roll >= 40 {
        let at = *dice.one(&params)?;
        let old = *segments.get(at)?;
        let known = donors.params.get(&names[at][1..]);
        match dice.below(12) {
            0..=3 => ("another id", put(at, choose(dice, known?)?)),
            // Anything that is an id somewhere.
            4 | 5 => {
                let all = choose(dice, donors.params.values())?;
                ("another id", put(at, choose(dice, all)?))
            }
            6 => ("nearly the id", put(at, &format!("{old}%20"))),
            7 => ("nearly the id", put(at, &format!("{old}%2F"))),
            8 => ("nearly the id", put(at, &format!("{old}%00"))),
            9 if !old.contains("{{") => ("nearly the id", put(at, &format!("{old}{old}"))),
            _ => ("another id", put(at, ENCODED[dice.below(ENCODED.len())])),
        }
    } else {
        let at = *dice.one(&fixed)?;
        let old = segments[at];
        let kind = "nearly the path";
        match dice.below(12) {
            0 | 1 => (kind, put(at, &old.to_uppercase())),
            2 | 3 => (kind, format!("{path}/")),
            4 => (kind, format!("{path}//")),
            5 => (kind, put(at, &format!("/{old}"))),
            6 => (kind, put(at, &format!("{old}%2F"))),
            7 => (
                kind,
                put(
                    at,
                    &format!("%{:02x}{}", old.as_bytes().first()?, old.get(1..)?),
                ),
            ),
            8 => (kind, format!("{path}/x")),
            9 => (kind, put(at, &format!("./{old}"))),
            10 => (kind, format!("{path}%")),
            _ => (kind, segments[..segments.len() - 1].join("/")),
        }
    };
    let new = if new.is_empty() { "/".to_owned() } else { new };
    let query = query.map(|q| format!("?{q}")).unwrap_or_default();
    Some((
        Change {
            kind,
            note: short(&new),
        },
        format!("{new}{query}"),
    ))
}

fn set(spec: &mut Spec, name: &str, value: &str) {
    spec.headers.retain(|(n, _)| !n.eq_ignore_ascii_case(name));
    spec.headers.push((name.to_owned(), value.to_owned()));
}

fn change_header(dice: &mut Dice, spec: &mut Spec) -> Change {
    let (name, values) = HEADERS[dice.below(HEADERS.len())];
    if dice.percent(Some(8), false) {
        spec.headers.retain(|(n, _)| !n.eq_ignore_ascii_case(name));
        spec.without.push(name.to_owned());
        return Change {
            kind: "another header",
            note: format!("no {name}"),
        };
    }
    let value = values[dice.below(values.len())];
    if name != ROLE && dice.percent(Some(12), false) {
        let other = values[dice.below(values.len())];
        spec.headers.push((name.to_owned(), value.to_owned()));
        spec.headers.push((name.to_owned(), other.to_owned()));
        return Change {
            kind: "a header twice",
            note: format!("{name}: {value} and {other}"),
        };
    }
    set(spec, name, value);
    Change {
        kind: "another header",
        note: format!("{name}: {value}"),
    }
}

/// Another caller, or the same one with a token that is nearly right.
fn change_user(dice: &mut Dice, donors: &Donors, spec: &mut Spec) -> Option<Change> {
    let kind = "another caller";
    if spec.user != GUEST && !spec.user.contains(':') && dice.percent(Some(30), false) {
        let token = format!("{{{{token:{}}}}}", spec.user);
        let value = match dice.below(9) {
            0 => format!("bearer {token}"),
            1 => format!("Bearer  {token}"),
            2 => format!("Bearer {token} x"),
            3 => format!("Bearer\t{token}"),
            4 => format!("Token {token}"),
            5 => token,
            6 => format!("Bearer {token}x"),
            7 => "Bearer".to_owned(),
            _ => format!("Bearer {token}, Bearer {token}"),
        };
        let note = format!("Authorization: {}", short(&value));
        spec.user = format!("raw:{value}");
        return Some(Change {
            kind: "nearly the token",
            note,
        });
    }
    let guest = dice.percent(Some(10), false);
    spec.user = if guest {
        GUEST.to_owned()
    } else {
        dice.one(&donors.users)?.clone()
    };
    Some(Change {
        kind,
        note: format!("as {}", spec.user),
    })
}

/// Deletes whatever the request names in its path, or the caller.
fn gone(dice: &mut Dice, ledger: &Ledger, spec: &Spec) -> Option<(Change, String)> {
    let route = ledger.find(&spec.method, &spec.path)?;
    let (path, _) = split(&spec.path);
    let named: Vec<&str> = route
        .path
        .split('/')
        .zip(path.split('/'))
        .filter(|(name, _)| name.starts_with(':'))
        .map(|(_, value)| value)
        .collect();
    let id = match dice.one(&named) {
        Some(id) => (*id).to_owned(),
        None if spec.user != GUEST && !spec.user.contains([':', '{']) => {
            format!("{{{{id:{}}}}}", spec.user)
        }
        None => return None,
    };
    if id.contains(['\'', '%', '$']) {
        return None;
    }
    // Where a row is still named by others, it stays.
    let sql = format!(
        r"DO $$ DECLARE t text; BEGIN
            FOR t IN SELECT table_name FROM information_schema.columns
                     WHERE table_schema = 'public' AND column_name = 'id' AND data_type = 'text' ORDER BY 1
            LOOP BEGIN EXECUTE format('DELETE FROM %I WHERE id = %L', t, '{id}');
                 EXCEPTION WHEN foreign_key_violation THEN NULL; END; END LOOP; END $$"
    );
    Some((
        Change {
            kind: "a deleted row",
            note: id,
        },
        sql,
    ))
}

fn chunked(request: &mut Request) {
    if let Some(body) = &mut request.body {
        let mut framed = Vec::new();
        for part in body.chunks(1000) {
            framed.extend(format!("{:x}\r\n", part.len()).into_bytes());
            framed.extend_from_slice(part);
            framed.extend_from_slice(b"\r\n");
        }
        framed.extend_from_slice(b"0\r\n\r\n");
        *body = framed;
        request
            .headers
            .push(("Transfer-Encoding".into(), "chunked".into()));
    }
}

fn gzipped(request: &mut Request) {
    use std::io::Write as _;
    if let Some(body) = &mut request.body {
        let mut out = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        if out.write_all(body).is_ok()
            && let Ok(packed) = out.finish()
        {
            *body = packed;
            request
                .headers
                .push(("Content-Encoding".into(), "gzip".into()));
        }
    }
}

const ONE_CHANGE: u64 = 80;
/// Some changes find nothing to change in a request.
const TRIES: usize = 20;

/// Changes one or two things of a request.
pub(crate) fn mutate(dice: &mut Dice, donors: &Donors, ledger: &Ledger, spec: &Spec) -> Mutant {
    let mut out = Mutant {
        spec: Spec {
            expect: None,
            save: BTreeMap::new(),
            save_mail: BTreeMap::new(),
            save_header: BTreeMap::new(),
            ..spec.clone()
        },
        before: None,
        after: None,
        changes: Vec::new(),
    };
    let wanted = if dice.percent(Some(ONE_CHANGE), true) {
        1
    } else {
        2
    };
    for _ in 0..TRIES {
        if out.changes.len() == wanted {
            break;
        }
        let made = one_change(dice, donors, ledger, &mut out);
        out.changes.extend(made);
    }
    out
}

fn one_change(
    dice: &mut Dice,
    donors: &Donors,
    ledger: &Ledger,
    out: &mut Mutant,
) -> Option<Change> {
    let spec = &mut out.spec;
    let route = ledger.find(&spec.method, &spec.path);
    let key = route.map(crate::ledger::Route::key).unwrap_or_default();
    let writes = !matches!(spec.method.as_str(), "GET" | "HEAD" | "OPTIONS");
    // For a request with a body, most of what a handler reads is there.
    let roll = if spec.body.is_some() {
        dice.below(100)
    } else {
        58 + dice.below(42)
    };
    match roll {
        0..=57 => {
            let text = String::from_utf8(spec.body.clone()?).ok()?;
            let (change, new) = change_json(dice, donors, &key, &text)?;
            spec.body = Some(new.into_bytes());
            Some(change)
        }
        58..=67 if spec.body.is_some() => {
            let mut body = spec.body.clone()?;
            match dice.below(10) {
                0 => {
                    out.after = Some(chunked);
                    Some(Change {
                        kind: "another framing",
                        note: "in chunks".into(),
                    })
                }
                1 => {
                    out.after = Some(gzipped);
                    Some(Change {
                        kind: "another framing",
                        note: "compressed".into(),
                    })
                }
                2 | 3 => {
                    let kind = CONTENT_TYPES[dice.below(CONTENT_TYPES.len())];
                    if kind == "none" {
                        spec.headers
                            .retain(|(n, _)| !n.eq_ignore_ascii_case("content-type"));
                    } else {
                        set(spec, "Content-Type", kind);
                    }
                    Some(Change {
                        kind: "another content type",
                        note: kind.into(),
                    })
                }
                _ => {
                    // The servers quote what they cannot read, and that must be the same.
                    while let Some(text) = std::str::from_utf8(&body).ok()
                        && let Some(name) = saved(text, &donors.vars)
                    {
                        body = text
                            .replace(&format!("{{{{{name}}}}}"), "saved")
                            .into_bytes();
                    }
                    let (change, new) = change_text(dice, &body);
                    spec.body = Some(new);
                    Some(change)
                }
            }
        }
        58..=74 if !writes || dice.percent(Some(25), false) => {
            let (change, new) = change_query(dice, donors, &key, &spec.path)?;
            spec.path = new;
            Some(change)
        }
        58..=84 => {
            let (change, new) = change_path(dice, donors, ledger, &spec.method, &spec.path)?;
            spec.path = new;
            Some(change)
        }
        85..=89 => change_user(dice, donors, spec),
        90..=95 => Some(change_header(dice, spec)),
        96 | 97 => {
            spec.method = METHODS[dice.below(METHODS.len())].to_owned();
            Some(Change {
                kind: "another method",
                note: spec.method.clone(),
            })
        }
        98 if spec.body.is_none() => {
            spec.body = Some(b"{\"a\":1}".to_vec());
            set(spec, "Content-Type", "application/json");
            Some(Change {
                kind: "a body where none belongs",
                note: String::new(),
            })
        }
        _ => {
            let (change, sql) = gone(dice, ledger, spec)?;
            out.before = Some(sql);
            Some(change)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_parts_of_a_json_text_are_found() {
        let text = r#"{ "a" : [1, {"b\"":"x,}"}], "c":-1.5e3 , "d":{} }"#;
        let found = parts(text).unwrap();
        let shown: Vec<_> = found
            .iter()
            .map(|p| (p.depth, p.name(text).unwrap_or("-"), &text[p.value.clone()]))
            .collect();
        assert_eq!(
            shown,
            [
                (0, "-", text),
                (1, "a", r#"[1, {"b\"":"x,}"}]"#),
                (2, "-", "1"),
                (2, "-", r#"{"b\"":"x,}"}"#),
                (3, "b\\\"", r#""x,}""#),
                (1, "c", "-1.5e3"),
                (1, "d", "{}"),
            ]
        );
        for part in &found[1..] {
            let rest = without(text, part);
            assert!(parts(&rest).is_some(), "{rest}");
        }
        assert!(parts("{").is_none());
    }
}
