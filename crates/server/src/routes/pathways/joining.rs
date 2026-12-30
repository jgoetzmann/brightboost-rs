//! A learner joins a cohort, or answers an invitation to one.

use serde::Serialize;

use super::learner::FAILED;
use crate::db::{Date, Json};
use crate::http::reply::{Answer, OrFail, Reply, Stop, Typed, refuse};
use crate::http::route::Req;
use crate::js::{self, Js};
use crate::services::enrollment::{
    ATTEMPTS, Change, Enrollment, Invites, REVOKED, Saved, close_invites,
};
use crate::services::pathways_access::{Offer, Preview, Relation};

const NO_INVITE: &str = "invite_not_found";

fn too_busy<T>() -> Result<T, Stop> {
    eprintln!("Pathways access error: others changed the enrollment {ATTEMPTS} times");
    refuse(500, FAILED)
}

struct Found {
    offer: Offer,
    row: Option<Enrollment>,
    /// An invitation to this cohort waits for the learner.
    invited: bool,
}

/// By code any cohort, by id only one in which the learner has a row.
async fn find(
    req: &Req,
    code: Option<&str>,
    cohort: Option<&str>,
) -> Result<Option<Found>, sqlx::Error> {
    let Ok(user) = req.user() else {
        return Ok(None);
    };
    let found = sqlx::query!(
        r#"SELECT c.id, c.name, c.band, c."sitePartner", COALESCE(c."trackIds", '{}') AS "trackIds!",
                  f.name AS facilitator, e.id AS "enrollment?", e."enrolledAt" AS "enrolledAt?: Date",
                  e.status AS "status?", e.source AS "source?", e."acceptedAt" AS "acceptedAt?: Date",
                  e."revokedAt" AS "revokedAt?: Date", e."invitedById" AS "invitedById?",
                  e."trackBoundaries"::text AS "trackBoundaries?: Json",
                  EXISTS (
                    SELECT 1 FROM "PathwayInvite" i JOIN "User" u ON i.email = lower(u.email)
                    WHERE u.id = $1 AND i."cohortId" = c.id AND i.status = 'pending'
                      AND (u."homeAccessEnabled" AND u."managedByParent"
                           AND lower(u."parentEmail") = lower(u.email)) IS NOT TRUE
                  ) AS "invited!"
           FROM "PathwayCohort" c
           JOIN "User" f ON f.id = c."facilitatorId"
           LEFT JOIN "PathwayEnrollment" e ON e."cohortId" = c.id AND e."userId" = $1
           WHERE c.id = COALESCE(
             (SELECT id FROM "PathwayCohort" WHERE "joinCode" ILIKE $2 LIMIT 1),
             (SELECT "cohortId" FROM "PathwayEnrollment" WHERE "userId" = $1 AND "cohortId" = $3))"#,
        user.id,
        code.map(str::to_uppercase),
        cohort.filter(|_| code.is_none())
    )
    .fetch_optional(&req.app.db)
    .await?;
    Ok(found.map(|found| {
        let known = (
            found.enrollment,
            found.enrolledAt,
            found.status,
            found.source,
        );
        let row = match known {
            (Some(id), Some(enrolledAt), Some(status), Some(source)) => Some(Enrollment {
                id,
                userId: user.id.clone(),
                cohortId: found.id.clone(),
                enrolledAt,
                status,
                source,
                acceptedAt: found.acceptedAt,
                revokedAt: found.revokedAt,
                invitedById: found.invitedById,
                trackBoundaries: found.trackBoundaries,
            }),
            _ => None,
        };
        Found {
            offer: Offer {
                id: found.id,
                name: found.name,
                band: found.band,
                sitePartner: found.sitePartner,
                trackIds: found.trackIds,
                facilitator: found.facilitator,
            },
            row,
            invited: found.invited,
        }
    }))
}

/// Confirms what a preview showed. With nothing left to share it changes
/// nothing, so sending it twice is harmless; otherwise it must name the preview
/// of what is true now. Removed by the facilitator is final here: the code that
/// everybody has is no new invitation.
pub async fn enroll(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "EnrollmentConfirmed"))]
    struct Confirmed<'a> {
        enrolled: bool,
        changed: bool,
        cohortName: &'a str,
        enrollment: &'a Enrollment,
        preview: Preview<'a>,
    }
    let text = |key| req.body.get(key).and_then(Js::as_str);
    let given = |key| text(key).filter(|value| !value.is_empty());
    let (code, cohort) = (given("joinCode"), given("cohortId"));
    if code.is_none() && cohort.is_none() {
        return refuse(400, "Join code required");
    }
    let code = code.map(js::trim).filter(|code| !code.is_empty());
    if code.is_none() && cohort.is_none() {
        return refuse(400, "consent_ref_required");
    }
    let version = text("version").unwrap_or_default();
    let (user, db) = (&req.user()?.id, &req.app.db);
    for _ in 0..ATTEMPTS {
        let Some(found) = find(&req, code, cohort).await.or_fail(FAILED)? else {
            return refuse(404, "invalid_join_code");
        };
        let offer = &found.offer;
        let before = found.row.as_ref().map(Enrollment::relation);
        if before.as_ref().is_some_and(|row| row.status == REVOKED) {
            return refuse(403, "enrollment_revoked");
        }
        let now = Date::now();
        let trusted = before.as_ref().is_some_and(Relation::is_trusted);
        let preview = Preview::new(user, offer, before.as_ref());
        if let Some(row) = found.row.as_ref().filter(|_| trusted && !preview.asks()) {
            if found.invited {
                close_invites(db, user, &offer.id, now)
                    .await
                    .or_fail(FAILED)?;
            }
            return Ok(Reply::ok(&Confirmed {
                enrolled: true,
                changed: false,
                cohortName: &offer.name,
                enrollment: row,
                preview,
            }));
        }
        if version.is_empty() {
            return refuse(400, "preview_required");
        }
        if version != preview.version() {
            return refuse(409, "preview_changed");
        }
        // The moment of an earlier consent stays, and with it how it came about.
        let earlier = before.as_ref().filter(|row| row.acceptedAt.is_some());
        let change = Change {
            user,
            cohort: &offer.id,
            before: before.as_ref(),
            source: earlier.map_or("join_code", |row| row.source.as_str()),
            acceptedAt: earlier.and_then(|row| row.acceptedAt).unwrap_or(now),
            keepsStatus: trusted,
            kept: before.as_ref().and_then(|row| row.snapshot.as_ref()),
            tracks: &offer.trackIds,
            invites: Invites::Close,
            now,
        };
        match change.save(db).await {
            Ok(Saved::Yes(row)) => {
                let after = row.relation();
                return Ok(Reply::ok(&Confirmed {
                    enrolled: true,
                    changed: true,
                    cohortName: &offer.name,
                    enrollment: &row,
                    preview: Preview::new(user, offer, Some(&after)),
                }));
            }
            Ok(Saved::Raced | Saved::InviteGone) => {}
            Err(sqlx::Error::Database(e)) if e.is_unique_violation() => {}
            Err(cause) => return Err(cause).or_fail(FAILED),
        }
    }
    too_busy()
}

/// Exactly once: by the account the invitation is for, while it is open. The
/// same account may repeat it. For everyone else it does not exist.
pub async fn accept_invitation(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "InvitationAccepted"))]
    struct Accepted {
        accepted: bool,
        alreadyAccepted: bool,
        cohortId: String,
    }
    let user = req.user()?;
    let (db, invite) = (&req.app.db, req.params.get("id"));
    for _ in 0..ATTEMPTS {
        // An address that is also the parent's is the parent's (#872).
        let found = sqlx::query!(
            r#"SELECT i."cohortId", i.status, i."expiresAt" AS "expiresAt: Date",
                      i."acceptedById" = me.id AS "mine?", COALESCE(c."trackIds", '{}') AS "trackIds!",
                      e.status AS "enrolled?", e.source AS "source?",
                      e."acceptedAt" AS "since?: Date", e."trackBoundaries"::text AS "snapshot?: Json"
               FROM "User" me
               JOIN "PathwayInvite" i ON i.email = lower(me.email)
               JOIN "PathwayCohort" c ON c.id = i."cohortId"
               LEFT JOIN "PathwayEnrollment" e ON e."userId" = me.id AND e."cohortId" = c.id
               WHERE me.id = $1 AND ($4 OR (me.role = $2 AND me."sessionVersion" = $3)) AND i.id = $5
                 AND (me."homeAccessEnabled" AND me."managedByParent"
                      AND lower(me."parentEmail") = lower(me.email)) IS NOT TRUE"#,
            user.id,
            user.role.as_str(),
            user.version,
            req.session.is_settled(),
            js::storable(invite)
        )
        .fetch_optional(db);
        let found = req.proven(found).await;
        let Some(found) = found? else {
            return no_invite(&req, invite).await;
        };
        let accepted = |already, cohortId| {
            Ok(Reply::ok(&Accepted {
                accepted: true,
                alreadyAccepted: already,
                cohortId,
            }))
        };
        if found.status == "accepted" && found.mine == Some(true) {
            return accepted(true, found.cohortId);
        }
        if found.status != "pending" {
            return refuse(404, NO_INVITE);
        }
        let now = Date::now();
        if found.expiresAt <= now {
            return refuse(410, "invite_expired");
        }
        let before = found.enrolled.map(|status| Relation {
            status,
            source: found.source.unwrap_or_default(),
            acceptedAt: found.since,
            snapshot: found.snapshot.map(|text| text.value()),
        });
        // Whoever was removed, or never consented, starts to share now.
        let still = before.as_ref().filter(|row| row.status != REVOKED);
        let still = still.and_then(|row| Some((row.acceptedAt?, row.snapshot.as_ref())));
        let change = Change {
            user: &user.id,
            cohort: &found.cohortId,
            before: before.as_ref(),
            source: "facilitator_invite",
            acceptedAt: still.map_or(now, |(since, _)| since),
            keepsStatus: false,
            kept: still.and_then(|(_, snapshot)| snapshot),
            tracks: &found.trackIds,
            invites: Invites::Accept(invite),
            now,
        };
        match change.save(db).await.or_fail(FAILED)? {
            Saved::Yes(_) => return accepted(false, found.cohortId),
            Saved::InviteGone => return refuse(409, "invite_not_pending"),
            Saved::Raced => {}
        }
    }
    too_busy()
}

pub async fn decline_invitation(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "InvitationDeclined"))]
    struct Declined {
        declined: bool,
    }
    let (user, invite) = (req.user()?, req.params.get("id"));
    let declined = sqlx::query_scalar!(
        r#"UPDATE "PathwayInvite" i SET status = 'declined', "declinedAt" = $6
           FROM "User" me
           WHERE me.id = $1 AND ($4 OR (me.role = $2 AND me."sessionVersion" = $3))
             AND i.id = $5 AND i.email = lower(me.email) AND i.status = 'pending'
             AND (me."homeAccessEnabled" AND me."managedByParent"
                  AND lower(me."parentEmail") = lower(me.email)) IS NOT TRUE
           RETURNING 1 AS "one!""#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled(),
        js::storable(invite),
        Date::now().0
    );
    match req.proven(declined.fetch_optional(&req.app.db)).await? {
        Some(_) => Ok(Reply::ok(&Declined { declined: true })),
        None => no_invite(&req, invite).await,
    }
}

/// There is no such invitation to the caller. With an id that Postgres refuses to look for that is an
/// error, but only for somebody who has an address to be invited at.
async fn no_invite<T>(req: &Req, invite: &str) -> Answer<T> {
    if js::is_storable(invite) {
        return refuse(404, NO_INVITE);
    }
    let reachable = sqlx::query_scalar!(
        r#"SELECT me.email <> '' AND (me."homeAccessEnabled" AND me."managedByParent"
                  AND lower(me."parentEmail") = lower(me.email)) IS NOT TRUE AS "reachable"
           FROM "User" me WHERE me.id = $1"#,
        req.user()?.id
    );
    match reachable.fetch_optional(&req.app.db).await? {
        Some(Some(true)) => Err(Stop::Unexpected("no id has a zero in it".to_owned())),
        _ => refuse(404, NO_INVITE),
    }
}
