//! Who is asking: the signed session token and the grants built on it.
//!
//! Identity comes from the verified token and the `User` row it names, never
//! from a body, path or header.

use aws_lc_rs::{constant_time, hmac};
use axum::http::HeaderMap;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::Serialize;

use crate::config::Config;
use crate::db::Db;
use crate::http::reply::{Reply, Stop};
use crate::js::{self, Js};

/// `sessionVersion` is a Postgres integer.
const MAX_VERSION: f64 = 2_147_483_647.0;
const WEEK_SECONDS: i64 = 7 * 24 * 60 * 60;
/// The only token header this app ever writes: `{"alg":"HS256","typ":"JWT"}` in base64.
const HEADER: &str = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Student,
    Teacher,
    Admin,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Student => "student",
            Self::Teacher => "teacher",
            Self::Admin => "admin",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "student" => Some(Self::Student),
            "teacher" => Some(Self::Teacher),
            "admin" => Some(Self::Admin),
            _ => None,
        }
    }
}

/// How the session proved who it is (#872). A token without it predates the
/// field and may not change credentials.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionAuth {
    Password,
    ClassCode,
    ClassCodePin,
}

impl SessionAuth {
    fn as_str(self) -> &'static str {
        match self {
            Self::Password => "password",
            Self::ClassCode => "class_code",
            Self::ClassCodePin => "class_code_pin",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text {
            "password" => Some(Self::Password),
            "class_code" => Some(Self::ClassCode),
            "class_code_pin" => Some(Self::ClassCodePin),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct User {
    pub id: String,
    pub role: Role,
    pub auth: Option<SessionAuth>,
    /// The `sessionVersion` the token was issued for.
    pub version: i32,
}

impl User {
    /// #872: icon login, open to anyone who holds the class code.
    pub fn is_classroom_session(&self) -> bool {
        matches!(
            self.auth,
            Some(SessionAuth::ClassCode | SessionAuth::ClassCodePin)
        )
    }

    pub fn is_staff(&self) -> bool {
        self.role == Role::Admin
    }
}

/// The word after the first space, whatever the scheme says. `None` is a guest.
pub fn bearer(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(axum::http::header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .split(' ')
        .nth(1)
        .filter(|t| !t.is_empty())
}

/// The development user of `NODE_ENV=development` and `test`. A release build has none,
/// whatever `NODE_ENV` says.
pub fn dev_user(config: &Config, headers: &HeaderMap) -> Option<User> {
    if !cfg!(debug_assertions) || !config.dev_or_test() {
        return None;
    }
    let get = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    if get("authorization") == Some("Bearer mock-token-for-mvp") {
        return Some(dev("student-123", Role::Student));
    }
    if !config.dev_role_header {
        return None;
    }
    let id = get("x-user-id").filter(|id| !id.is_empty())?;
    Some(dev(id, Role::parse(get("x-role")?)?))
}

fn dev(id: &str, role: Role) -> User {
    User {
        id: id.to_owned(),
        role,
        auth: None,
        version: 0,
    }
}

/// `SESSION_SECRET`, ready to sign with.
pub type SessionKey = hmac::Key;

pub fn session_key(secret: &str) -> SessionKey {
    hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes())
}

fn sign(key: &SessionKey, text: &str) -> String {
    URL_SAFE_NO_PAD.encode(hmac::sign(key, text.as_bytes()))
}

/// `jwt.verify` with HS256 only, then the claims this app insists on.
pub fn verify(token: &str, key: &SessionKey, now_s: i64) -> Option<User> {
    let (signed, signature) = token.rsplit_once('.')?;
    let (header, payload) = signed.split_once('.')?;
    let expected = sign(key, signed);
    constant_time::verify_slices_are_equal(expected.as_bytes(), signature.as_bytes()).ok()?;
    let decode = |part: &str| {
        let bytes = URL_SAFE_NO_PAD.decode(part).ok()?;
        js::parse(std::str::from_utf8(&bytes).ok()?).ok()
    };
    if header != HEADER && decode(header)?.get("alg")?.as_str()? != "HS256" {
        return None;
    }
    let claims = decode(payload)?;
    #[expect(
        clippy::cast_precision_loss,
        reason = "seconds since 1970 are exact in f64"
    )]
    let now = now_s as f64;
    match claims.get("nbf") {
        None => {}
        Some(Js::Num(from)) if *from <= now => {}
        Some(_) => return None,
    }
    match claims.get("exp") {
        None => {}
        Some(Js::Num(until)) if now < *until => {}
        Some(_) => return None,
    }
    let version = match claims.get("sv") {
        None => 0,
        Some(Js::Num(v)) if v.fract() == 0.0 && (0.0..=MAX_VERSION).contains(v) => {
            #[expect(clippy::cast_possible_truncation, reason = "whole and in range")]
            let version = *v as i32;
            version
        }
        Some(_) => return None,
    };
    Some(User {
        id: claims.get("id")?.as_str()?.to_owned(),
        role: Role::parse(claims.get("role")?.as_str()?)?,
        auth: claims
            .get("auth")
            .and_then(Js::as_str)
            .and_then(SessionAuth::parse),
        version,
    })
}

/// A seven-day session token.
pub fn issue(user: &User, key: &SessionKey, now_s: i64) -> String {
    #[derive(Serialize)]
    struct Claims<'a> {
        id: &'a str,
        role: Role,
        #[serde(skip_serializing_if = "Option::is_none")]
        auth: Option<&'static str>,
        sv: i32,
        iat: i64,
        exp: i64,
    }
    let claims = Claims {
        id: &user.id,
        role: user.role,
        auth: user.auth.map(SessionAuth::as_str),
        sv: user.version,
        iat: now_s,
        exp: now_s + WEEK_SECONDS,
    };
    let signed = format!(
        "{HEADER}.{}",
        URL_SAFE_NO_PAD.encode(js::stringify(&claims))
    );
    let signature = sign(key, &signed);
    format!("{signed}.{signature}")
}

/// Whether the account still exists with the token's role and version.
pub async fn session_is_live(db: &Db, user: &User) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar!(
        r#"SELECT EXISTS(
            SELECT 1 FROM "User" WHERE id = $1 AND role = $2 AND "sessionVersion" = $3
        ) AS "live!""#,
        user.id,
        user.role.as_str(),
        user.version
    )
    .fetch_one(db)
    .await
}

pub fn invalid_token() -> Stop {
    Reply::error(403, "forbidden_invalid_token").into()
}

/// A database outage is not a logout, and cannot authorize a request.
pub fn require_live(live: Result<bool, sqlx::Error>) -> Result<(), Stop> {
    match live {
        Ok(true) => Ok(()),
        Ok(false) => Err(invalid_token()),
        Err(_) => Err(Reply::error(503, "session_check_unavailable").into()),
    }
}

/// Whether the development user is staff.
pub async fn is_staff_account(db: &Db, id: &str) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar!(
        r#"SELECT EXISTS(SELECT 1 FROM "User" WHERE id = $1 AND role = 'admin') AS "staff!""#,
        id
    )
    .fetch_one(db)
    .await
}

/// #871: a learner's data is for the learner, for staff, and for a teacher who
/// owns a course the learner is enrolled in as a student.
pub async fn may_read_student(db: &Db, actor: &User, target: &str) -> Result<bool, sqlx::Error> {
    if actor.id == target || actor.is_staff() {
        return Ok(true);
    }
    if actor.role != Role::Teacher {
        return Ok(false);
    }
    sqlx::query_scalar!(
        r#"SELECT EXISTS(
            SELECT 1 FROM "Enrollment" e
            JOIN "Course" c ON c.id = e."courseId"
            JOIN "User" s ON s.id = e."studentId"
            WHERE e."studentId" = $1 AND c."teacherId" = $2 AND s.role = 'student'
        ) AS "enrolled!""#,
        target,
        actor.id
    )
    .fetch_one(db)
    .await
}

#[cfg(test)]
mod tests {
    use axum::http::header::{AUTHORIZATION, HeaderName, HeaderValue};

    use super::*;
    use crate::config::Mode;

    const NOW: i64 = 1_800_000_000;
    /// Signed by jsonwebtoken 9.0.3 with "parity-secret", iat 1800000000.
    const FROM_NODE: &str = include_str!("../tests/golden/token.txt");

    fn token(claims: &str) -> String {
        let signed = format!("{HEADER}.{}", URL_SAFE_NO_PAD.encode(claims));
        format!("{signed}.{}", sign(&session_key("s"), &signed))
    }

    #[test]
    fn only_a_debug_build_signs_a_developer_in() {
        let config = Config {
            mode: Mode::Development,
            dev_role_header: true,
            ..Config::default()
        };
        let header = |name, value| HeaderMap::from_iter([(name, HeaderValue::from_static(value))]);
        let mut role = header(HeaderName::from_static("x-role"), "admin");
        role.insert("x-user-id", HeaderValue::from_static("someone"));
        for headers in [header(AUTHORIZATION, "Bearer mock-token-for-mvp"), role] {
            let user = dev_user(&config, &headers);
            assert_eq!(user.is_some(), cfg!(debug_assertions));
        }
    }

    #[test]
    fn tokens_are_byte_for_byte_nodes() {
        let user = User {
            id: "u1".into(),
            role: Role::Student,
            auth: Some(SessionAuth::ClassCodePin),
            version: 3,
        };
        assert_eq!(
            issue(&user, &session_key("parity-secret"), NOW),
            FROM_NODE.trim()
        );
        assert_eq!(
            verify(FROM_NODE.trim(), &session_key("parity-secret"), NOW),
            Some(user)
        );
    }

    #[test]
    fn a_forged_changed_or_expired_token_is_refused() {
        let good = FROM_NODE.trim();
        assert!(verify(good, &session_key("other-secret"), NOW).is_none());
        assert!(verify(good, &session_key("parity-secret"), NOW + WEEK_SECONDS - 1).is_some());
        assert!(verify(good, &session_key("parity-secret"), NOW + WEEK_SECONDS).is_none());
        let forged = good.replacen('.', ".A", 1);
        assert!(verify(&forged, &session_key("parity-secret"), NOW).is_none());
        for bad in [
            "",
            "x",
            "a.b",
            "a.b.c",
            "..",
            &good[..good.len() - 1],
            &format!("{good}="),
        ] {
            assert!(
                verify(bad, &session_key("parity-secret"), NOW).is_none(),
                "{bad}"
            );
        }
        let none = URL_SAFE_NO_PAD.encode(r#"{"alg":"none"}"#);
        assert!(verify(&format!("{none}.{}.", "e30"), &session_key("s"), NOW).is_none());
    }

    #[test]
    fn claims_are_checked_as_node_checks_them() {
        let ok = |claims: &str| verify(&token(claims), &session_key("s"), NOW);
        assert_eq!(ok(r#"{"id":"a","role":"admin"}"#).unwrap().version, 0);
        assert!(ok(r#"{"id":"a","role":"admin","nbf":1800000000}"#).is_some());
        assert!(
            ok(r#"{"id":"a","role":"admin","auth":"magic"}"#)
                .unwrap()
                .auth
                .is_none()
        );
        for bad in [
            r#"{"id":1,"role":"admin"}"#,
            r#"{"role":"admin"}"#,
            r#"{"id":"a","role":"owner"}"#,
            r#"{"id":"a","role":"admin","sv":-1}"#,
            r#"{"id":"a","role":"admin","sv":1.5}"#,
            r#"{"id":"a","role":"admin","sv":null}"#,
            r#"{"id":"a","role":"admin","sv":2147483648}"#,
            r#"{"id":"a","role":"admin","exp":"never"}"#,
            r#"{"id":"a","role":"admin","nbf":1800000001}"#,
            r#""text""#,
        ] {
            assert!(ok(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn the_scheme_is_not_read_but_the_second_word_is() {
        let of = |value: &str| {
            let mut headers = HeaderMap::new();
            headers.insert("authorization", value.parse().unwrap());
            bearer(&headers).map(str::to_owned)
        };
        assert_eq!(of("Bearer t"), Some("t".into()));
        assert_eq!(of("Basic t more"), Some("t".into()));
        assert_eq!(of("Bearer  t"), None);
        assert_eq!(of("Bearer"), None);
    }
}
