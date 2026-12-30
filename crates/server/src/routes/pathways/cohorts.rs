//! A facilitator's cohorts and the learners in them.

use axum::http::header;
use serde::Serialize;

use crate::db::{Date, Json};
use crate::http::reply::{Answer, Reply, Typed, refuse};
use crate::http::route::Req;
use crate::js;
use crate::services::pathways_access::{
    COMPLETED, Cohort, Mark, NO_COHORT, Scope, Visible, Which, average_score, has_boundary,
    last_active,
};
use crate::services::spreadsheet_csv::push_cell;

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "Cohort"))]
pub struct CohortRow {
    pub id: String,
    pub name: String,
    pub band: String,
    pub sitePartner: Option<String>,
    pub facilitatorId: String,
    pub startDate: Option<Date>,
    pub endDate: Option<Date>,
    pub trackIds: Vec<String>,
    pub joinCode: String,
    pub description: Option<String>,
    pub maxEnrollment: Option<i32>,
    pub status: String,
    pub notes: Option<Json>,
    pub createdAt: Date,
    pub updatedAt: Date,
}

pub async fn list(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "CohortCounts"))]
    struct Count {
        enrollments: i64,
    }
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "ListedCohort"))]
    struct Listed {
        #[serde(flatten)]
        cohort: CohortRow,
        _count: Count,
    }
    let user = req.user()?;
    let rows = sqlx::query!(
        r#"SELECT c.id, name, band, "sitePartner", "facilitatorId",
                  "startDate" AS "startDate: Date", "endDate" AS "endDate: Date",
                  COALESCE("trackIds", '{}') AS "trackIds!", "joinCode", description,
                  "maxEnrollment", status, notes::text AS "notes: Json",
                  c."createdAt" AS "createdAt: Date", "updatedAt" AS "updatedAt: Date",
                  (SELECT count(*) FROM "PathwayEnrollment" e
                   WHERE e."cohortId" = c.id AND e.status IN ('active', 'completed')
                     AND e."acceptedAt" IS NOT NULL) AS "enrollments!"
           FROM "PathwayCohort" c WHERE "facilitatorId" = $1 AND ($4 OR EXISTS (
             SELECT 1 FROM "User" WHERE id = $1 AND role = $2 AND "sessionVersion" = $3))
           ORDER BY c."createdAt" DESC"#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled()
    )
    .fetch_all(&req.app.db);
    let cohorts = req.proven(rows).await?.into_iter().map(|row| Listed {
        cohort: CohortRow {
            id: row.id,
            name: row.name,
            band: row.band,
            sitePartner: row.sitePartner,
            facilitatorId: row.facilitatorId,
            startDate: row.startDate,
            endDate: row.endDate,
            trackIds: row.trackIds,
            joinCode: row.joinCode,
            description: row.description,
            maxEnrollment: row.maxEnrollment,
            status: row.status,
            notes: row.notes,
            createdAt: row.createdAt,
            updatedAt: row.updatedAt,
        },
        _count: Count {
            enrollments: row.enrollments,
        },
    });
    Ok(Reply::ok(&cohorts.collect::<Vec<_>>()))
}

/// Learners are named only where they share something. Everyone else in the
/// cohort is a number, and an invitation shows the address that was typed.
pub async fn detail(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "CohortLearner"))]
    struct Profile {
        id: String,
        name: Option<String>,
        email: Option<String>,
        ageBand: Option<String>,
    }
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "CohortEnrollment"))]
    struct Enrolled {
        id: String,
        userId: String,
        cohortId: String,
        enrolledAt: Date,
        status: String,
        source: String,
        acceptedAt: Date,
        revokedAt: Option<Date>,
        invitedById: Option<String>,
        trackBoundaries: Option<Json>,
        user: Profile,
    }
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "PendingInvite"))]
    struct Invite {
        id: String,
        email: String,
        status: String,
        expiresAt: Date,
        createdAt: Date,
    }
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "CohortDetail"))]
    struct Detail {
        #[serde(flatten)]
        cohort: CohortRow,
        enrollments: Vec<Enrolled>,
        pendingInvites: Vec<Invite>,
        unconfirmedLegacyCount: u32,
    }
    let me = req.user()?;
    // One statement, because the page is opened all day: the cohort in the first
    // row, and beside it the enrollments and the invitations, each in its order.
    // It joins the caller's account: a row is also the word that the session is
    // live, and without one the pipeline asks.
    let rows = sqlx::query!(
        r#"WITH mine AS MATERIALIZED (
             SELECT c.* FROM "PathwayCohort" c JOIN "User" me ON me.id = c."facilitatorId"
             WHERE c.id = $1 AND me.id = $2
               AND ($5 OR (me.role = $3 AND me."sessionVersion" = $4))
           ), enrolled AS (
             SELECT e.*, u.name, u.email, u."ageBand"
             FROM (SELECT *, row_number() OVER () AS n FROM "PathwayEnrollment"
                   WHERE "cohortId" = $1 AND status IN ('active', 'completed')) e
             LEFT JOIN "User" u ON u.id = e."userId" AND e."acceptedAt" IS NOT NULL
           ), invited AS (
             SELECT *, row_number() OVER () AS n
             FROM (SELECT * FROM "PathwayInvite"
                   WHERE "cohortId" = $1 AND status IN ('pending', 'declined')
                   ORDER BY "createdAt" DESC) i
           )
           SELECT c.id AS "id?", c.name AS "name?", c.band AS "band?", c."sitePartner",
                  c."facilitatorId" AS "facilitatorId?", c."startDate" AS "startDate: Date",
                  c."endDate" AS "endDate: Date", c."trackIds" AS "trackIds?",
                  c."joinCode" AS "joinCode?", c.description, c."maxEnrollment",
                  c.status AS "status?", c.notes::text AS "notes: Json",
                  c."createdAt" AS "createdAt?: Date", c."updatedAt" AS "updatedAt?: Date",
                  l.*
           FROM mine
           LEFT JOIN (
             SELECT COALESCE(e.n, i.n) AS n,
                    e.id AS "enrollment?", e."userId" AS "userId?",
                    e."enrolledAt" AS "enrolledAt?: Date", e.status AS "enrolled?",
                    e.source AS "source?", e."acceptedAt" AS "acceptedAt?: Date",
                    e."revokedAt" AS "revokedAt?: Date", e."invitedById" AS "invitedById?",
                    e."trackBoundaries"::text AS "trackBoundaries?: Json", e.name AS "learner?",
                    e.email AS "email?", e."ageBand" AS "ageBand?",
                    i.id AS "invite?", i.email AS "invitee?", i.status AS "invited?",
                    i."expiresAt" AS "expiresAt?: Date", i."createdAt" AS "invitedAt?: Date"
             FROM enrolled e FULL JOIN invited i ON i.n = e.n) l ON true
           LEFT JOIN mine c ON COALESCE(l.n, 1) = 1
           ORDER BY l.n"#,
        req.params.get("id"),
        me.id,
        me.role.as_str(),
        me.version,
        req.session.is_settled()
    )
    .fetch_all(&req.app.db)
    .await?;
    if !rows.is_empty() {
        req.session.settle();
    }
    let now = Date::now();
    let mut detail: Option<Detail> = None;
    for row in rows {
        if let (
            Some(id),
            Some(name),
            Some(band),
            Some(facilitatorId),
            Some(joinCode),
            Some(status),
            Some(createdAt),
            Some(updatedAt),
        ) = (
            row.id,
            row.name,
            row.band,
            row.facilitatorId,
            row.joinCode,
            row.status,
            row.createdAt,
            row.updatedAt,
        ) {
            detail = Some(Detail {
                cohort: CohortRow {
                    id,
                    name,
                    band,
                    sitePartner: row.sitePartner,
                    facilitatorId,
                    startDate: row.startDate,
                    endDate: row.endDate,
                    trackIds: row.trackIds.unwrap_or_default(),
                    joinCode,
                    description: row.description,
                    maxEnrollment: row.maxEnrollment,
                    status,
                    notes: row.notes,
                    createdAt,
                    updatedAt,
                },
                enrollments: Vec::new(),
                pendingInvites: Vec::new(),
                unconfirmedLegacyCount: 0,
            });
        }
        let Some(detail) = detail.as_mut() else {
            continue;
        };
        if let (Some(id), Some(email), Some(status), Some(expiresAt), Some(createdAt)) = (
            row.invite,
            row.invitee,
            row.invited,
            row.expiresAt,
            row.invitedAt,
        ) {
            let expired = status == "pending" && expiresAt <= now;
            detail.pendingInvites.push(Invite {
                id,
                email,
                status: if expired {
                    "expired".to_owned()
                } else {
                    status
                },
                expiresAt,
                createdAt,
            });
        }
        let (Some(id), Some(userId), Some(enrolledAt), Some(status), Some(source)) = (
            row.enrollment,
            row.userId,
            row.enrolledAt,
            row.enrolled,
            row.source,
        ) else {
            continue;
        };
        let snapshot = row.trackBoundaries;
        let shares = has_boundary(&detail.cohort.trackIds, snapshot.as_ref());
        let Some(acceptedAt) = row.acceptedAt.filter(|_| shares) else {
            detail.unconfirmedLegacyCount += 1;
            continue;
        };
        detail.enrollments.push(Enrolled {
            id,
            user: Profile {
                id: userId.clone(),
                name: row.learner,
                email: row.email,
                ageBand: row.ageBand,
            },
            userId,
            cohortId: detail.cohort.id.clone(),
            enrolledAt,
            status,
            source,
            acceptedAt,
            revokedAt: row.revokedAt,
            invitedById: row.invitedById,
            trackBoundaries: snapshot,
        });
    }
    match detail {
        Some(detail) => Ok(Reply::ok(&detail)),
        None => refuse(404, NO_COHORT),
    }
}

pub async fn progress(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "LearnerProgress"))]
    struct Learner<'a> {
        id: &'a str,
        name: &'a str,
        ageBand: Option<&'a str>,
        milestones: &'a [Visible],
        completedCount: usize,
        totalModules: usize,
        lastActive: Option<Date>,
        onboardingStatus: &'a str,
    }
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "CohortName"))]
    struct About<'a> {
        id: &'a str,
        name: &'a str,
        band: &'a str,
    }
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "CohortProgress"))]
    struct Progress<'a> {
        cohort: About<'a>,
        enrolledCount: usize,
        learners: Vec<Learner<'a>>,
    }
    let scope = Scope::of_cohort_with_onboarding(&req).await?;
    let visible = scope.milestones(&req.app.db, Which::All).await?;
    let learners = scope.enrollments.iter().map(|enrollment| {
        let learner = &scope.learners[enrollment.learner];
        let milestones = &visible[enrollment.learner];
        let all = || milestones.iter().map(|visible| &visible.milestone);
        Learner {
            id: &learner.id,
            name: &learner.name,
            ageBand: learner.ageBand.as_deref(),
            milestones,
            completedCount: all().filter(|m| m.status == COMPLETED).count(),
            totalModules: milestones.len(),
            lastActive: last_active(all().map(|m| (m.completedAt, m.updatedAt))),
            onboardingStatus: enrollment.onboarding.as_deref().unwrap_or("not_started"),
        }
    });
    let cohort = &scope.cohorts[0];
    Ok(Reply::ok(&Progress {
        cohort: About {
            id: &cohort.id,
            name: &cohort.name,
            band: &cohort.band,
        },
        enrolledCount: scope.enrollments.len(),
        learners: learners.collect(),
    }))
}

fn completed(marks: &[Mark]) -> impl Iterator<Item = &Mark> {
    marks.iter().filter(|mark| mark.status == COMPLETED)
}

fn active_at(marks: &[Mark]) -> Option<Date> {
    last_active(marks.iter().map(|mark| (mark.completedAt, mark.updatedAt)))
}

/// `name.replace(/[^a-zA-Z0-9]/g, "_")`, which sees UTF-16 code units.
fn file_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else {
            out.extend(std::iter::repeat_n('_', c.len_utf16()));
        }
    }
    out
}

pub async fn export(req: Req) -> Answer {
    const TITLES: [&str; 7] = [
        "Name",
        "Email",
        "Band",
        "Modules Completed",
        "Avg Score",
        "Last Active",
        "Enrollment Status",
    ];
    const DATE_LEN: usize = "2026-01-02".len();
    let (scope, marks) = Scope::with_marks(&req, Some(req.params.get("id"))).await?;
    let mut csv = String::new();
    let mut line = |cells: [&str; TITLES.len()]| {
        if !csv.is_empty() {
            csv.push_str("\r\n");
        }
        for (i, cell) in cells.into_iter().enumerate() {
            if i > 0 {
                csv.push(',');
            }
            push_cell(&mut csv, cell);
        }
    };
    line(TITLES);
    for enrollment in &scope.enrollments {
        let learner = &scope.learners[enrollment.learner];
        let marks = &marks[enrollment.learner];
        let average = average_score(completed(marks).map(|mark| mark.score));
        let active = active_at(marks).map(Date::iso).unwrap_or_default();
        line([
            &learner.name,
            learner.email.as_deref().unwrap_or_default(),
            learner.ageBand.as_deref().unwrap_or_default(),
            &completed(marks).count().to_string(),
            &average.map(js::number_to_string).unwrap_or_default(),
            active.get(..DATE_LEN).unwrap_or_default(),
            &enrollment.status,
        ]);
    }
    let name = file_name(&scope.cohorts[0].name);
    let attachment = format!("attachment; filename=\"{name}_roster.csv\"");
    Ok(Reply::text(200, Some("text/csv; charset=utf-8"), csv)
        .header(header::CONTENT_DISPOSITION, &attachment))
}

/// A cohort as lists beside it name it.
#[derive(Clone, Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct CohortRef {
    id: String,
    name: String,
    status: String,
}

impl From<&Cohort> for CohortRef {
    fn from(cohort: &Cohort) -> Self {
        Self {
            id: cohort.id.clone(),
            name: cohort.name.clone(),
            status: cohort.status.clone(),
        }
    }
}

pub async fn learners(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "ListedLearner"))]
    struct Learner<'a> {
        id: &'a str,
        name: &'a str,
        email: Option<&'a str>,
        ageBand: Option<&'a str>,
        cohorts: Vec<CohortRef>,
        completedCount: usize,
        totalModules: usize,
        lastActive: Option<Date>,
        status: &'static str,
    }
    let (scope, marks) = Scope::with_marks(&req, None).await?;
    let mut learners: Vec<Learner<'_>> = scope
        .learners
        .iter()
        .zip(&marks)
        .map(|(learner, marks)| Learner {
            id: &learner.id,
            name: &learner.name,
            email: learner.email.as_deref(),
            ageBand: learner.ageBand.as_deref(),
            cohorts: Vec::new(),
            completedCount: completed(marks).count(),
            totalModules: marks.len(),
            lastActive: active_at(marks),
            // Trusted is active or completed, and active in any cohort wins.
            status: COMPLETED,
        })
        .collect();
    for enrollment in &scope.enrollments {
        let learner = &mut learners[enrollment.learner];
        learner
            .cohorts
            .push((&scope.cohorts[enrollment.cohort]).into());
        if enrollment.status == "active" {
            learner.status = "active";
        }
    }
    Ok(Reply::ok(&learners))
}

pub async fn learner(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "LearnerProfile"))]
    struct Profile<'a> {
        id: &'a str,
        name: &'a str,
        email: Option<&'a str>,
        ageBand: Option<&'a str>,
    }
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "LearnerEnrollment"))]
    struct Enrolled<'a> {
        id: &'a str,
        userId: &'a str,
        cohortId: &'a str,
        status: &'a str,
        enrolledAt: Date,
        acceptedAt: Date,
        source: &'a str,
        cohort: CohortRef,
    }
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "LearnerDetail"))]
    struct Detail<'a> {
        user: Profile<'a>,
        enrollments: Vec<Enrolled<'a>>,
        milestones: Vec<Visible>,
    }
    let scope = Scope::of_facilitator(&req).await?;
    let found = scope.find(req.params.get("userId"))?;
    let learner = &scope.learners[found];
    let mut milestones = scope
        .milestones(&req.app.db, Which::Of(&learner.id))
        .await?;
    let theirs = scope.enrollments.iter().filter(|e| e.learner == found);
    let enrollments = theirs.map(|enrollment| {
        let cohort = &scope.cohorts[enrollment.cohort];
        Enrolled {
            id: &enrollment.id,
            userId: &learner.id,
            cohortId: &cohort.id,
            status: &enrollment.status,
            enrolledAt: enrollment.enrolledAt,
            acceptedAt: enrollment.acceptedAt,
            source: &enrollment.source,
            cohort: cohort.into(),
        }
    });
    Ok(Reply::ok(&Detail {
        user: Profile {
            id: &learner.id,
            name: &learner.name,
            email: learner.email.as_deref(),
            ageBand: learner.ageBand.as_deref(),
        },
        enrollments: enrollments.collect(),
        milestones: milestones.swap_remove(found),
    }))
}

#[cfg(test)]
mod tests {
    use super::file_name;

    #[test]
    fn a_file_is_named_after_its_cohort() {
        assert_eq!(file_name("Main «Spring» 2026!"), "Main__Spring__2026_");
        assert_eq!(file_name("🦊é\"\r\n"), "______");
    }
}
