//! A learner's own pages. They see their work whole: consent only bounds what a
//! facilitator sees.

use std::fmt::Display;
use std::future::Future;
use std::time::Duration;

use serde::Serialize;

use crate::db::{Date, Json};
use crate::http::reply::{Answer, OrFail, Reply, refuse};
use crate::http::route::Req;
use crate::js::{self, Table};
use crate::services::gamification::BADGES;
use crate::services::pathways_access::{Consent, Milestone, Offer, Preview, Relation};

pub const FAILED: &str = "Internal server error";
/// Node stops waiting for the database here, so a home page renders empty
/// rather than hang behind a locked table.
pub const PATIENCE: Duration = Duration::from_secs(5);

/// The cause goes to the log; the page goes out without the data.
pub fn degrade<T, E: Display>(what: &str, read: Result<T, E>) -> Option<T> {
    read.inspect_err(|cause| eprintln!("[pathways/{what}] failed: {cause}"))
        .ok()
}

/// `withTimeout(…)` and the `catch` around it.
pub async fn in_time<T>(
    what: &str,
    read: impl Future<Output = Result<T, sqlx::Error>>,
) -> Option<T> {
    degrade(what, tokio::time::timeout(PATIENCE, read).await).and_then(|read| degrade(what, read))
}

/// For a list whose statement also asks whether the session is live: any row is
/// the word that it is, and without one the pipeline asks.
async fn listed<T>(
    req: &Req,
    list: impl Future<Output = Result<Vec<T>, sqlx::Error>>,
) -> Result<Vec<T>, sqlx::Error> {
    let rows = list.await?;
    if !rows.is_empty() {
        req.session.settle();
    }
    Ok(rows)
}

pub async fn consent_preview(req: Req) -> Answer {
    let given = |name| req.query_str(name).filter(|value| !value.is_empty());
    let (code, cohort) = (given("joinCode"), given("cohortId"));
    let code = code.map(js::trim).filter(|code| !code.is_empty());
    if code.is_none() && cohort.is_none() {
        return refuse(400, "consent_ref_required");
    }
    let user = &req.user()?.id;
    // A code finds any cohort. An id finds only one the learner has a row in,
    // so it reveals nothing.
    let found = sqlx::query!(
        r#"SELECT c.id, c.name, c.band, c."sitePartner", COALESCE(c."trackIds", '{}') AS "trackIds!",
                  f.name AS facilitator, e.status AS "status?", e.source AS "source?",
                  e."acceptedAt" AS "acceptedAt?: Date", e."trackBoundaries"::text AS "snapshot?: Json"
           FROM "PathwayCohort" c
           JOIN "User" f ON f.id = c."facilitatorId"
           LEFT JOIN "PathwayEnrollment" e ON e."cohortId" = c.id AND e."userId" = $1
           WHERE c.id = COALESCE(
             (SELECT id FROM "PathwayCohort" WHERE "joinCode" ILIKE $2 LIMIT 1),
             (SELECT "cohortId" FROM "PathwayEnrollment" WHERE "userId" = $1 AND "cohortId" = $3))"#,
        user,
        code.map(str::to_uppercase),
        cohort.filter(|_| code.is_none())
    )
    .fetch_optional(&req.app.db)
    .await
    .or_fail(FAILED)?;
    let Some(found) = found else {
        return refuse(404, "invalid_join_code");
    };
    let row = found.status.map(|status| Relation {
        status,
        source: found.source.unwrap_or_default(),
        acceptedAt: found.acceptedAt,
        snapshot: found.snapshot.map(|text| text.value()),
    });
    let offer = Offer {
        id: found.id,
        name: found.name,
        band: found.band,
        sitePartner: found.sitePartner,
        trackIds: found.trackIds,
        facilitator: found.facilitator,
    };
    Ok(Reply::ok(&Preview::new(user, &offer, row.as_ref())))
}

pub async fn list_invitations(req: Req) -> Answer {
    #[derive(Serialize)]
    struct Invitation {
        id: String,
        cohortId: String,
        cohortName: String,
        band: String,
        sitePartner: Option<String>,
        trackIds: Vec<String>,
        facilitatorName: String,
        invitedAt: Date,
        expiresAt: Date,
    }
    #[derive(Serialize)]
    struct Invitations {
        invitations: Vec<Invitation>,
    }
    // A child's account that signs in with a parent's address matches nothing:
    // what was sent to the parent is not the child's to see (#872).
    let invitations = sqlx::query_as!(
        Invitation,
        r#"SELECT i.id, c.id AS "cohortId!", c.name AS "cohortName!", c.band AS "band!",
                  c."sitePartner", COALESCE(c."trackIds", '{}') AS "trackIds!",
                  f.name AS "facilitatorName!", i."createdAt" AS "invitedAt: Date",
                  i."expiresAt" AS "expiresAt: Date"
           FROM "PathwayInvite" i
           LEFT JOIN LATERAL (SELECT * FROM "PathwayCohort" WHERE id = i."cohortId" OFFSET 0) c ON true
           LEFT JOIN LATERAL (SELECT name FROM "User" WHERE id = c."facilitatorId" OFFSET 0) f ON true
           WHERE i.email = (
               SELECT lower(email) FROM "User"
               WHERE id = $1 AND ("homeAccessEnabled" AND "managedByParent"
                                  AND lower("parentEmail") = lower(email)) IS NOT TRUE)
             AND i.status = 'pending' AND i."expiresAt" > $2
           ORDER BY i."createdAt" DESC"#,
        req.user()?.id,
        Date::now().0
    )
    .fetch_all(&req.app.db);
    let invitations = req.beside_session(invitations).await?.or_fail(FAILED)?;
    Ok(Reply::ok(&Invitations { invitations }))
}

pub async fn home(req: Req) -> Answer {
    /// The home page shows this many milestones as recent.
    const RECENT: usize = 5;
    #[derive(Serialize)]
    struct Me {
        name: String,
        ageBand: Option<String>,
        userType: String,
    }
    #[derive(Serialize)]
    struct Enrolled {
        cohortId: String,
        cohortName: String,
        band: String,
        trackIds: Vec<String>,
        sitePartner: Option<String>,
        consent: Consent,
    }
    #[derive(Default, Serialize)]
    struct Home<'a> {
        user: Option<Me>,
        enrollments: Vec<Enrolled>,
        milestones: &'a [Milestone],
        recentActivity: &'a [Milestone],
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        degraded: bool,
    }
    let (db, user) = (&req.app.db, req.user()?);
    let rows = sqlx::query!(
        r#"SELECT u.name, u."ageBand", u."userType", c.id AS "cohort?", c.name AS "cohortName?",
                  c.band AS "band?", c."sitePartner" AS "sitePartner?",
                  COALESCE(c."trackIds", '{}') AS "trackIds!", e.status AS "status?",
                  e.source AS "source?", e."acceptedAt" AS "acceptedAt?: Date",
                  e."trackBoundaries"::text AS "snapshot?: Json"
           FROM "User" u
           LEFT JOIN LATERAL (
             SELECT * FROM "PathwayEnrollment"
             WHERE "userId" = $1 AND status = 'active' OFFSET 0) e ON true
           LEFT JOIN LATERAL (
             SELECT * FROM "PathwayCohort" WHERE id = e."cohortId" OFFSET 0) c ON true
           WHERE u.id = $1 AND ($4 OR (u.role = $2 AND u."sessionVersion" = $3))"#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled()
    )
    .fetch_all(db);
    let milestones = sqlx::query_as!(
        Milestone,
        r#"SELECT id, "userId", "trackSlug", "moduleSlug", status, score,
                  "completedAt" AS "completedAt: Date", artifacts::text AS "artifacts: Json",
                  "createdAt" AS "createdAt?: Date", "updatedAt" AS "updatedAt: Date",
                  "hookCompleted", "readingCompleted", "lessonCompleted", "practiceCompleted",
                  "homeworkSubmitted", "homeworkResponse", "quizCompleted", "quizScore",
                  "timeSpentMinutes" AS "timeSpentMinutes?"
           FROM "PathwayMilestone" WHERE "userId" = $1
           ORDER BY "PathwayMilestone"."createdAt" DESC"#,
        user.id
    )
    .fetch_all(db);
    let both = async { tokio::try_join!(listed(&req, rows), milestones) };
    let Some((rows, milestones)) = in_time("student/home", both).await else {
        return Ok(Reply::ok(&Home {
            degraded: true,
            ..Home::default()
        }));
    };
    let mut home = Home {
        milestones: &milestones,
        recentActivity: &milestones[..milestones.len().min(RECENT)],
        ..Home::default()
    };
    for row in rows {
        if let (Some(cohortId), Some(cohortName), Some(band), Some(status)) =
            (row.cohort, row.cohortName, row.band, row.status)
        {
            let relation = Relation {
                status,
                source: row.source.unwrap_or_default(),
                acceptedAt: row.acceptedAt,
                snapshot: row.snapshot.map(|text| text.value()),
            };
            home.enrollments.push(Enrolled {
                cohortId,
                cohortName,
                band,
                consent: relation.summary(&row.trackIds),
                trackIds: row.trackIds,
                sitePartner: row.sitePartner,
            });
        }
        home.user = Some(Me {
            name: row.name,
            ageBand: row.ageBand,
            userType: row.userType,
        });
    }
    Ok(Reply::ok(&home))
}

pub async fn milestones(req: Req) -> Answer {
    let user = req.user()?;
    let milestones = sqlx::query_as!(
        Milestone,
        r#"SELECT id, "userId", "trackSlug", "moduleSlug", status, score,
                  "completedAt" AS "completedAt: Date", artifacts::text AS "artifacts: Json",
                  "createdAt" AS "createdAt?: Date", "updatedAt" AS "updatedAt: Date",
                  "hookCompleted", "readingCompleted", "lessonCompleted", "practiceCompleted",
                  "homeworkSubmitted", "homeworkResponse", "quizCompleted", "quizScore",
                  "timeSpentMinutes" AS "timeSpentMinutes?"
           FROM "PathwayMilestone"
           WHERE "userId" = $1 AND EXISTS (SELECT 1 FROM "User" WHERE id = $1 AND ($4 OR (role = $2 AND "sessionVersion" = $3)))"#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled()
    )
    .fetch_all(&req.app.db);
    Ok(Reply::ok(&listed(&req, milestones).await?))
}

pub async fn labs(req: Req) -> Answer {
    const LATEST: i64 = 50;
    #[derive(Serialize)]
    struct Attempt {
        id: String,
        userId: String,
        labSlug: String,
        mode: Option<String>,
        score: i32,
        hintsUsed: i32,
        output: Option<Json>,
        completedAt: Date,
        createdAt: Date,
    }
    let user = req.user()?;
    let attempts = sqlx::query_as!(
        Attempt,
        r#"SELECT id, "userId", "labSlug", mode, score, "hintsUsed", output::text AS "output: Json",
                  "completedAt" AS "completedAt: Date", "createdAt" AS "createdAt: Date"
           FROM "PathwayLabAttempt"
           WHERE "userId" = $1 AND EXISTS (SELECT 1 FROM "User" WHERE id = $1 AND ($5 OR (role = $3 AND "sessionVersion" = $4)))
           ORDER BY "PathwayLabAttempt"."completedAt" DESC LIMIT $2"#,
        user.id,
        LATEST,
        user.role.as_str(),
        user.version,
        req.session.is_settled()
    )
    .fetch_all(&req.app.db);
    Ok(Reply::ok(&listed(&req, attempts).await?))
}

/// The whole catalog; without the database, all of it still to be earned.
pub async fn badges(req: Req) -> Answer {
    #[derive(Serialize)]
    struct Listed {
        slug: &'static str,
        name: &'static str,
        description: &'static str,
        icon: &'static str,
        xp: i32,
        earnedAt: Option<Date>,
    }
    // Joined to the account, so that one statement also confirms the session.
    let user = req.user()?;
    let earned = sqlx::query!(
        r#"SELECT b.slug AS "slug?", b."earnedAt" AS "earnedAt?: Date"
           FROM "User" me LEFT JOIN "PathwayBadge" b ON b."userId" = me.id
           WHERE me.id = $1 AND ($4 OR (me.role = $2 AND me."sessionVersion" = $3))"#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled()
    )
    .fetch_all(&req.app.db);
    let earned = in_time("gamification/me/badges", earned).await;
    let earned = earned.unwrap_or_default();
    if !earned.is_empty() {
        req.session.settle();
    }
    let catalog = BADGES.iter().map(|badge| Listed {
        slug: &badge.slug,
        name: &badge.name,
        description: &badge.description,
        icon: &badge.icon,
        xp: badge.xp,
        earnedAt: earned
            .iter()
            .find(|row| row.slug.as_ref() == Some(&badge.slug))
            .and_then(|row| row.earnedAt),
    });
    Ok(Reply::ok(&catalog.collect::<Vec<_>>()))
}

pub async fn events(req: Req) -> Answer {
    const LATEST: i64 = 20;
    #[derive(Serialize)]
    struct Event {
        id: String,
        userId: String,
        amount: i32,
        source: String,
        sourceRefId: Option<String>,
        metadata: Option<Json>,
        createdAt: Date,
    }
    let user = req.user()?;
    // One act stores several at one moment. Their ids count upwards.
    let events = sqlx::query_as!(
        Event,
        r#"SELECT id, "userId", amount, source, "sourceRefId", metadata::text AS "metadata: Json",
                  "createdAt" AS "createdAt: Date"
           FROM "PathwayXpEvent"
           WHERE "userId" = $1 AND EXISTS (SELECT 1 FROM "User" WHERE id = $1 AND ($5 OR (role = $3 AND "sessionVersion" = $4)))
           ORDER BY "PathwayXpEvent"."createdAt" DESC, id DESC LIMIT $2"#,
        user.id,
        LATEST,
        user.role.as_str(),
        user.version,
        req.session.is_settled()
    )
    .fetch_all(&req.app.db);
    let events = in_time("gamification/me/events", listed(&req, events)).await;
    Ok(Reply::ok(&events.unwrap_or_default()))
}

/// Which challenges the learner solved, and the most hints they took on each.
pub async fn challenges(req: Req) -> Answer {
    #[derive(Serialize)]
    struct Solve {
        solvedAt: Date,
        hintsUsed: i32,
    }
    #[derive(Serialize)]
    struct Challenges {
        totalSolved: usize,
        totalAttempts: i64,
        solveMap: Table<Solve>,
        hintsBySlug: Table<i32>,
    }
    // Each list is in the order its rows are stored; hints from the first
    // attempt that used one.
    let rows = sqlx::query!(
        r#"WITH solved AS (
             SELECT "challengeSlug" AS slug, "solvedAt", "hintsUsed", row_number() OVER () AS n
             FROM "PathwayCtfSolve" WHERE "userId" = $1),
           tried AS (
             SELECT slug, count(*) AS attempts, max(hints) AS hints,
                    min(n) FILTER (WHERE hints > 0) AS first
             FROM (SELECT "challengeSlug" AS slug, "hintsUsed" AS hints, row_number() OVER () AS n
                   FROM "PathwayCtfAttempt" WHERE "userId" = $1) a
             GROUP BY slug)
           SELECT COALESCE(s.slug, t.slug) AS "slug!", s."solvedAt" AS "solvedAt?: Date",
                  s."hintsUsed" AS "hintsUsed?", COALESCE(t.attempts, 0) AS "attempts!",
                  t.hints AS "hints?", t.first AS "first?"
           FROM solved s FULL JOIN tried t ON t.slug = s.slug
           ORDER BY s.n"#,
        req.user()?.id
    )
    .fetch_all(&req.app.db);
    let mut rows = req.read(rows).await?;
    let mut out = Challenges {
        totalSolved: 0,
        totalAttempts: rows.iter().map(|row| row.attempts).sum(),
        solveMap: Table::default(),
        hintsBySlug: Table::default(),
    };
    for row in &rows {
        if let (Some(solvedAt), Some(hintsUsed)) = (row.solvedAt, row.hintsUsed) {
            let solve = Solve {
                solvedAt,
                hintsUsed,
            };
            out.solveMap.0.insert(row.slug.clone(), solve);
        }
    }
    out.totalSolved = out.solveMap.0.len();
    rows.sort_by_key(|row| row.first);
    for row in rows {
        if let (Some(_), Some(hints)) = (row.first, row.hints) {
            out.hintsBySlug.0.insert(row.slug, hints);
        }
    }
    Ok(Reply::ok(&out))
}

/// Teams have tables and no pages yet.
pub async fn team(_: Req) -> Answer {
    #[derive(Serialize)]
    struct Mine {
        team: Option<()>,
    }
    Ok(Reply::ok(&Mine { team: None }))
}

pub async fn glossary(req: Req) -> Answer {
    #[derive(Serialize)]
    struct Stats {
        totalViewed: usize,
        viewedSlugs: Vec<String>,
    }
    // `viewedAt` keeps the scan on the rows: an index on the slugs alone would
    // answer sooner and in another order.
    let views = sqlx::query!(
        r#"SELECT "termSlug", "viewedAt" AS "viewedAt: Date"
           FROM "PathwayGlossaryView" WHERE "userId" = $1"#,
        req.user()?.id
    )
    .fetch_all(&req.app.db);
    let views = degrade("glossary/me/stats", req.beside_session(views).await?);
    let views = views.unwrap_or_default();
    Ok(Reply::ok(&Stats {
        totalViewed: views.len(),
        viewedSlugs: views.into_iter().map(|view| view.termSlug).collect(),
    }))
}
