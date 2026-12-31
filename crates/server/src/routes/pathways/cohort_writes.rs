//! What a facilitator changes in their own cohorts.
//!
//! Each statement joins the caller's account, so it finds and changes nothing
//! for an ended session: what comes back is also the session check. When
//! nothing comes back the pipeline asks about the session before it lets the
//! 404 out.

use std::sync::LazyLock;

use serde::Serialize;

use super::cohorts::CohortRow;
use super::{nobody, whole};
use crate::db::{Date, Json, cuid};
use crate::http::reply::{Answer, Reply, Stop, Typed, refuse};
use crate::http::route::Req;
use crate::js::{self, Js};
use crate::routes::schemas::parsed;
use crate::services::pathways_access::NO_COHORT;
use crate::zod::{Schema, array, enumeration, number, object, string};

/// Longest name a cohort list still shows on two lines.
const NAME_MAX: usize = 200;
/// Of a description, and of one note.
const TEXT_MAX: usize = 2000;
const MAX_ENROLLMENT: f64 = 500.0;
/// A class and a few more, for a facilitator who does not say.
const DEFAULT_ENROLLMENT: i32 = 25;
/// An invitation can wait over two weekly meetings.
const INVITE_MS: i64 = 14 * 24 * 60 * 60 * 1000;
const JOIN_CODE_LENGTH: usize = 6;
const JOIN_CODE_BASE: u32 = 36;
/// Of two billion codes the first is almost surely free.
const JOIN_CODE_TRIES: u32 = 5;

static COHORT: LazyLock<Schema> = LazyLock::new(cohort);
static CHANGES: LazyLock<Schema> = LazyLock::new(|| cohort().partial());
static NOTE: LazyLock<Schema> = LazyLock::new(|| object([("text", string().min(1).max(TEXT_MAX))]));
static EMAIL: LazyLock<Schema> = LazyLock::new(|| {
    string()
        .trim()
        .lowercase()
        .email(Some("Invalid email"))
        .max_msg(255, "Email too long")
});

fn cohort() -> Schema {
    object([
        ("name", string().min(1).max(NAME_MAX)),
        ("band", enumeration(&["explorer", "launch", "mixed"])),
        ("sitePartner", string().optional()),
        ("trackIds", array(string()).min(1)),
        ("startDate", string().datetime(None).optional()),
        ("endDate", string().datetime(None).optional()),
        ("description", string().max(TEXT_MAX).optional()),
        (
            "maxEnrollment",
            number()
                .int()
                .at_least(1.0, None)
                .at_most(MAX_ENROLLMENT, None)
                .optional(),
        ),
    ])
}

/// A parsed cohort, whole or in part.
struct Given<'a> {
    name: Option<&'a str>,
    band: Option<&'a str>,
    sitePartner: Option<&'a str>,
    trackIds: Option<Vec<String>>,
    startDate: Option<Date>,
    endDate: Option<Date>,
    description: Option<&'a str>,
    maxEnrollment: Option<i32>,
}

impl<'a> Given<'a> {
    fn new(body: &'a Js) -> Self {
        let text = |key| body.get(key).and_then(Js::as_str);
        let tracks = body.get("trackIds").and_then(Js::as_arr);
        Self {
            name: text("name"),
            band: text("band"),
            sitePartner: text("sitePartner"),
            trackIds: tracks.map(|all| {
                let slugs = all.iter().filter_map(Js::as_str);
                slugs.map(str::to_owned).collect()
            }),
            startDate: text("startDate").and_then(Date::parse),
            endDate: text("endDate").and_then(Date::parse),
            description: text("description"),
            maxEnrollment: whole(body, "maxEnrollment"),
        }
    }

    fn is_empty(&self) -> bool {
        self.name.is_none()
            && self.band.is_none()
            && self.sitePartner.is_none()
            && self.trackIds.is_none()
            && self.startDate.is_none()
            && self.endDate.is_none()
            && self.description.is_none()
            && self.maxEnrollment.is_none()
    }
}

/// `query_as!` for a whole cohort, whose columns stand between the two texts.
macro_rules! cohort_row {
    ($before:tt, $after:tt $(, $arg:expr)* $(,)?) => {
        sqlx::query_as!(
            CohortRow,
            $before
                + r#" c.id, c.name, c.band, c."sitePartner", c."facilitatorId",
                      c."startDate" AS "startDate: Date", c."endDate" AS "endDate: Date",
                      COALESCE(c."trackIds", '{}') AS "trackIds!", c."joinCode", c.description,
                      c."maxEnrollment", c.status, c.notes::text AS "notes: Json",
                      c."createdAt" AS "createdAt: Date", c."updatedAt" AS "updatedAt: Date" "#
                + $after,
            $($arg),*
        )
    };
}

/// `Math.random().toString(36).substring(2, 8).toUpperCase()`.
fn join_code() -> Result<String, Stop> {
    let mut random = [0; JOIN_CODE_LENGTH * 4];
    getrandom::fill(&mut random).map_err(|cause| Stop::Unexpected(cause.to_string()))?;
    let digits = random.as_chunks::<4>().0.iter().filter_map(|four| {
        char::from_digit(u32::from_le_bytes(*four) % JOIN_CODE_BASE, JOIN_CODE_BASE)
    });
    Ok(digits.map(|digit| digit.to_ascii_uppercase()).collect())
}

pub async fn create(req: Req) -> Answer<CohortRow> {
    let body = parsed(&COHORT, &req.body)?;
    let given = Given::new(&body);
    let user = req.user()?;
    let made = cohort_row!(
        r#"INSERT INTO "PathwayCohort" AS c
             (id, name, band, "sitePartner", "facilitatorId", "startDate", "endDate", "trackIds",
              "joinCode", description, "maxEnrollment", status, "createdAt", "updatedAt")
           SELECT $5, $6, $7, $8, me.id, $9, $10, $11, $12, $13, $14, 'draft', $15, $15
           FROM "User" me
           WHERE me.id = $1 AND ($4 OR (me.role = $2 AND me."sessionVersion" = $3))
           RETURNING"#,
        "",
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled(),
        cuid(),
        given.name,
        given.band,
        given.sitePartner,
        given.startDate.map(|date| date.0),
        given.endDate.map(|date| date.0),
        given.trackIds.as_deref(),
        join_code()?,
        given.description,
        given.maxEnrollment.unwrap_or(DEFAULT_ENROLLMENT),
        Date::now().0
    );
    match req.proven(made.fetch_optional(&req.app.db)).await? {
        Some(cohort) => Ok(Reply::json(201, &cohort)),
        None => nobody(),
    }
}

pub async fn change(req: Req) -> Answer<CohortRow> {
    let body = parsed(&CHANGES, &req.body)?;
    let fits = body.is_storable();
    let given = Given::new(if fits { &body } else { &Js::Null });
    save(&req, given, None, fits).await
}

pub async fn start(req: Req) -> Answer<CohortRow> {
    become_(req, "active").await
}

pub async fn pause(req: Req) -> Answer<CohortRow> {
    become_(req, "paused").await
}

pub async fn end(req: Req) -> Answer<CohortRow> {
    become_(req, "ended").await
}

pub async fn archive(req: Req) -> Answer<CohortRow> {
    become_(req, "archived").await
}

/// From whatever it was before.
async fn become_(req: Req, status: &str) -> Answer<CohortRow> {
    save(&req, Given::new(&Js::Null), Some(status), true).await
}

/// Changes what is given. No field of a cohort can be emptied, so NULL stands
/// for one that was not. Without `fits` there was one that cannot be stored.
async fn save(req: &Req, given: Given<'_>, status: Option<&str>, fits: bool) -> Answer<CohortRow> {
    let user = req.user()?;
    let (id, settled) = (req.params.get("id"), req.session.is_settled());
    let db = &req.app.db;
    let cohort = if given.is_empty() && status.is_none() && fits {
        // Not even the time of the last change moves.
        let found = cohort_row!(
            "SELECT",
            r#"FROM "PathwayCohort" c JOIN "User" me ON me.id = c."facilitatorId"
               WHERE me.id = $1 AND ($4 OR (me.role = $2 AND me."sessionVersion" = $3))
                 AND c.id = $5"#,
            user.id,
            user.role.as_str(),
            user.version,
            settled,
            id
        );
        req.proven(found.fetch_optional(db)).await?
    } else {
        let changed = cohort_row!(
            r#"UPDATE "PathwayCohort" c
               SET name = COALESCE($6, c.name), band = COALESCE($7, c.band),
                   "sitePartner" = COALESCE($8, c."sitePartner"),
                   "startDate" = COALESCE($9, c."startDate"), "endDate" = COALESCE($10, c."endDate"),
                   "trackIds" = COALESCE($11, c."trackIds"),
                   description = COALESCE($12, c.description),
                   "maxEnrollment" = COALESCE($13, c."maxEnrollment"),
                   status = COALESCE($14, c.status), "updatedAt" = $15
               FROM "User" me
               WHERE me.id = $1 AND ($4 OR (me.role = $2 AND me."sessionVersion" = $3))
                 AND c.id = $5 AND c."facilitatorId" = me.id
               RETURNING"#,
            "",
            user.id,
            user.role.as_str(),
            user.version,
            settled,
            id,
            given.name,
            given.band,
            given.sitePartner,
            given.startDate.map(|date| date.0),
            given.endDate.map(|date| date.0),
            given.trackIds.as_deref(),
            given.description,
            given.maxEnrollment,
            status,
            // No time is an error, but only once the cohort is found.
            fits.then(|| Date::now().0)
        );
        req.proven(changed.fetch_optional(db)).await?
    };
    match cohort {
        Some(cohort) => Ok(Reply::ok(&cohort)),
        None => refuse(404, NO_COHORT),
    }
}

pub async fn regenerate_code(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "JoinCode"))]
    struct Code {
        joinCode: String,
    }
    let user = req.user()?;
    let mut tries = 1;
    loop {
        let changed = sqlx::query_scalar!(
            r#"UPDATE "PathwayCohort" c SET "joinCode" = $6, "updatedAt" = $7
               FROM "User" me
               WHERE me.id = $1 AND ($4 OR (me.role = $2 AND me."sessionVersion" = $3))
                 AND c.id = $5 AND c."facilitatorId" = me.id
               RETURNING c."joinCode""#,
            user.id,
            user.role.as_str(),
            user.version,
            req.session.is_settled(),
            req.params.get("id"),
            join_code()?,
            Date::now().0
        )
        .fetch_optional(&req.app.db)
        .await;
        let taken = matches!(&changed, Err(sqlx::Error::Database(e)) if e.is_unique_violation());
        if taken && tries < JOIN_CODE_TRIES {
            tries += 1;
            continue;
        }
        return match req.proven(async { changed }).await? {
            Some(joinCode) => Ok(Reply::ok(&Code { joinCode })),
            None => refuse(404, NO_COHORT),
        };
    }
}

/// Appends to the list. Of what is no list, a text gives its characters and
/// anything else fails, as when JavaScript spreads it.
pub async fn add_note(req: Req) -> Answer<impl Typed> {
    let body = parsed(&NOTE, &req.body)?;
    let user = req.user()?;
    let now = Date::now();
    let notes = sqlx::query_scalar!(
        r#"UPDATE "PathwayCohort" c
           SET notes = CASE COALESCE(jsonb_typeof(c.notes), 'null')
                 WHEN 'null' THEN '[]'
                 WHEN 'array' THEN c.notes
                 WHEN 'string' THEN to_jsonb(string_to_array(c.notes #>> '{}', NULL))
                 ELSE (SELECT jsonb_agg(note) FROM jsonb_array_elements(c.notes) note)
               END || jsonb_build_array(
                 jsonb_build_object('text', $6::text, 'author', me.name, 'ts', $7::text)),
               "updatedAt" = $8
           FROM "User" me
           WHERE me.id = $1 AND ($4 OR (me.role = $2 AND me."sessionVersion" = $3))
             AND c.id = $5 AND c."facilitatorId" = me.id
           RETURNING c.notes::text AS "notes!: Json""#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled(),
        req.params.get("id"),
        body.get("text").and_then(Js::as_str).map(js::storable),
        now.iso(),
        // No time is an error, but only once the cohort is found.
        body.is_storable().then_some(now.0)
    );
    match req.proven(notes.fetch_optional(&req.app.db)).await? {
        Some(notes) => Ok(Reply::ok(&notes)),
        None => refuse(404, NO_COHORT),
    }
}

/// Records an invitation for an address. The answer is the same whether or not
/// it has an account, and nothing here looks. An accepted invitation stays as
/// it is while its learner shares with the cohort; any other is renewed.
pub async fn invite(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS))]
    struct Invited {
        invited: bool,
    }
    let Ok(email) = EMAIL.parse_opt(req.body.get("email")) else {
        return refuse(400, "invalid_email");
    };
    let user = req.user()?;
    let now = Date::now();
    let mine = sqlx::query_scalar!(
        r#"WITH mine AS MATERIALIZED (
             SELECT c.id FROM "PathwayCohort" c JOIN "User" me ON me.id = c."facilitatorId"
             WHERE me.id = $1 AND ($4 OR (me.role = $2 AND me."sessionVersion" = $3)) AND c.id = $5
           ), invited AS (
             INSERT INTO "PathwayInvite" AS i
               (id, "cohortId", email, "invitedById", status, "expiresAt", "createdAt")
             SELECT $6, mine.id, $7, $1, 'pending', $8, $9 FROM mine
             ON CONFLICT ("cohortId", email) DO UPDATE
             SET "invitedById" = EXCLUDED."invitedById", "expiresAt" = EXCLUDED."expiresAt",
                 status = 'pending', "declinedAt" = NULL, "revokedAt" = NULL
             WHERE i.status <> 'accepted' OR NOT EXISTS (
               SELECT 1 FROM "PathwayEnrollment" e
               WHERE e."userId" = i."acceptedById" AND e."cohortId" = i."cohortId"
                 AND e.status IN ('active', 'completed') AND e."acceptedAt" IS NOT NULL)
           )
           SELECT 1 AS "mine!" FROM mine"#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled(),
        req.params.get("id"),
        cuid(),
        email.as_str(),
        Date::from_ms(now.ms() + INVITE_MS).0,
        now.0
    );
    match req.proven(mine.fetch_optional(&req.app.db)).await? {
        Some(_) => Ok(Reply::json(202, &Invited { invited: true })),
        None => refuse(404, "cohort_not_found"),
    }
}

pub async fn withdraw_invite(req: Req) -> Answer {
    let (user, invite) = (req.user()?, req.params.get("inviteId"));
    let withdrawn = sqlx::query_scalar!(
        r#"WITH mine AS MATERIALIZED (
             SELECT c.id FROM "PathwayCohort" c JOIN "User" me ON me.id = c."facilitatorId"
             WHERE me.id = $1 AND ($4 OR (me.role = $2 AND me."sessionVersion" = $3)) AND c.id = $5
           ), withdrawn AS (
             UPDATE "PathwayInvite" i SET status = 'revoked', "revokedAt" = $7 FROM mine
             WHERE i.id = $6 AND i."cohortId" = mine.id AND i.status IN ('pending', 'declined')
             RETURNING 1
           )
           SELECT EXISTS (SELECT 1 FROM withdrawn) AS "withdrawn!" FROM mine"#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled(),
        req.params.get("id"),
        js::storable(invite),
        Date::now().0
    );
    match req.proven(withdrawn.fetch_optional(&req.app.db)).await? {
        Some(true) => Ok(Reply::empty(204)),
        Some(false) if !js::is_storable(invite) => no_id(),
        Some(false) => refuse(404, "invite_not_found"),
        None => refuse(404, NO_COHORT),
    }
}

/// Keeps the enrollment as revoked, so that an old code or acceptance cannot
/// bring it back, and closes the learner's invitations to this cohort. Under
/// the lock of every writer of this enrollment (`services::pathways_access`).
pub async fn remove_learner(req: Req) -> Answer {
    let (user, learner) = (req.user()?, req.params.get("userId"));
    let mine = sqlx::query_scalar!(
        r#"WITH mine AS MATERIALIZED (
             SELECT c.id, pg_advisory_xact_lock(hashtext($6), hashtext(c.id)) AS held
             FROM "PathwayCohort" c JOIN "User" me ON me.id = c."facilitatorId"
             WHERE me.id = $1 AND ($4 OR (me.role = $2 AND me."sessionVersion" = $3)) AND c.id = $5
           ), removed AS (
             UPDATE "PathwayEnrollment" e SET status = 'revoked', "revokedAt" = $7 FROM mine
             WHERE e."cohortId" = mine.id AND e."userId" = $6 AND e.status <> 'revoked'
           ), closed AS (
             UPDATE "PathwayInvite" i SET status = 'revoked', "revokedAt" = $7
             FROM mine, "User" u
             WHERE u.id = $6 AND i."cohortId" = mine.id AND i.email = lower(u.email)
               AND i.status IN ('pending', 'declined', 'accepted')
           )
           SELECT 1 AS "mine!" FROM mine"#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled(),
        req.params.get("id"),
        js::storable(learner),
        Date::now().0
    );
    match req.proven(mine.fetch_optional(&req.app.db)).await? {
        Some(_) if !js::is_storable(learner) => no_id(),
        Some(_) => Ok(Reply::empty(204)),
        None => refuse(404, NO_COHORT),
    }
}

/// Postgres would have refused to look for it, once the cohort was found.
fn no_id<T>() -> Result<T, Stop> {
    Err(Stop::Unexpected("no id has a zero in it".to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_join_code_is_six_digits_of_base_36() -> Result<(), Stop> {
        let (a, b) = (join_code()?, join_code()?);
        assert_ne!(a, b);
        assert_eq!(a.len(), JOIN_CODE_LENGTH);
        let digit = |c: char| c.is_ascii_digit() || c.is_ascii_uppercase();
        assert!(a.chars().all(digit), "{a}");
        // Every one of them is used.
        let many: String = (0..200).map(|_| join_code()).collect::<Result<_, _>>()?;
        assert!(many.contains('0') && many.contains('Z'), "{many}");
        Ok(())
    }

    #[test]
    fn only_what_is_given_changes() {
        assert!(Given::new(&Js::Null).is_empty());
        let body = CHANGES.parse(&Js::Obj([("maxEnrollment", 3)].into_iter().collect()));
        let body = body.unwrap_or(Js::Null);
        let given = Given::new(&body);
        assert!(!given.is_empty());
        assert_eq!((given.maxEnrollment, given.name), (Some(3), None));
    }
}
