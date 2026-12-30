//! Turns values that are random or clock-based into names, so that two correct servers produce the
//! same text and two servers that differ still do not.
//!
//! Nothing is blanked. A value is renamed only when it is new (absent from the template database
//! and from what the harness sent), well-formed, and explained: an id or time must carry a clock
//! value inside a request window of this scenario. Names count by first appearance, so swapping
//! two ids changes the text. Anything else stays as it is and is compared literally.
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::{Arc, LazyLock},
    time::Duration,
};

use base64::{Engine as _, prelude::BASE64_URL_SAFE_NO_PAD};
use regex::{Captures, Regex};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

/// Prisma, the server and Postgres each round to a millisecond on their own.
const SLACK_MS: i64 = 1;
/// Two requests are this far apart, so that a time is in the window of one of them only.
pub(crate) const APART: Duration = Duration::from_millis(3);
/// A time this close to a request, but outside, is reported with its distance. It is a difference all
/// the same, unless the other server is off by as much.
const NEAR_MS: i64 = 100;
const HOUR_MS: i64 = 3_600_000;
const DAY_MS: i64 = 24 * HOUR_MS;

static TOKENS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?x)
        (?P<jwt>eyJ[A-Za-z0-9_-]+\.eyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]{43}\b)
      | (?P<bcrypt>\$2[aby]\$\d\d\$[./A-Za-z0-9]{53})
      | (?P<time>\b\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{3}Z)
      | (?P<uuid>\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b)
      | (?P<hex>\b[0-9a-f]{64}\b)
      | (?P<cuid>\bc[a-z0-9]{24}\b)
      | (?P<mail>\bstudent_[0-9a-z]{1,6}@brightboost\.local\b)
      | "joinCode":"(?P<code>[^"]*)"
      | joinCode:\ "(?P<was>[^"]*)"\ =>\ "(?P<now>[^"]*)"
    "#,
    )
    .expect("a constant pattern")
});

/// Postgres prints a timestamp without a zone and without trailing zeros; the API prints three
/// decimals and `Z`. More than three decimals stays visible, because Prisma never writes them.
static PG_TIME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#""(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d)(?:\.(\d{1,3}))?(?:\+00:00)?""#)
        .expect("a constant pattern")
});

/// A time as a request may spell it: any zone or none, no seconds, or more decimals than a server keeps.
static ANY_TIME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(\d{4}-\d\d-\d\d)[Tt ](\d\d:\d\d)(:\d\d)?(?:(\.\d{1,3})\d*)?([+-]\d\d:\d\d)?")
        .expect("a constant pattern")
});

/// The times in `text`, as a server keeps them.
fn times_in(text: &str) -> impl Iterator<Item = i64> + '_ {
    ANY_TIME.captures_iter(text).filter_map(|c| {
        let part = |i, or| c.get(i).map_or(or, |m| m.as_str());
        let (seconds, decimals, zone) = (part(3, ":00"), part(4, ""), part(5, "Z"));
        parse_ms(&format!("{}T{}{seconds}{decimals}{zone}", &c[1], &c[2]))
    })
}

pub fn normalise_pg_times(text: &str) -> String {
    PG_TIME
        .replace_all(text, |c: &Captures| {
            format!("\"{}.{:0<3}Z\"", &c[1], c.get(2).map_or("", |m| m.as_str()))
        })
        .into_owned()
}

/// Every id, time, hash and code in `text`, for the set of values that are not new.
pub fn tokens_in(text: &str) -> impl Iterator<Item = String> + '_ {
    TOKENS.captures_iter(text).map(|c| {
        c.name("code")
            .unwrap_or_else(|| c.get(0).expect("group 0"))
            .as_str()
            .to_owned()
    })
}

pub fn parse_ms(text: &str) -> Option<i64> {
    let t = OffsetDateTime::parse(text, &Rfc3339).ok()?;
    i64::try_from(t.unix_timestamp_nanos() / 1_000_000).ok()
}

/// What the harness knows about one server while a scenario runs.
pub struct Canon {
    known: Arc<HashSet<String>>,
    /// Values the harness itself sent in this scenario.
    sent: HashSet<String>,
    /// The times among them. A server writes them its own way, so its text can be new.
    sent_times: HashSet<i64>,
    /// Read-only scenarios create nothing, so only clock values may be new there.
    clock_only: bool,
    secret: String,
    windows: Vec<(i64, i64)>,
    names: HashMap<String, String>,
    counts: BTreeMap<&'static str, usize>,
    unseen: Unseen,
}

/// Values that have a name, and how many of each kind.
pub type Names = (HashMap<String, String>, BTreeMap<&'static str, usize>);

/// Whether unseen values get a number or only a class name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unseen {
    Number,
    ClassOnly,
}

impl Canon {
    pub fn new(known: Arc<HashSet<String>>, secret: &str, clock_only: bool) -> Self {
        Self {
            known,
            sent: HashSet::new(),
            sent_times: HashSet::new(),
            clock_only,
            secret: secret.to_owned(),
            windows: Vec::new(),
            names: HashMap::new(),
            counts: BTreeMap::new(),
            unseen: Unseen::Number,
        }
    }

    /// A copy for sorting: it gives unseen values a class and no number, so the order of what
    /// it writes does not depend on them.
    pub fn unnumbered(&self) -> Self {
        Self {
            known: self.known.clone(),
            sent: self.sent.clone(),
            sent_times: self.sent_times.clone(),
            clock_only: self.clock_only,
            secret: self.secret.clone(),
            windows: self.windows.clone(),
            names: self.names.clone(),
            counts: BTreeMap::new(),
            unseen: Unseen::ClassOnly,
        }
    }

    /// The names given so far, to go [`back`](Self::back) to.
    pub fn mark(&self) -> Names {
        (self.names.clone(), self.counts.clone())
    }

    /// Forgets the names given since. The windows stay: what was made in them can still turn up in an
    /// event that is sent late.
    pub fn back(&mut self, (names, counts): &Names) {
        self.names.clone_from(names);
        self.counts.clone_from(counts);
    }

    pub fn sent(&mut self, text: &str) {
        for token in tokens_in(text) {
            if !self.names.contains_key(&token) {
                self.sent.insert(token);
            }
        }
        for at in times_in(text) {
            // One from an answer of this scenario is the server's own.
            if !self.in_a_window(at, SLACK_MS) {
                self.sent_times.insert(at);
            }
        }
    }

    /// Opens the window of the next request; times inside it are named after its number.
    pub fn window(&mut self, from_ms: i64, to_ms: i64) {
        self.windows.push((from_ms, to_ms));
    }

    pub fn text(&mut self, text: &str) -> String {
        self.replace(text, self.unseen, None)
    }

    /// The text of a database row; `table` decides which join-code alphabet is right.
    pub fn row(&mut self, text: &str, table: &str) -> String {
        self.replace(text, self.unseen, Some(table))
    }

    /// For sorting: unseen values are all alike, so the order does not depend on them.
    pub fn sort_key(&mut self, text: &str) -> String {
        self.replace(text, Unseen::ClassOnly, None)
    }

    fn replace(&mut self, text: &str, unseen: Unseen, table: Option<&str>) -> String {
        TOKENS
            .replace_all(text, |c: &Captures| {
                if let Some(code) = c.name("code") {
                    let shown = self.name(code.as_str(), "code", unseen, table);
                    return format!("\"joinCode\":\"{shown}\"");
                }
                // A row that got another code.
                if let (Some(was), Some(now)) = (c.name("was"), c.name("now")) {
                    let was = self.name(was.as_str(), "code", unseen, table);
                    let now = self.name(now.as_str(), "code", unseen, table);
                    return format!("joinCode: \"{was}\" => \"{now}\"");
                }
                let class = ["jwt", "bcrypt", "time", "uuid", "hex", "cuid", "mail"]
                    .into_iter()
                    .find(|k| c.name(k).is_some())
                    .unwrap_or("time");
                self.name(&c[0], class, unseen, table)
            })
            .into_owned()
    }

    fn name(
        &mut self,
        raw: &str,
        class: &'static str,
        unseen: Unseen,
        table: Option<&str>,
    ) -> String {
        if self.known.contains(raw) || self.sent.contains(raw) {
            return raw.to_owned();
        }
        if class == "time" {
            return self.time(raw).unwrap_or_else(|| raw.to_owned());
        }
        if self.clock_only {
            return raw.to_owned();
        }
        if let Some(name) = self.names.get(raw) {
            return name.clone();
        }
        let Some(kind) = self.explain(raw, class, table) else {
            return raw.to_owned();
        };
        if unseen == Unseen::ClassOnly {
            return format!("<{kind}>");
        }
        let name = if class == "jwt" {
            // Two sign-ins within one second give one text twice, two seconds two texts. The
            // name already says every claim and that the signature is right.
            format!("<{kind}>")
        } else {
            let count = self.counts.entry(class).or_default();
            *count += 1;
            format!("<{kind}#{count}>")
        };
        self.names.insert(raw.to_owned(), name.clone());
        name
    }

    fn time(&self, raw: &str) -> Option<String> {
        let at = parse_ms(raw)?;
        // Midnights are dates, computed and not read off a clock: both servers must agree. So must they
        // on a time that was sent, which on the full hour can look like one of a request.
        if at % DAY_MS == 0 || self.sent_times.contains(&at) {
            return None;
        }
        let last = self.windows.iter().enumerate().rev();
        let within =
            |(from, to): &(i64, i64), at: i64| at >= from - SLACK_MS && at <= to + SLACK_MS;
        // A time of a run that takes hours can be a whole number of hours from another request.
        if let Some((i, _)) = last.clone().find(|(_, w)| within(w, at)) {
            return Some(format!("<time in request {i}>"));
        }
        let hours_off = last.clone().find_map(|(i, w)| {
            let hours = (at - w.0 + SLACK_MS).div_euclid(HOUR_MS);
            within(w, at - hours * HOUR_MS).then(|| format!("<time in request {i} {hours:+}h>"))
        });
        hours_off.or_else(|| {
            let off = |(from, to): &(i64, i64)| (at - to).max(from - at);
            let (i, near) = last.min_by_key(|(_, w)| off(w))?;
            let side = if at > near.1 { "after" } else { "before" };
            (off(near) <= NEAR_MS).then(|| format!("<time {} ms {side} request {i}>", off(near)))
        })
    }

    fn in_a_window(&self, ms: i64, slack: i64) -> bool {
        self.windows
            .iter()
            .rev()
            .any(|(from, to)| ms >= from - slack && ms <= to + slack)
    }

    /// The class of a value that is new and well-formed, or `None` to leave it as it is.
    fn explain(&self, raw: &str, class: &str, table: Option<&str>) -> Option<String> {
        match class {
            "cuid" => {
                let ms = i64::from_str_radix(&raw[1..9], 36).ok()?;
                self.in_a_window(ms, SLACK_MS).then(|| "cuid".into())
            }
            "bcrypt" => Some(format!("bcrypt {}", &raw[..7])),
            "uuid" => Some(format!("uuid v{}", &raw[14..15])),
            "hex" => {
                let of = self
                    .names
                    .iter()
                    .find(|(k, _)| k.len() == 64 && sha256(k) == raw)
                    .map(|(_, name)| name);
                Some(of.map_or_else(|| "hex64".into(), |name| format!("sha256 of {name}")))
            }
            "mail" => Some("generated email".into()),
            "code" => join_code_ok(raw, table).then(|| "join code".into()),
            "jwt" => self.jwt(raw),
            _ => None,
        }
    }

    /// A token is described by its header, its claims and whether the signature is right.
    fn jwt(&self, raw: &str) -> Option<String> {
        let (signed, signature) = raw.rsplit_once('.')?;
        if hs256(&self.secret, signed) != signature {
            return None;
        }
        let part = |i: usize| {
            let bytes = BASE64_URL_SAFE_NO_PAD.decode(raw.split('.').nth(i)?).ok()?;
            String::from_utf8(bytes).ok()
        };
        let (header, mut claims) = (part(0)?, part(1)?);
        let value: serde_json::Value = serde_json::from_str(&claims).ok()?;
        let (iat, exp) = (value.get("iat")?.as_i64()?, value.get("exp")?.as_i64()?);
        if !self.in_a_window(iat * 1000, 1000) {
            return None;
        }
        claims = claims
            .replace(&exp.to_string(), &format!("<iat+{}s>", exp - iat))
            .replace(&iat.to_string(), "<iat>");
        for (id, name) in &self.names {
            claims = claims.replace(id, name);
        }
        Some(format!("jwt {header}.{claims}"))
    }
}

fn join_code_ok(code: &str, table: Option<&str>) -> bool {
    // courses.ts leaves out I, O, 0 and 1; pathways.ts takes six base-36 digits, fewer if the
    // random number ends in zeros.
    let course = code.len() == 6
        && code
            .bytes()
            .all(|b| b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789".contains(&b));
    let cohort = (1..=6).contains(&code.len())
        && code
            .bytes()
            .all(|b| b.is_ascii_digit() || b.is_ascii_uppercase());
    match table {
        Some("Course") => course,
        _ => cohort,
    }
}

pub fn sha256(text: &str) -> String {
    use aws_lc_rs::digest;
    crate::ledger::hex(digest::digest(&digest::SHA256, text.as_bytes()).as_ref())
}

/// The base64url HMAC-SHA256 of `text`.
pub fn hs256(secret: &str, text: &str) -> String {
    use aws_lc_rs::hmac;
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes());
    BASE64_URL_SAFE_NO_PAD.encode(hmac::sign(&key, text.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: i64 = 1_798_506_000_123;
    const AT: &str = "2026-12-29T01:00:00.123Z";

    fn canon(clock_only: bool) -> Canon {
        let known = Arc::new(HashSet::from(["2026-12-29T01:00:00.200Z".to_owned()]));
        let mut c = Canon::new(known, "s", clock_only);
        c.window(T, T + 40);
        c
    }

    #[test]
    fn a_time_belongs_to_its_own_request_and_not_to_one_an_hour_later() {
        let mut c = canon(true);
        c.window(T + HOUR_MS - 5, T + HOUR_MS + 5);
        assert_eq!(c.text(AT), "<time in request 0>");
    }

    fn cuid(ms: i64, tail: char) -> String {
        let mut n = ms;
        let mut s = String::new();
        while n > 0 {
            s.insert(
                0,
                char::from_digit(u32::try_from(n % 36).unwrap(), 36).unwrap(),
            );
            n /= 36;
        }
        format!("c{s}{}", tail.to_string().repeat(16))
    }

    #[test]
    fn times_are_named_only_inside_the_window_and_in_the_right_format() {
        assert_eq!(parse_ms(AT), Some(T));
        let mut c = canon(true);
        assert_eq!(c.text(AT), "<time in request 0>");
        assert_eq!(
            c.text("2026-12-29T04:00:00.130Z"),
            "<time in request 0 +3h>"
        );
        let near = c.text("2026-12-29T01:00:00.166Z");
        assert_eq!(near, "<time 3 ms after request 0>");
        let near = c.text("2026-12-29T01:00:00.121Z");
        assert_eq!(near, "<time 2 ms before request 0>");
        for literal in [
            "2026-12-29T01:00:00.200Z",    // in the template
            "2026-12-29T01:00:00.923Z",    // outside the window: one digit changed
            "2026-12-29T01:00:00.12Z",     // two decimals
            "2026-12-29T01:00:00.123456Z", // six
            "2026-12-29T01:00:00.123",     // no zone
            "2026-12-29T00:00:00.000Z",    // a date
        ] {
            assert_eq!(c.text(literal), literal);
        }
    }

    #[test]
    fn a_time_that_was_sent_is_not_taken_for_one_of_the_clock() {
        for sent in [
            "2026-12-28T22:00:00.1239999Z",
            "2026-12-29t00:00:00.123+02:00",
            "2026-12-28 22:00:00.123",
        ] {
            let mut c = canon(true);
            let kept = "2026-12-28T22:00:00.123Z";
            assert_eq!(c.text(kept), "<time in request 0 -3h>");
            c.sent(&format!(r#"{{"startDate":"{sent}"}}"#));
            assert_eq!(c.text(kept), kept, "{sent}");
        }
        assert_eq!(
            times_in("2026-12-29T01:00").next(),
            Some(T - T % 1000),
            "without seconds"
        );
        let mut c = canon(true);
        c.sent(r#"{"since":"2026-12-29 01:00:00.123"}"#);
        assert_eq!(c.text(AT), "<time in request 0>", "the server's own");
    }

    #[test]
    fn swapped_ids_differ() {
        let (a, b) = (cuid(T, 'a'), cuid(T + 3, 'b'));
        let mut left = canon(false);
        let mut right = canon(false);
        assert_eq!(
            left.text(&format!("{a} {b}")),
            right.text(&format!("{a} {b}"))
        );
        assert_ne!(
            left.text(&format!("{a} {b}")),
            right.text(&format!("{b} {a}"))
        );
    }

    #[test]
    fn unexplained_ids_stay() {
        let old = cuid(T - 60_000, 'a');
        assert_eq!(canon(false).text(&old), old);
        let fresh = cuid(T, 'a');
        assert_eq!(
            canon(true).text(&fresh),
            fresh,
            "nothing is new in a read-only scenario"
        );
        let mut c = canon(false);
        c.sent(&fresh);
        assert_eq!(c.text(&fresh), fresh, "the harness sent it");
    }

    #[test]
    fn hashes_keep_their_prefix_and_tokens_their_relation() {
        let mut c = canon(false);
        let hash = format!("$2b$10${}", "x".repeat(53));
        assert_eq!(c.text(&hash), "<bcrypt $2b$10$#1>");
        let token = "ab".repeat(32);
        assert_eq!(c.text(&token), "<hex64#1>");
        assert_eq!(c.text(&sha256(&token)), "<sha256 of <hex64#1>#2>");
    }

    #[test]
    fn a_forged_token_stays() {
        let body = format!(
            "{}.{}",
            BASE64_URL_SAFE_NO_PAD.encode(r#"{"alg":"HS256","typ":"JWT"}"#),
            BASE64_URL_SAFE_NO_PAD.encode(format!(
                r#"{{"id":"u","iat":{},"exp":{}}}"#,
                T / 1000,
                T / 1000 + 60
            ))
        );
        let good = format!("{body}.{}", hs256("s", &body));
        let bad = format!("{body}.{}", hs256("other", &body));
        let mut c = canon(false);
        assert_eq!(
            c.text(&good),
            r#"<jwt {"alg":"HS256","typ":"JWT"}.{"id":"u","iat":<iat>,"exp":<iat+60s>}>"#
        );
        assert_eq!(c.text(&bad), bad);
    }

    #[test]
    fn postgres_times_become_api_times() {
        assert_eq!(
            normalise_pg_times(
                r#""2026-12-29T01:02:03.4" "2026-12-29T01:02:03" "2026-12-29T01:02:03+00:00" "2026-12-29T01:02:03.4567""#
            ),
            r#""2026-12-29T01:02:03.400Z" "2026-12-29T01:02:03.000Z" "2026-12-29T01:02:03.000Z" "2026-12-29T01:02:03.4567""#
        );
    }

    #[test]
    fn join_codes_are_checked() {
        let mut c = canon(false);
        assert_eq!(
            c.row(r#""joinCode":"ABC234""#, "Course"),
            r#""joinCode":"<join code#1>""#
        );
        assert_eq!(
            c.row(r#""joinCode":"ABC230""#, "Course"),
            r#""joinCode":"ABC230""#
        );
        assert_eq!(
            c.row(r#""joinCode":"abc""#, "PathwayCohort"),
            r#""joinCode":"abc""#
        );
        let changed = r#"[joinCode: "ABC234" => "0O1"] {"joinCode":"0O1"}"#;
        assert_eq!(
            c.row(changed, "PathwayCohort"),
            r#"[joinCode: "<join code#1>" => "<join code#2>"] {"joinCode":"<join code#2>"}"#
        );
        assert_eq!(
            c.row(r#"[joinCode: "ABC234" => "bad"]"#, "PathwayCohort"),
            r#"[joinCode: "<join code#1>" => "bad"]"#
        );
    }
}
