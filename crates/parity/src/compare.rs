//! What two answers must agree on.
use std::collections::BTreeMap;

use crate::{Result, canon::Canon, http::Request, server::Exchange};

/// Headers that are not compared, each with the reason. Everything else is, name by name and
/// value by value.
pub const EXCLUDED_HEADERS: [(&str, &str); 3] = [
    (
        "date",
        "the time of the answer; only its format and that it is inside the window are checked",
    ),
    (
        "connection",
        "hop by hop: the platform's proxy ends the connection, clients never see it",
    ),
    ("keep-alive", "hop by hop, as `connection`"),
];

/// Headers that say how many seconds are left, which depends on when the request ran. They must
/// be whole numbers between 0 and the limiter's window.
pub const COUNTDOWN_HEADERS: [&str; 2] = ["ratelimit-reset", "retry-after"];

/// Longer than any window a limiter uses (an hour), for answers without a `RateLimit-Policy`.
const LONGEST_COUNTDOWN_S: u64 = 3600;
const SHOWN_CHARS: usize = 160;

/// One answer as named facts. Two servers agree when all facts are equal.
pub type Facts = BTreeMap<String, String>;

/// How a declared difference says that an answer lacks a header.
const ABSENT: &str = "(absent)";

/// A deliberate difference: the entry that explains it, and what each server answers. A fact that
/// it does not name must be equal, as in any other answer.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Differs {
    pub entry: String,
    pub node: Facts,
    pub rust: Facts,
}

impl Differs {
    /// `entries` are the titles in `port/differences.md`.
    pub fn check(&self, entries: &[String]) -> Result<()> {
        if !entries.contains(&self.entry) {
            return Err(format!(
                "`differs` names \"{}\", which {DIFFERENCES_FILE} does not list as different",
                self.entry
            )
            .into());
        }
        if self.node.is_empty() || !self.node.keys().eq(self.rust.keys()) {
            return Err("`differs` names the same facts for `node` and `rust`".into());
        }
        Ok(())
    }

    /// Takes the declared facts out of both answers, and says which are not as declared.
    pub fn settle(&self, left: &mut Facts, right: &mut Facts) -> Vec<(String, String, String)> {
        let mut wrong = Vec::new();
        for ((name, node), rust) in self.node.iter().zip(self.rust.values()) {
            let take = |facts: &mut Facts| facts.remove(name).unwrap_or(ABSENT.to_owned());
            let (l, r) = (take(left), take(right));
            if l == r {
                let what = format!("no longer differs: {name}, so \"{}\" is stale", self.entry);
                wrong.push((what, cut(&l, 0), cut(&r, 0)));
                continue;
            }
            for (side, declared, answered) in [("left", node, l), ("right", rust, r)] {
                if *declared != answered {
                    let what = format!("not as declared on the {side}: {name}");
                    wrong.push((what, format!("declared {declared}"), answered));
                }
            }
        }
        wrong
    }

    /// Of answers that are counted by status, the one that differs has another.
    pub fn replace_status(&self, counts: &mut BTreeMap<u16, usize>) -> Result<()> {
        let of = |facts: &Facts| -> Result<u16> {
            let status = facts.get("status").ok_or("`differs` names no status")?;
            Ok(status.parse()?)
        };
        let had = counts.get_mut(&of(&self.node)?);
        *had.ok_or("`statuses` lacks the one that differs")? -= 1;
        *counts.entry(of(&self.rust)?).or_default() += 1;
        counts.retain(|_, n| *n > 0);
        Ok(())
    }
}

/// Whether an answer has all of the declared facts.
pub fn has(answer: &Facts, declared: &Facts) -> bool {
    let of = |name| answer.get(name).map_or(ABSENT, String::as_str);
    declared.iter().all(|(name, value)| of(name) == value)
}

pub const DIFFERENCES_FILE: &str = "port/differences.md";

/// What `port/differences.md` lists as different: the bold titles under "Changed" and the first
/// column under "Different on Rust". What is ported as it is does not count.
pub fn entries(page: &str) -> Vec<String> {
    let mut section = "";
    let mut out = Vec::new();
    for line in page.lines() {
        if let Some(title) = line.strip_prefix("## ") {
            section = title;
        }
        let title = match section {
            "Changed" => line
                .strip_prefix("- **")
                .and_then(|rest| rest.split_once(".**"))
                .map(|(title, _)| title),
            "Different on Rust" => line
                .strip_prefix("| ")
                .and_then(|rest| rest.split_once(" |"))
                .map(|(title, _)| title.trim_end())
                .filter(|title| *title != "What" && !title.starts_with("---")),
            _ => None,
        };
        out.extend(title.map(str::to_owned));
    }
    out
}

pub fn facts(request: &Request, exchange: &Exchange, canon: &mut Canon) -> Result<Facts> {
    let response = &exchange.response;
    let mut out = Facts::from([("status".to_owned(), response.status.to_string())]);
    let plain = response.decoded()?;
    let head = request.method == "HEAD";
    let mut names: Vec<String> = response
        .headers
        .iter()
        .map(|(n, _)| n.to_ascii_lowercase())
        .collect();
    names.sort();
    names.dedup();
    for name in names {
        let values: Vec<String> = response
            .headers
            .iter()
            .filter(|(n, _)| n.eq_ignore_ascii_case(&name))
            .map(|(_, v)| header_value(&name, v, request, exchange, &plain, head, canon))
            .collect();
        if values.iter().any(|v| v == EXCLUDED) {
            continue;
        }
        out.insert(format!("header {name}"), values.join(" | "));
    }
    let body = match String::from_utf8(plain) {
        Ok(text) => canon.text(&text),
        Err(e) => format!("not UTF-8: {}", crate::ledger::hex(e.as_bytes())),
    };
    out.insert("body".into(), body);
    Ok(out)
}

/// The length of the empty body of a 204. Node writes `Content-Length: 0`; HTTP forbids the header
/// there and the Rust server leaves it out (port/differences.md). Both say the same, so neither is
/// compared; any other length still is.
fn empty_204(response: &crate::http::Response, value: &str) -> bool {
    response.status == 204 && value == "0" && response.body.is_empty()
}

const EXCLUDED: &str = "\0excluded";

fn header_value(
    name: &str,
    value: &str,
    request: &Request,
    exchange: &Exchange,
    plain: &[u8],
    head: bool,
    canon: &mut Canon,
) -> String {
    let response = &exchange.response;
    match name {
        "date" if date_ok(value, exchange) => EXCLUDED.into(),
        "connection" | "keep-alive" => EXCLUDED.into(),
        "content-length" if empty_204(response, value) => EXCLUDED.into(),
        // A HEAD answer has the length of a body that is not there.
        "content-length" if !head && value == response.body.len().to_string() => {
            "<length of the body>".into()
        }
        "etag" if !head && response.status != 304 && value == etag(plain) => {
            "<etag of the body>".into()
        }
        "etag" if sent(request, "if-none-match") == Some(value) => "<etag sent>".into(),
        n if COUNTDOWN_HEADERS.contains(&n) => {
            let window = response
                .header("ratelimit-policy")
                .and_then(|p| p.split("w=").nth(1))
                .and_then(|w| w.split(';').next())
                .and_then(|w| w.parse().ok())
                .unwrap_or(LONGEST_COUNTDOWN_S);
            match value.parse::<u64>() {
                Ok(n) if n <= window && n.to_string() == value => {
                    format!("<seconds, at most {window}>")
                }
                _ => value.to_owned(),
            }
        }
        _ => canon.text(value),
    }
}

fn sent<'a>(request: &'a Request, name: &str) -> Option<&'a str> {
    crate::http::header(&request.headers, name)
}

/// An IMF-fixdate no further than a second from the request.
fn date_ok(value: &str, exchange: &Exchange) -> bool {
    let format = time::macros::format_description!(
        "[weekday repr:short], [day] [month repr:short] [year] [hour]:[minute]:[second] GMT"
    );
    time::PrimitiveDateTime::parse(value, format).is_ok_and(|t| {
        let ms = t.assume_utc().unix_timestamp() * 1000;
        ms > exchange.from_ms - 2000 && ms <= exchange.to_ms + 1000
    })
}

/// Express's weak tag: the length in hex and 27 characters of the base64 SHA-1.
pub fn etag(body: &[u8]) -> String {
    use aws_lc_rs::digest;
    use base64::{Engine as _, prelude::BASE64_STANDARD};
    const SHOWN: usize = 27;
    let hash = digest::digest(&digest::SHA1_FOR_LEGACY_USE_ONLY, body);
    let text = BASE64_STANDARD.encode(hash);
    format!("W/\"{:x}-{}\"", body.len(), &text[..SHOWN])
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Difference {
    pub scenario: String,
    /// The request, or the moment, where it showed.
    pub at: String,
    pub what: String,
    pub left: String,
    pub right: String,
}

impl std::fmt::Display for Difference {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}\n  {}\n  {}\n    left:  {}\n    right: {}",
            self.scenario, self.at, self.what, self.left, self.right
        )
    }
}

/// Names the facts that differ, showing both sides from just before they part.
pub fn differing(left: &Facts, right: &Facts) -> Vec<(String, String, String)> {
    let mut names: Vec<&String> = left.keys().chain(right.keys()).collect();
    names.sort();
    names.dedup();
    names
        .into_iter()
        .filter(|n| left.get(*n) != right.get(*n))
        .map(|n| {
            let (l, r) = (left.get(n), right.get(n));
            let (l, r) = match (l, r) {
                (Some(l), Some(r)) => around(l, r),
                (l, r) => {
                    let show =
                        |v: Option<&String>| v.map_or_else(|| ABSENT.to_owned(), |v| cut(v, 0));
                    (show(l), show(r))
                }
            };
            (n.clone(), l, r)
        })
        .collect()
}

fn cut(text: &str, from: usize) -> String {
    let shown: String = text.chars().skip(from).take(SHOWN_CHARS).collect();
    let more = text.chars().count() > from + SHOWN_CHARS;
    format!(
        "{}{shown}{}",
        if from > 0 { "…" } else { "" },
        if more { "…" } else { "" }
    )
}

fn around(left: &str, right: &str) -> (String, String) {
    const BEFORE: usize = 50;
    let same = left
        .chars()
        .zip(right.chars())
        .take_while(|(a, b)| a == b)
        .count();
    let from = same.saturating_sub(BEFORE);
    (cut(left, from), cut(right, from))
}

/// Compares two lists of lines and names the first line that differs and how many there are.
pub fn lines(what: &str, left: &[String], right: &[String]) -> Option<(String, String, String)> {
    if left == right {
        return None;
    }
    let at = left
        .iter()
        .zip(right)
        .position(|(a, b)| a != b)
        .unwrap_or(left.len().min(right.len()));
    let what = format!(
        "{what}, line {at} ({} left, {} right)",
        left.len(),
        right.len()
    );
    let show = |v: Option<&String>| v.map_or_else(|| "(absent)".to_owned(), |v| cut(v, 0));
    Some(match (left.get(at), right.get(at)) {
        (Some(l), Some(r)) => {
            let (l, r) = around(l, r);
            (what, l, r)
        }
        (l, r) => (what, show(l), show(r)),
    })
}

#[cfg(test)]
mod tests {
    use std::{collections::HashSet, sync::Arc};

    use super::*;
    use crate::http::Response;

    fn answer(headers: &[(&str, &str)], body: &str) -> Exchange {
        Exchange {
            response: Response {
                status: 200,
                headers: headers
                    .iter()
                    .map(|(n, v)| ((*n).to_owned(), (*v).to_owned()))
                    .collect(),
                body: body.into(),
            },
            from_ms: 0,
            to_ms: 1000,
        }
    }

    #[test]
    fn only_a_204_may_leave_out_its_length() {
        let length = |status, value, body: &str| {
            let mut exchange = answer(&[("Content-Length", value)], body);
            exchange.response.status = status;
            let mut canon = Canon::new(Arc::new(HashSet::new()), "s", true);
            facts(&Request::default(), &exchange, &mut canon)
                .unwrap()
                .contains_key("header content-length")
        };
        assert!(!length(204, "0", ""));
        assert!(length(204, "1", ""));
        assert!(length(204, "0", "x"));
        assert!(length(200, "0", ""));
        assert!(length(304, "0", ""));
    }

    fn check(headers: &[(&str, &str)], body: &str) -> Facts {
        let mut canon = Canon::new(Arc::new(HashSet::new()), "s", true);
        facts(&Request::default(), &answer(headers, body), &mut canon).unwrap()
    }

    #[test]
    fn computed_headers_are_named_only_when_right() {
        // `node -e "require('etag')"` gives this for "hello".
        let tag = "W/\"5-qvTGHdzF6KLavt4PO0gs2a6pQ00\"";
        let good = check(&[("ETag", tag), ("Content-Length", "5")], "hello");
        assert_eq!(good["header etag"], "<etag of the body>");
        assert_eq!(good["header content-length"], "<length of the body>");
        let bad = check(&[("ETag", tag), ("Content-Length", "6")], "hullo");
        assert_eq!(bad["header etag"], tag);
        assert_eq!(bad["header content-length"], "6");
    }

    #[test]
    fn a_declared_difference_is_exactly_what_it_says() {
        let of = |pairs: &[(&str, &str)]| -> Facts {
            let own = pairs.iter();
            own.map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect()
        };
        let differs = Differs {
            entry: "x".into(),
            node: of(&[("status", "500"), ("header etag", ABSENT)]),
            rust: of(&[("status", "200"), ("header etag", "e")]),
        };
        let node = of(&[("status", "500"), ("body", "b")]);
        let rust = of(&[("status", "200"), ("header etag", "e"), ("body", "b")]);
        let found = |left: &Facts, right: &Facts| {
            let (mut left, mut right) = (left.clone(), right.clone());
            let mut found = differs.settle(&mut left, &mut right);
            found.extend(differing(&left, &right));
            let what = found.into_iter().map(|(what, _, _)| what);
            what.collect::<Vec<_>>().join("; ")
        };
        let with = |facts: &Facts, name: &str, value: &str| {
            let mut facts = facts.clone();
            facts.insert(name.into(), value.into());
            facts
        };
        assert_eq!(found(&node, &rust), "");
        // Both sides alike, whichever of the two it is.
        for both in [&node, &rust] {
            assert_eq!(
                found(both, both),
                "no longer differs: header etag, so \"x\" is stale; \
                 no longer differs: status, so \"x\" is stale"
            );
        }
        assert_eq!(
            found(&with(&node, "status", "503"), &rust),
            "not as declared on the left: status"
        );
        assert_eq!(
            found(&node, &with(&rust, "status", "201")),
            "not as declared on the right: status"
        );
        // Swapped sides are not the declared difference.
        assert_eq!(found(&rust, &node).matches("not as declared").count(), 4);
        // What is not declared is compared as ever.
        assert_eq!(found(&node, &with(&rust, "body", "c")), "body");
        assert_eq!(found(&node, &with(&rust, "header x", "1")), "header x");
        assert!(has(&node, &differs.node) && has(&rust, &differs.rust));
        assert!(!has(&rust, &differs.node) && !has(&node, &differs.rust));
    }

    #[test]
    fn one_of_many_answers_may_have_another_status() {
        let of = |status: &str| Facts::from([("status".to_owned(), status.to_owned())]);
        let differs = |node: &str| Differs {
            entry: "x".into(),
            node: of(node),
            rust: of("200"),
        };
        let mut counts = BTreeMap::from([(200, 1), (500, 1)]);
        differs("500").replace_status(&mut counts).unwrap();
        assert_eq!(counts, BTreeMap::from([(200, 2)]));
        assert!(differs("404").replace_status(&mut counts).is_err());
    }

    #[test]
    fn a_declared_difference_needs_its_entry() {
        let page = "## Changed\n\n- **One.** Text **bold.**\n- **Two of them.**\n\n## Different on Rust\n\n\
                    | What  | Node |\n| ----- | ---- |\n| Three | x    |\n\n\
                    ## Ported as is\n\n- **Four.** Text\n";
        let known = entries(page);
        assert_eq!(known, ["One", "Two of them", "Three"]);
        let differs = |entry: &str, rust: &str| Differs {
            entry: entry.into(),
            node: Facts::from([("status".to_owned(), "500".to_owned())]),
            rust: Facts::from([(rust.to_owned(), "200".to_owned())]),
        };
        assert!(differs("Two of them", "status").check(&known).is_ok());
        assert!(
            differs("Four", "status").check(&known).is_err(),
            "Node's own behaviour"
        );
        assert!(differs("Five", "status").check(&known).is_err());
        assert!(
            differs("One", "body").check(&known).is_err(),
            "half a statement"
        );
    }

    #[test]
    fn a_date_is_left_out_only_when_it_is_one() {
        let at = |d| check(&[("Date", d)], "").contains_key("header date");
        assert!(!at("Thu, 01 Jan 1970 00:00:00 GMT"));
        assert!(at("Thu, 01 Jan 1970 00:01:00 GMT"), "a minute off");
        assert!(at("1970-01-01T00:00:00Z"));
    }

    #[test]
    fn countdowns_stay_inside_their_window() {
        let value = |v| {
            check(
                &[("RateLimit-Policy", "100;w=60"), ("RateLimit-Reset", v)],
                "",
            )["header ratelimit-reset"]
                .clone()
        };
        assert_eq!(value("60"), "<seconds, at most 60>");
        for literal in ["61", "-1", "1.5", "07"] {
            assert_eq!(value(literal), literal);
        }
    }

    #[test]
    fn repeated_headers_keep_their_order() {
        let f = check(&[("Vary", "Origin"), ("vary", "Accept-Encoding")], "");
        assert_eq!(f["header vary"], "Origin | Accept-Encoding");
    }
}
