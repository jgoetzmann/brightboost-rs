//! Tokens by name, and the refusals every route owes to a caller it should not serve.
use std::collections::BTreeMap;

use base64::{Engine as _, prelude::BASE64_URL_SAFE_NO_PAD};

use crate::{
    canon::hs256,
    corpus::{Action, GUEST, Scenario, Spec},
    ledger::Ledger,
};

const WEEK_S: i64 = 7 * 24 * 3600;
/// A student every seeded database has.
const VICTIM: &str = "student-123";

fn sign(secret: &str, header: &str, claims: &str) -> String {
    let body = format!(
        "{}.{}",
        BASE64_URL_SAFE_NO_PAD.encode(header),
        BASE64_URL_SAFE_NO_PAD.encode(claims)
    );
    let signature = hs256(secret, &body);
    format!("{body}.{signature}")
}

const HS256: &str = r#"{"alg":"HS256","typ":"JWT"}"#;

/// A token as the server signs it.
pub fn token(
    secret: &str,
    now_s: i64,
    id: &str,
    role: &str,
    auth: Option<&str>,
    sv: Option<i64>,
) -> String {
    let auth = auth.map_or(String::new(), |a| format!(r#","auth":"{a}""#));
    let sv = sv.map_or(String::new(), |v| format!(r#","sv":{v}"#));
    let claims = format!(
        r#"{{"id":"{id}","role":"{role}"{auth}{sv},"iat":{now_s},"exp":{}}}"#,
        now_s + WEEK_S
    );
    sign(secret, HS256, &claims)
}

/// `Authorization` values that must be refused with 403, by name.
pub fn bad_tokens(secret: &str, now_s: i64) -> BTreeMap<&'static str, String> {
    let exp = now_s + WEEK_S;
    let with = |rest: &str| format!(r#"{{"id":"{VICTIM}","role":"student"{rest}}}"#);
    let live = format!(r#","sv":0,"iat":{now_s},"exp":{exp}"#);
    let good = sign(secret, HS256, &with(&live));
    let mut parts = good.split('.');
    let (head, body, signature) = (
        parts.next().unwrap_or_default(),
        parts.next().unwrap_or_default(),
        parts.next().unwrap_or_default(),
    );
    let admin = BASE64_URL_SAFE_NO_PAD.encode(with(&live).replace("student\"", "admin\""));
    let none = BASE64_URL_SAFE_NO_PAD.encode(r#"{"alg":"none","typ":"JWT"}"#);
    let sv = |v: &str| {
        sign(
            secret,
            HS256,
            &with(&format!(r#","sv":{v},"iat":{now_s},"exp":{exp}"#)),
        )
    };
    [
        ("garbage", "garbage".to_owned()),
        ("two_parts", format!("{head}.{body}")),
        ("wrong_key", sign("not the secret", HS256, &with(&live))),
        ("tampered", format!("{head}.{admin}.{signature}")),
        ("alg_none", format!("{none}.{body}.")),
        (
            "alg_hs512_header",
            sign(secret, r#"{"alg":"HS512","typ":"JWT"}"#, &with(&live)),
        ),
        (
            "expired",
            sign(
                secret,
                HS256,
                &with(&format!(
                    r#","sv":0,"iat":{},"exp":{}"#,
                    now_s - WEEK_S,
                    now_s - 5
                )),
            ),
        ),
        (
            "not_yet_valid",
            sign(
                secret,
                HS256,
                &with(&format!(r#"{live},"nbf":{}"#, now_s + 3600)),
            ),
        ),
        (
            "exp_is_text",
            sign(secret, HS256, &with(r#","sv":0,"exp":"soon""#)),
        ),
        ("claims_are_text", sign(secret, HS256, r#""student-123""#)),
        ("stale_session", sv("9")),
        ("sv_negative", sv("-1")),
        ("sv_fraction", sv("0.5")),
        ("sv_too_big", sv("2147483648")),
        ("sv_text", sv("\"0\"")),
        ("sv_null", sv("null")),
        (
            "role_of_another",
            sign(
                secret,
                HS256,
                &format!(r#"{{"id":"{VICTIM}","role":"teacher"{live}}}"#),
            ),
        ),
        (
            "role_unknown",
            sign(
                secret,
                HS256,
                &format!(r#"{{"id":"{VICTIM}","role":"owner"{live}}}"#),
            ),
        ),
        (
            "id_is_a_number",
            sign(
                secret,
                HS256,
                &format!(r#"{{"id":123,"role":"student"{live}}}"#),
            ),
        ),
        (
            "user_unknown",
            sign(
                secret,
                HS256,
                &format!(r#"{{"id":"nobody","role":"student"{live}}}"#),
            ),
        ),
    ]
    .into_iter()
    .map(|(name, token)| (name, format!("Bearer {token}")))
    .collect()
}

/// For every endpoint: no token, every bad token, every wrong role. The request is refused before
/// a handler runs, so these are read-only for the write routes too, and the harness checks that.
pub fn refusals(ledger: &Ledger) -> Vec<Scenario> {
    let bad = bad_tokens("", 0);
    ledger
        .routes
        .iter()
        .filter(|r| r.auth != "none")
        .map(|route| {
            let path = route
                .path
                .split('/')
                .map(|s| if s.starts_with(':') { "x" } else { s })
                .collect::<Vec<_>>()
                .join("/");
            let mut callers: Vec<(String, u16)> = Vec::new();
            if route.auth != "optional" {
                callers.push((GUEST.into(), 401));
            }
            callers.extend(bad.keys().map(|k| (format!("bad:{k}"), 403)));
            let wrong: &[&str] = match route.auth.as_str() {
                "teacher" => &["student", "learner", "class_code", "class_pin", "home"],
                "student" => &["teacher", "facilitator"],
                "admin" | "staff" => &["teacher", "facilitator", "student", "class_pin"],
                _ => &[],
            };
            callers.extend(wrong.iter().map(|u| ((*u).to_owned(), 403)));
            let actions = callers
                .into_iter()
                .map(|(user, status)| {
                    Action::Request(Spec {
                        label: format!("{} {path} as {user}", route.method),
                        method: route.method.clone(),
                        path: path.clone(),
                        user,
                        expect: Some(status),
                        headers: Vec::new(),
                        without: Vec::new(),
                        body: None,
                        save: BTreeMap::new(),
                        save_mail: BTreeMap::new(),
                        save_header: BTreeMap::new(),
                        differs: None,
                    })
                })
                .collect();
            Scenario {
                name: format!("refusals/{}", route.key()),
                own: false,
                env: BTreeMap::new(),
                unset: Vec::new(),
                actions,
            }
        })
        .collect()
}

/// For every user the corpus reads as: one read of each endpoint, then the same reads once all
/// sessions have ended. Right path, right role, rows to find: only the session is wrong. This is what
/// catches a query that finds its rows without asking for the account.
pub fn ended(written: &[Scenario], ledger: &Ledger) -> Vec<Scenario> {
    let mut reads: BTreeMap<&str, BTreeMap<String, &Spec>> = BTreeMap::new();
    for spec in written.iter().flat_map(first_reads) {
        let guarded = ledger
            .find(&spec.method, &spec.path)
            .filter(|route| !matches!(route.auth.as_str(), "none" | "optional"));
        if let Some(route) = guarded {
            let of_user = reads.entry(&spec.user).or_default();
            of_user.entry(route.key()).or_insert(spec);
        }
    }
    let scenario = |(user, specs): (&str, BTreeMap<String, &Spec>)| {
        let all = |expect| {
            specs.values().map(move |&spec| {
                Action::Request(Spec {
                    label: format!("{} for {expect}", spec.label),
                    expect: Some(expect),
                    ..spec.clone()
                })
            })
        };
        Scenario {
            name: format!("ended sessions/{user}"),
            own: true,
            env: BTreeMap::new(),
            unset: Vec::new(),
            actions: all(200)
                .chain([Action::Sql(END_ALL_SESSIONS.to_owned())])
                .chain(all(403))
                .collect(),
        }
    };
    reads.into_iter().map(scenario).collect()
}

const END_ALL_SESSIONS: &str = r#"UPDATE "User" SET "sessionVersion" = "sessionVersion" + 1"#;

/// The reads that open a scenario, and so find the database as it was loaded, by a signed-in user who
/// gets an answer.
fn first_reads(scenario: &Scenario) -> impl Iterator<Item = &Spec> {
    let plain = scenario.env.is_empty() && scenario.unset.is_empty();
    let opening = scenario.actions.iter().map_while(|action| match action {
        Action::Request(spec) if spec.method == "GET" => Some(spec),
        _ => None,
    });
    opening.filter(move |spec| {
        plain
            && spec.expect == Some(200)
            && spec.differs.is_none()
            && spec.headers.is_empty()
            && spec.without.is_empty()
            && spec.user != GUEST
            && !spec.user.contains(':')
    })
}
