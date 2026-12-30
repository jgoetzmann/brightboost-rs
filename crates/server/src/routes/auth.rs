//! `backend/src/routes/auth.ts`.

use std::sync::LazyLock;

use serde::Serialize;

use super::schemas::{name, safe_string};
use crate::auth::{self, Role, SessionAuth, SessionKey, User};
use crate::db::{Date, Db, cuid, now_ms};
use crate::http::reply::{Answer, OrFail, Reply, Stop, Typed, refuse};
use crate::http::route::{By, Req, Route, get, post};
use crate::js::{self, Js, Obj};
use crate::services::pathways_access::with_boundaries;
use crate::services::{audit, home_access, passwords};
use crate::zod::{Issue, Schema, first_message, number, object, string};

const HOUR_MS: i64 = 60 * 60 * 1000;
/// The oldest and the youngest who may register for Pathways.
const BIRTH_YEARS: (usize, usize) = (1990, 2015);
/// From this age on a learner is in the band `launch`.
const LAUNCH_AGE: i32 = 16;
/// How many letters of an id make an invented address unique enough: the end of
/// one is random.
const INVENTED: usize = 6;
const REGISTRATION: &str = "Registration failed. Please try again.";
const WRONG: &str = "Invalid credentials";

fn email() -> Schema {
    string()
        .email(Some("Invalid email"))
        .max_msg(255, "Email too long")
        .lowercase()
}

static SIGN_UP: LazyLock<Schema> = LazyLock::new(|| {
    object([
        ("name", name()),
        ("email", email()),
        ("password", home_access::password()),
        (
            "school",
            safe_string()
                .max_msg(100, "School name too long")
                .optional(),
        ),
        (
            "subject",
            safe_string()
                .max_msg(100, "Subject name too long")
                .optional(),
        ),
    ])
});
static SIGN_IN: LazyLock<Schema> =
    LazyLock::new(|| object([("email", email()), ("password", given_password())]));
static FORGOTTEN: LazyLock<Schema> = LazyLock::new(|| object([("email", email())]));
static RESET: LazyLock<Schema> = LazyLock::new(|| {
    object([
        ("token", string().min_msg(1, "Token is required")),
        ("password", home_access::password()),
    ])
});
static REGISTER: LazyLock<Schema> = LazyLock::new(|| {
    let (oldest, youngest) = BIRTH_YEARS;
    object([
        ("cohortCode", cohort_code()),
        ("displayName", string().max(100).trim().min(1)),
        ("email", string().max(254).email(None).optional().nullable()),
        ("password", string().min(6).max(100)),
        ("birthYear", number().int().min(oldest).max(youngest)),
    ])
});
static COHORT_SIGN_IN: LazyLock<Schema> = LazyLock::new(|| {
    object([
        ("cohortCode", cohort_code()),
        ("userId", string().max(128).trim().min(1)),
        ("password", given_password()),
    ])
});

fn given_password() -> Schema {
    string().min_msg(1, "Password is required").max(100)
}

fn cohort_code() -> Schema {
    string().max(64).trim().min(1).uppercase()
}

pub fn routes() -> Vec<Route> {
    vec![
        post("/api/signup/student", no_student_signup).limit(|l| &l.auth, By::Ip),
        post("/api/signup/teacher", sign_up).limit(|l| &l.auth, By::Ip),
        post("/api/login", sign_in).limit(|l| &l.auth, By::Ip),
        post("/api/auth/lookup-code", look_up),
        // The limits by code and by learner count what the schema has accepted, so
        // that a different spelling is no new budget.
        post("/api/auth/register-pathways", register)
            .limit(|l| &l.pathways_register_ip, By::Ip)
            .check(|req| accept(&REGISTER, req))
            .limit(
                |l| &l.pathways_register_code,
                By::Request(|req| text(&req.body, "cohortCode").to_owned()),
            ),
        post("/api/auth/pathways-code-login", cohort_sign_in)
            .limit(|l| &l.pathways_login_ip, By::Ip)
            .check(|req| accept(&COHORT_SIGN_IN, req))
            .limit(
                |l| &l.pathways_login_account,
                By::Request(|req| text(&req.body, "userId").to_owned()),
            ),
        get("/api/auth/cohort-roster/:code", cohort_roster),
        post("/api/auth/home-access/invite", preview_invite)
            .limit(|l| &l.home_access_proof, By::Ip),
        get("/api/auth/home-access/invite/:token", home_invite)
            .limit(|l| &l.home_access_proof, By::Ip),
        post("/api/auth/home-access/accept", accept_invite).limit(|l| &l.home_access_proof, By::Ip),
        post("/api/forgot-password", forgot_password).limit(|l| &l.auth, By::Ip),
        post("/api/reset-password", reset_password).limit(|l| &l.auth, By::Ip),
    ]
}

fn text<'a>(body: &'a Js, key: &str) -> &'a str {
    body.get(key).and_then(Js::as_str).unwrap_or_default()
}

/// Puts what the schema made of the body in its place.
fn accept(schema: &Schema, req: &mut Req) -> Result<(), Stop> {
    match schema.parse(&req.body) {
        Ok(body) => {
            req.body = body;
            Ok(())
        }
        Err(_) => refuse(400, "Invalid input"),
    }
}

#[derive(Serialize)]
struct Refused<'a> {
    error: &'a [Issue],
}

/// Or 400 with every issue, as the forms of these routes expect.
fn parse(schema: &Schema, body: &Js) -> Result<Js, Stop> {
    schema
        .parse(body)
        .map_err(|issues| Reply::refusal(400, &Refused { error: &issues }).into())
}

/// The account as its owner sees it, without the password.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
struct Account {
    id: String,
    name: String,
    email: Option<String>,
    #[serde(skip)]
    password: Option<String>,
    role: String,
    school: Option<String>,
    subject: Option<String>,
    bio: String,
    grade: Option<i32>,
    loginIcon: Option<String>,
    loginPin: Option<String>,
    preferredLanguage: Option<String>,
    #[cfg_attr(test, ts(type = "AccountMode"))]
    accountMode: String,
    homeAccessEnabled: bool,
    managedByParent: bool,
    parentEmail: Option<String>,
    xp: i32,
    level: String,
    streak: i32,
    avatarUrl: Option<String>,
    userType: String,
    ageBand: Option<String>,
    birthYear: Option<i32>,
    createdAt: Date,
    updatedAt: Date,
    #[serde(skip)]
    sessionVersion: i32,
}

impl Account {
    /// Its password hash. A child who signs in by icon has none.
    fn stored(&self) -> Option<&str> {
        self.password.as_deref().filter(|p| !p.is_empty())
    }
}

/// A statement that finds or makes an [`Account`]: what stands before and after its
/// columns, then the parameters.
macro_rules! account {
    ($before:tt, $after:tt, $($value:expr),* $(,)?) => {
        sqlx::query_as!(
            Account,
            $before
                + r#" id, name, email, password, role, school, subject, bio, grade, "loginIcon",
                    "loginPin", "preferredLanguage", "accountMode"::text AS "accountMode!",
                    "homeAccessEnabled", "managedByParent", "parentEmail", xp, level, streak,
                    "avatarUrl", "userType", "ageBand", "birthYear", "createdAt" AS "createdAt: Date",
                    "updatedAt" AS "updatedAt: Date", "sessionVersion" "#
                + $after,
            $($value),*
        )
    };
}

/// What a sign-up writes. The database has the rest.
struct New<'a> {
    name: &'a str,
    email: &'a str,
    password: String,
    role: Role,
    school: Option<&'a str>,
    subject: Option<&'a str>,
    pathways: Option<Pathways>,
}

struct Pathways {
    band: &'static str,
    born: i32,
}

impl New<'_> {
    async fn create(self, db: &Db) -> Result<Account, sqlx::Error> {
        let pathways = self.pathways.as_ref();
        account!(
            r#"INSERT INTO "User" (id, name, email, password, role, school, subject, "userType",
                                   "ageBand", "birthYear", "createdAt", "updatedAt")
               VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $11) RETURNING"#,
            "",
            cuid(),
            self.name,
            self.email,
            self.password,
            self.role.as_str(),
            self.school,
            self.subject,
            if pathways.is_some() { "pathways" } else { "k8" },
            pathways.map(|p| p.band),
            pathways.map(|p| p.born),
            Date::now().0
        )
        .fetch_one(db)
        .await
    }
}

/// The session of somebody who has just given a password.
fn token(account: &Account, key: &SessionKey) -> Result<String, Stop> {
    let role = Role::parse(&account.role)
        .ok_or_else(|| Stop::Unexpected(format!("no such role: {}", account.role)))?;
    let user = User {
        id: account.id.clone(),
        role,
        auth: Some(SessionAuth::Password),
        version: account.sessionVersion,
    };
    Ok(auth::issue(&user, key, now_ms() / 1000))
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
struct SignedIn<'a> {
    message: &'static str,
    user: &'a Account,
    token: String,
}

/// Children are added by an adult, in a class or a home group.
async fn no_student_signup(_: Req) -> Answer {
    refuse(403, "adult_provisioning_required")
}

async fn sign_up(req: Req) -> Answer<SignedIn<'static>> {
    #[derive(Serialize)]
    struct Taken {
        message: &'static str,
    }
    let body = parse(&SIGN_UP, &req.body)?;
    let (db, email) = (&req.app.db, text(&body, "email"));
    let taken = sqlx::query_scalar!(
        r#"SELECT EXISTS(SELECT 1 FROM "User" WHERE email = $1) AS "taken!""#,
        email
    );
    if taken.fetch_one(db).await? {
        return Ok(Reply::refusal(
            409,
            &Taken {
                message: "Email already in use",
            },
        ));
    }
    let new = New {
        name: text(&body, "name"),
        email,
        password: passwords::hash(text(&body, "password")).await?,
        role: Role::Teacher,
        school: body.get("school").and_then(Js::as_str),
        subject: body.get("subject").and_then(Js::as_str),
        pathways: None,
    };
    let account = new.create(db).await?;
    let mut meta = Obj::new();
    meta.set("email", email);
    meta.set("role", account.role.as_str());
    audit::log(db, "USER_SIGNUP", Some(&account.id), meta).await;
    let mut event = Obj::new();
    event.set("role", "teacher");
    event.set("signup_method", "email");
    let analytics = &req.app.analytics;
    analytics.track(&account.id, "account_registered", event);
    Ok(Reply::json(
        201,
        &SignedIn {
            message: "Teacher account created",
            token: token(&account, &req.app.session_key)?,
            user: &account,
        },
    ))
}

async fn sign_in(req: Req) -> Answer<SignedIn<'static>> {
    let body = parse(&SIGN_IN, &req.body)?;
    let (db, email) = (&req.app.db, text(&body, "email"));
    let account = account!("SELECT", r#"FROM "User" WHERE email = $1"#, email)
        .fetch_optional(db)
        .await?;
    let given = text(&body, "password");
    let wrong = match &account {
        None => {
            passwords::match_nobody().await?;
            Some("user_not_found")
        }
        Some(account) => match account.stored() {
            None => Some("no_password_set"),
            Some(stored) if passwords::matches(given, stored).await? => None,
            Some(_) => Some("invalid_password"),
        },
    };
    let mut meta = Obj::new();
    meta.set("email", email);
    if let Some(reason) = wrong {
        meta.set("reason", reason);
    }
    meta.set("ip", req.ip.as_str());
    let (Some(account), None) = (&account, wrong) else {
        let whose = account.as_ref().map(|a| a.id.as_str());
        audit::log(db, "LOGIN_FAILED", whose, meta).await;
        return refuse(401, WRONG);
    };
    audit::log(db, "USER_LOGIN", Some(&account.id), meta).await;
    let mut event = Obj::new();
    event.set("role", account.role.as_str());
    req.app.analytics.track(&account.id, "login", event);
    Ok(Reply::ok(&SignedIn {
        message: "Login successful",
        token: token(account, &req.app.session_key)?,
        user: account,
    }))
}

/// What a code opens: a class, or a Pathways cohort.
async fn look_up(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "LookedUpCode"))]
    struct Opens {
        r#type: &'static str,
        id: String,
        name: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        band: Option<String>,
    }
    let code = text(&req.body, "code");
    if code.is_empty() {
        return refuse(400, "Code is required");
    }
    let code = js::trim(code).to_uppercase();
    let class = sqlx::query!(
        r#"SELECT id, name FROM "Course" WHERE "joinCode" ILIKE $1 LIMIT 1"#,
        code
    );
    if let Some(class) = class.fetch_optional(&req.app.db).await? {
        return Ok(Reply::ok(&Opens {
            r#type: "k8_class",
            id: class.id,
            name: class.name,
            band: None,
        }));
    }
    let cohort = sqlx::query!(
        r#"SELECT id, name, band FROM "PathwayCohort" WHERE "joinCode" ILIKE $1 LIMIT 1"#,
        code
    );
    match cohort.fetch_optional(&req.app.db).await? {
        Some(cohort) => Ok(Reply::ok(&Opens {
            r#type: "pathways_cohort",
            id: cohort.id,
            name: cohort.name,
            band: Some(cohort.band),
        })),
        None => refuse(404, "Invalid code. Please check and try again."),
    }
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "JoinedCohort"))]
struct Joined<'a> {
    id: &'a str,
    name: &'a str,
    band: &'a str,
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "SignedInToCohort"))]
struct InCohort<'a> {
    user: &'a Account,
    token: String,
    cohort: Joined<'a>,
}

/// A learner registers with the code of a cohort, which is their own act: the
/// facilitator may see them from the start (#874). If the place in the cohort
/// cannot be stored the account stays, as in Node.
async fn register(req: Req) -> Answer<InCohort<'static>> {
    let (db, body) = (&req.app.db, &req.body);
    let given = Some(text(body, "email")).filter(|email| !email.is_empty());
    let invented = || {
        let id = cuid();
        format!("student_{}@brightboost.local", &id[id.len() - INVENTED..])
    };
    let email = given.map_or_else(invented, str::to_owned);
    let cohort = sqlx::query!(
        r#"SELECT id, name, band, COALESCE("trackIds", '{}') AS "trackIds!",
                  EXISTS(SELECT 1 FROM "User" WHERE email = $2) AS "taken!"
           FROM "PathwayCohort" WHERE "joinCode" ILIKE $1 LIMIT 1"#,
        text(body, "cohortCode"),
        email
    );
    let Some(cohort) = cohort.fetch_optional(db).await.or_fail(REGISTRATION)? else {
        return refuse(404, "Invalid cohort code.");
    };
    if cohort.taken {
        return refuse(
            409,
            "An account with this email already exists. Try logging in instead.",
        );
    }
    #[expect(clippy::cast_possible_truncation, reason = "the schema bounds it")]
    let born = body
        .get("birthYear")
        .and_then(Js::as_f64)
        .unwrap_or_default() as i32;
    let grown = Date::now().0.year() - born >= LAUNCH_AGE;
    let new = New {
        name: text(body, "displayName"),
        email: &email,
        password: passwords::hash(text(body, "password")).await?,
        role: Role::Student,
        school: None,
        subject: None,
        pathways: Some(Pathways {
            band: if grown { "launch" } else { "explorer" },
            born,
        }),
    };
    let account = new.create(db).await.or_fail(REGISTRATION)?;
    let now = Date::now();
    let boundaries = with_boundaries(None, &cohort.trackIds, now);
    sqlx::query!(
        r#"INSERT INTO "PathwayEnrollment"
             (id, "userId", "cohortId", "enrolledAt", status, source, "acceptedAt", "trackBoundaries")
           VALUES ($1, $2, $3, $4, 'active', 'self_register', $4, $5::text::jsonb)"#,
        cuid(),
        account.id,
        cohort.id,
        now.0,
        js::stringify_string(&boundaries)
    )
    .execute(db)
    .await
    .or_fail(REGISTRATION)?;
    let mut meta = Obj::new();
    meta.set("email", email);
    meta.set("cohortId", cohort.id.as_str());
    audit::log(db, "PATHWAYS_REGISTER", Some(&account.id), meta).await;
    let mut event = Obj::new();
    event.set("role", "student");
    event.set("signup_method", "cohort_code");
    let analytics = &req.app.analytics;
    analytics.track(&account.id, "account_registered", event);
    Ok(Reply::json(
        201,
        &InCohort {
            token: token(&account, &req.app.session_key)?,
            user: &account,
            cohort: Joined {
                id: &cohort.id,
                name: &cohort.name,
                band: &cohort.band,
            },
        },
    ))
}

/// A learner signs in to a cohort that has not removed them (#874).
async fn cohort_sign_in(req: Req) -> Answer<InCohort<'static>> {
    let (db, body) = (&req.app.db, &req.body);
    let cohort = sqlx::query!(
        r#"SELECT id, name, band FROM "PathwayCohort" WHERE "joinCode" ILIKE $1 LIMIT 1"#,
        text(body, "cohortCode")
    );
    let cohort = cohort.fetch_optional(db).await?;
    let learner = match &cohort {
        None => None,
        Some(cohort) => {
            let learner = account!(
                "SELECT",
                r#"FROM "User" WHERE id = $1 AND EXISTS (
                     SELECT 1 FROM "PathwayEnrollment"
                     WHERE "userId" = $1 AND "cohortId" = $2 AND status IN ('active', 'completed'))"#,
                text(body, "userId"),
                cohort.id
            );
            learner.fetch_optional(db).await?
        }
    };
    let right = match learner.as_ref().and_then(Account::stored) {
        Some(stored) => passwords::matches(text(body, "password"), stored).await?,
        None => {
            passwords::match_nobody().await?;
            false
        }
    };
    let (Some(cohort), Some(learner), true) = (&cohort, &learner, right) else {
        return refuse(401, WRONG);
    };
    Ok(Reply::ok(&InCohort {
        token: token(learner, &req.app.session_key)?,
        user: learner,
        cohort: Joined {
            id: &cohort.id,
            name: &cohort.name,
            band: &cohort.band,
        },
    }))
}

/// The learners of a Pathways cohort, for sign-in by code.
async fn cohort_roster(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "CohortRosterStudent"))]
    struct Student {
        id: String,
        name: String,
    }
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "CohortRoster"))]
    struct Cohort {
        cohortId: String,
        cohortName: String,
        students: Vec<Student>,
    }
    let rows = sqlx::query!(
        r#"SELECT c.id, c.name, u.id AS "user_id?", u.name AS "user_name?"
           FROM (SELECT id, name FROM "PathwayCohort" WHERE "joinCode" ILIKE $1 LIMIT 1) c
           LEFT JOIN "PathwayEnrollment" e ON e."cohortId" = c.id AND e.status = 'active'
           LEFT JOIN LATERAL (
             SELECT id, name FROM "User" WHERE id = e."userId" OFFSET 0) u ON true"#,
        req.params.get("code").to_uppercase()
    )
    .fetch_all(&req.app.db)
    .await?;
    let mut cohort = None;
    for row in rows {
        let cohort = cohort.get_or_insert_with(|| Cohort {
            cohortId: row.id,
            cohortName: row.name,
            students: Vec::new(),
        });
        if let (Some(id), Some(name)) = (row.user_id, row.user_name) {
            cohort.students.push(Student { id, name });
        }
    }
    match cohort {
        Some(cohort) => Ok(Reply::ok(&cohort)),
        None => refuse(404, "Invalid code."),
    }
}

/// The page posts the proof, so that it is in no address the browser keeps. The
/// GET stays for pages already open.
async fn preview_invite(req: Req) -> Answer<home_access::Invite> {
    preview(&req, req.body.get("token")).await
}

async fn home_invite(req: Req) -> Answer<home_access::Invite> {
    preview(&req, Some(&req.params.get("token").into())).await
}

async fn preview(req: &Req, token: Option<&Js>) -> Answer<home_access::Invite> {
    match home_access::TOKEN.parse_opt(token) {
        Ok(token) => {
            let token = token.as_str().unwrap_or_default();
            Ok(Reply::ok(
                &home_access::read_invite(&req.app.db, token).await?,
            ))
        }
        Err(issues) => refuse(400, first_message(&issues)),
    }
}

/// Binds the home sign-in to the child the emailed proof is for (#872).
async fn accept_invite(req: Req) -> Answer<home_access::Done> {
    let bound = home_access::accept(&req.app.db, &req.body).await?;
    let mut meta = Obj::new();
    meta.set("email", bound.email);
    meta.set("adultEmail", bound.adult);
    meta.set("ip", req.ip.as_str());
    audit::log(
        &req.app.db,
        "HOME_ACCESS_ENABLED",
        Some(&bound.student),
        meta,
    )
    .await;
    Ok(Reply::ok(&home_access::DONE))
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "Message"))]
struct Told {
    message: &'static str,
}

/// Mails a link to set a new password. The answer is the same for an address
/// nobody has.
async fn forgot_password(req: Req) -> Answer<Told> {
    const SENT: Told = Told {
        message: "If that email exists, a reset link has been sent.",
    };
    let body = parse(&FORGOTTEN, &req.body)?;
    let (db, email) = (&req.app.db, text(&body, "email"));
    let account = sqlx::query_scalar!(r#"SELECT id FROM "User" WHERE email = $1"#, email);
    let Some(account) = account.fetch_optional(db).await? else {
        return Ok(Reply::ok(&SENT));
    };
    let (token, now) = (home_access::new_token()?, now_ms());
    sqlx::query!(
        r#"INSERT INTO "PasswordResetToken" (id, "userId", token, "expiresAt", "createdAt")
           VALUES ($1, $2, $3, $4, $5)"#,
        cuid(),
        account,
        token,
        Date::from_ms(now + HOUR_MS).0,
        Date::from_ms(now).0
    )
    .execute(db)
    .await?;
    let link = format!(
        "{}/reset-password#token={token}",
        req.app.config.frontend_url
    );
    req.app.mail.password_reset(email, &link).await;
    let mut meta = Obj::new();
    meta.set("email", email);
    meta.set("ip", req.ip.as_str());
    audit::log(db, "PASSWORD_RESET_REQUESTED", Some(&account), meta).await;
    Ok(Reply::ok(&SENT))
}

/// Sets a new password, which ends every session of the account.
async fn reset_password(req: Req) -> Answer<Told> {
    let body = parse(&RESET, &req.body)?;
    let db = &req.app.db;
    let link = sqlx::query!(
        r#"SELECT r.id, r."userId", u.email FROM "PasswordResetToken" r JOIN "User" u ON u.id = r."userId"
           WHERE r.token = $1 AND r."usedAt" IS NULL AND r."expiresAt" >= $2"#,
        text(&body, "token"),
        Date::now().0
    );
    let Some(link) = link.fetch_optional(db).await? else {
        return refuse(400, "Invalid or expired reset token");
    };
    let password = passwords::hash(text(&body, "password")).await?;
    // The account first, then the link: both or neither.
    let changed = sqlx::query!(
        r#"WITH changed AS (
             UPDATE "User" SET password = $3, "updatedAt" = $4 WHERE id = $1 RETURNING id)
           UPDATE "PasswordResetToken" r SET "usedAt" = $4 FROM changed
           WHERE r.id = $2 AND r."userId" = changed.id"#,
        link.userId,
        link.id,
        password,
        Date::now().0
    );
    if changed.execute(db).await?.rows_affected() == 0 {
        return Err(Stop::Unexpected("the account is gone".to_owned()));
    }
    let mut meta = Obj::new();
    meta.set("email", link.email);
    meta.set("ip", req.ip.as_str());
    audit::log(db, "PASSWORD_RESET_COMPLETED", Some(&link.userId), meta).await;
    Ok(Reply::ok(&Told {
        message: "Password reset successfully",
    }))
}
