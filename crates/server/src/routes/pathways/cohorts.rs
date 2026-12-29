//! A facilitator's cohorts and the learners in them.

use axum::http::header;
use serde::Serialize;

use crate::db::{Date, Json};
use crate::http::reply::{Answer, Reply, refuse};
use crate::http::route::Req;
use crate::js;
use crate::services::pathways_access::{
    COMPLETED, Cohort, Mark, NO_COHORT, Scope, Visible, Which, average_score, has_boundary,
    last_active,
};
use crate::services::spreadsheet_csv::push_cell;

#[derive(Serialize)]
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

pub async fn list(req: Req) -> Answer {
    #[derive(Serialize)]
    struct Count {
        enrollments: i64,
    }
    #[derive(Serialize)]
    struct Listed {
        #[serde(flatten)]
        cohort: CohortRow,
        _count: Count,
    }
    let rows = sqlx::query!(
        r#"SELECT c.id, name, band, "sitePartner", "facilitatorId",
                  "startDate" AS "startDate: Date", "endDate" AS "endDate: Date",
                  COALESCE("trackIds", '{}') AS "trackIds!", "joinCode", description,
                  "maxEnrollment", status, notes::text AS "notes: Json",
                  c."createdAt" AS "createdAt: Date", "updatedAt" AS "updatedAt: Date",
                  (SELECT count(*) FROM "PathwayEnrollment" e
                   WHERE e."cohortId" = c.id AND e.status IN ('active', 'completed')
                     AND e."acceptedAt" IS NOT NULL) AS "enrollments!"
           FROM "PathwayCohort" c WHERE "facilitatorId" = $1 ORDER BY c."createdAt" DESC"#,
        req.user()?.id
    )
    .fetch_all(&req.app.db);
    let cohorts = req.read(rows).await?.into_iter().map(|row| Listed {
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
pub async fn detail(req: Req) -> Answer {
    #[derive(Serialize)]
    struct Profile {
        id: String,
        name: Option<String>,
        email: Option<String>,
        ageBand: Option<String>,
    }
    #[derive(Serialize)]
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
    struct Invite {
        id: String,
        email: String,
        status: String,
        expiresAt: Date,
        createdAt: Date,
    }
    #[derive(Serialize)]
    struct Detail {
        #[serde(flatten)]
        cohort: CohortRow,
        enrollments: Vec<Enrolled>,
        pendingInvites: Vec<Invite>,
        unconfirmedLegacyCount: u32,
    }
    let (db, id, me) = (&req.app.db, req.params.get("id"), &req.user()?.id);
    // Notes and the description can be long, so only the first row has them.
    let rows = sqlx::query!(
        r#"SELECT c.id, c.name, c.band, c."sitePartner", c."facilitatorId",
                  c."startDate" AS "startDate: Date", c."endDate" AS "endDate: Date",
                  COALESCE(c."trackIds", '{}') AS "trackIds!", c."joinCode",
                  CASE WHEN e.n IS NULL OR e.n = 1 THEN c.description END AS description,
                  c."maxEnrollment", c.status,
                  CASE WHEN e.n IS NULL OR e.n = 1 THEN c.notes::text END AS "notes: Json",
                  c."createdAt" AS "createdAt: Date", c."updatedAt" AS "updatedAt: Date",
                  e.id AS "enrollment?", e."userId" AS "userId?", e."enrolledAt" AS "enrolledAt?: Date",
                  e.status AS "enrolled?", e.source AS "source?", e."acceptedAt" AS "acceptedAt?: Date",
                  e."revokedAt" AS "revokedAt?: Date", e."invitedById" AS "invitedById?",
                  e."trackBoundaries"::text AS "trackBoundaries?: Json",
                  u.name AS "learner?", u.email AS "email?", u."ageBand" AS "ageBand?"
           FROM "PathwayCohort" c
           LEFT JOIN LATERAL (
             SELECT *, row_number() OVER () AS n FROM "PathwayEnrollment"
             WHERE "cohortId" = $1 AND status IN ('active', 'completed') OFFSET 0) e ON true
           LEFT JOIN LATERAL (
             SELECT name, email, "ageBand" FROM "User"
             WHERE id = e."userId" AND e."acceptedAt" IS NOT NULL OFFSET 0) u ON true
           WHERE c.id = $1 AND c."facilitatorId" = $2"#,
        id,
        me
    )
    .fetch_all(db);
    let invites = sqlx::query_as!(
        Invite,
        r#"SELECT id, email, status, "expiresAt" AS "expiresAt: Date",
                  "createdAt" AS "createdAt: Date"
           FROM "PathwayInvite"
           WHERE "cohortId" = $1 AND status IN ('pending', 'declined')
             AND EXISTS(SELECT 1 FROM "PathwayCohort" WHERE id = $1 AND "facilitatorId" = $2)
           ORDER BY "createdAt" DESC"#,
        id,
        me
    )
    .fetch_all(db);
    let both = async { tokio::try_join!(rows, invites) };
    let (rows, mut invites) = req.read(both).await?;
    let now = Date::now();
    for invite in &mut invites {
        if invite.status == "pending" && invite.expiresAt <= now {
            "expired".clone_into(&mut invite.status);
        }
    }
    let mut detail: Option<Detail> = None;
    for row in rows {
        let detail = detail.get_or_insert_with(|| Detail {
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
            enrollments: Vec::new(),
            pendingInvites: std::mem::take(&mut invites),
            unconfirmedLegacyCount: 0,
        });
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

pub async fn progress(req: Req) -> Answer {
    #[derive(Serialize)]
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
    struct About<'a> {
        id: &'a str,
        name: &'a str,
        band: &'a str,
    }
    #[derive(Serialize)]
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
    let scope = Scope::of_cohort(&req).await?;
    let marks = scope.marks(&req.app.db).await?;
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

pub async fn learners(req: Req) -> Answer {
    #[derive(Serialize)]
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
    let scope = Scope::of_facilitator(&req).await?;
    let marks = scope.marks(&req.app.db).await?;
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

pub async fn learner(req: Req) -> Answer {
    #[derive(Serialize)]
    struct Profile<'a> {
        id: &'a str,
        name: &'a str,
        email: Option<&'a str>,
        ageBand: Option<&'a str>,
    }
    #[derive(Serialize)]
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
