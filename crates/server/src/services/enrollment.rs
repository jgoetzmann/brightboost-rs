//! How a learner comes to share with a cohort: by its code, or by accepting an
//! invitation (`backend/src/services/pathwaysAccess.ts`).
//!
//! What to store follows from what was read, so [`Change::save`] writes only if
//! the enrollment is still as it was read; otherwise the caller reads again. It
//! takes the advisory lock of the learner and the cohort first, as every other
//! writer of an enrollment does, and the invitation after it.

use serde::Serialize;

use super::pathways_access::{Relation, with_boundaries};
use crate::db::{Date, Db, Json, cuid};
use crate::js::{self, Js};

/// How often a request reads again because another one was faster. Each round
/// that fails is one that somebody else finished.
pub const ATTEMPTS: u32 = 5;

pub const REVOKED: &str = "revoked";

/// The row as the API shows it.
#[derive(Clone, Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Enrollment {
    pub id: String,
    pub userId: String,
    pub cohortId: String,
    pub enrolledAt: Date,
    pub status: String,
    pub source: String,
    pub acceptedAt: Option<Date>,
    pub revokedAt: Option<Date>,
    pub invitedById: Option<String>,
    pub trackBoundaries: Option<Json>,
}

impl Enrollment {
    pub fn relation(&self) -> Relation {
        Relation {
            status: self.status.clone(),
            source: self.source.clone(),
            acceptedAt: self.acceptedAt,
            snapshot: self.trackBoundaries.as_ref().map(Json::value),
        }
    }
}

/// Which invitations the change settles.
#[derive(Clone, Copy, Debug)]
pub enum Invites<'a> {
    /// This one is what the learner accepts. If it is no longer open, nothing
    /// is stored.
    Accept(&'a str),
    /// Those that wait for the learner in this cohort.
    Close,
}

#[derive(Debug)]
pub struct Change<'a> {
    pub user: &'a str,
    pub cohort: &'a str,
    /// The row as it was read, or that there was none.
    pub before: Option<&'a Relation>,
    pub source: &'a str,
    pub acceptedAt: Date,
    /// A trusted learner who shares more keeps the status; anyone else is active.
    pub keepsStatus: bool,
    /// Kept boundaries, and the tracks to share from now on.
    pub kept: Option<&'a Js>,
    pub tracks: &'a [String],
    pub invites: Invites<'a>,
    pub now: Date,
}

#[derive(Debug)]
pub enum Saved {
    Yes(Box<Enrollment>),
    /// The invitation to accept is no longer open.
    InviteGone,
    /// Another request changed the enrollment first.
    Raced,
}

impl Change<'_> {
    pub async fn save(&self, db: &Db) -> Result<Saved, sqlx::Error> {
        let boundaries = with_boundaries(self.kept, self.tracks, self.now);
        let accepts = match self.invites {
            Invites::Accept(id) => Some(id),
            Invites::Close => None,
        };
        let before = self.before;
        let snapshot = before.and_then(|row| row.snapshot.as_ref());
        let saved = sqlx::query!(
            r#"WITH lock AS MATERIALIZED (
                 SELECT pg_advisory_xact_lock(hashtext($2), hashtext($3)) AS held
               ), accepted AS MATERIALIZED (
                 SELECT i.id, i."invitedById" FROM "PathwayInvite" i, lock
                 WHERE i.id = $4 AND i.status = 'pending' AND i."expiresAt" > $5
                 FOR UPDATE OF i
               ), saved AS (
                 INSERT INTO "PathwayEnrollment" AS e
                   (id, "userId", "cohortId", "enrolledAt", status, source, "acceptedAt",
                    "invitedById", "trackBoundaries")
                 SELECT $1, $2, $3, $5, 'active', $6, $7, accepted."invitedById", $8::text::jsonb
                 FROM lock LEFT JOIN accepted ON true
                 WHERE $4::text IS NULL OR accepted.id IS NOT NULL
                 ON CONFLICT ("userId", "cohortId") DO UPDATE
                 SET status = CASE WHEN $14 THEN e.status ELSE 'active' END, source = EXCLUDED.source,
                     "acceptedAt" = EXCLUDED."acceptedAt",
                     "trackBoundaries" = EXCLUDED."trackBoundaries",
                     "revokedAt" = CASE WHEN $4::text IS NULL THEN e."revokedAt" END,
                     "invitedById" = CASE WHEN $4::text IS NULL THEN e."invitedById"
                                          ELSE EXCLUDED."invitedById" END
                 WHERE $9 AND e.status = $10 AND e.source = $11
                   AND e."acceptedAt" IS NOT DISTINCT FROM $12
                   AND e."trackBoundaries" IS NOT DISTINCT FROM $13::text::jsonb
                 RETURNING *
               ), settled AS (
                 UPDATE "PathwayInvite" i
                 SET status = 'accepted', "acceptedById" = $2, "acceptedAt" = $5
                 FROM saved JOIN "User" u ON u.id = saved."userId"
                 WHERE i.status = 'pending' AND CASE WHEN $4::text IS NULL
                   THEN i."cohortId" = $3 AND i.email = lower(u.email)
                        AND (u."homeAccessEnabled" AND u."managedByParent"
                             AND lower(u."parentEmail") = lower(u.email)) IS NOT TRUE
                   ELSE i.id = $4 END
               )
               SELECT EXISTS (SELECT 1 FROM accepted) AS "accepted!", saved.id AS "id?",
                      saved."enrolledAt" AS "enrolledAt?: Date", saved.status AS "status?",
                      saved.source AS "source?", saved."acceptedAt" AS "acceptedAt?: Date",
                      saved."revokedAt" AS "revokedAt?: Date", saved."invitedById" AS "invitedById?",
                      saved."trackBoundaries"::text AS "trackBoundaries?: Json"
               FROM lock LEFT JOIN saved ON true"#,
            cuid(),
            self.user,
            self.cohort,
            accepts,
            self.now.0,
            self.source,
            self.acceptedAt.0,
            js::stringify_string(&boundaries),
            before.is_some(),
            before.map_or("", |row| row.status.as_str()),
            before.map_or("", |row| row.source.as_str()),
            before.and_then(|row| row.acceptedAt).map(|at| at.0),
            snapshot.map(js::stringify_string),
            self.keepsStatus,
        )
        .fetch_one(db)
        .await?;
        let (Some(id), Some(enrolledAt), Some(status), Some(source)) =
            (saved.id, saved.enrolledAt, saved.status, saved.source)
        else {
            return Ok(if accepts.is_some() && !saved.accepted {
                Saved::InviteGone
            } else {
                Saved::Raced
            });
        };
        Ok(Saved::Yes(Box::new(Enrollment {
            id,
            userId: self.user.to_owned(),
            cohortId: self.cohort.to_owned(),
            enrolledAt,
            status,
            source,
            acceptedAt: saved.acceptedAt,
            revokedAt: saved.revokedAt,
            invitedById: saved.invitedById,
            trackBoundaries: saved.trackBoundaries,
        })))
    }
}

/// Closes what waits for the learner in a cohort they already share with.
pub async fn close_invites(
    db: &Db,
    user: &str,
    cohort: &str,
    now: Date,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        r#"UPDATE "PathwayInvite" i SET status = 'accepted', "acceptedById" = $1, "acceptedAt" = $3
           FROM "User" u
           WHERE u.id = $1 AND i."cohortId" = $2 AND i.status = 'pending' AND i.email = lower(u.email)
             AND (u."homeAccessEnabled" AND u."managedByParent"
                  AND lower(u."parentEmail") = lower(u.email)) IS NOT TRUE"#,
        user,
        cohort,
        now.0
    )
    .execute(db)
    .await
    .map(|_| ())
}
