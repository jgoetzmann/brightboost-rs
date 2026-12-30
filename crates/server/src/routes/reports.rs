//! `backend/src/routes/reports.ts` and `services/weeklyClassEvidence.ts`.

use std::collections::HashSet;

use axum::http::header;
use serde::Serialize;

use crate::auth::{self, Role};
use crate::db::{Date, now_ms};
use crate::http::reply::{Answer, OrFail, Reply, Typed, refuse};
use crate::http::route::{Req, Route, get};
use crate::js;
use crate::services::games::declared_key;

const WEEK_MS: i64 = 7 * 24 * 60 * 60 * 1000;

pub fn routes() -> Vec<Route> {
    vec![
        get(
            "/api/teacher/courses/:courseId/weekly-evidence",
            weekly_evidence,
        )
        .auth()
        .role(Role::Teacher)
        .reads(),
        get("/api/teacher/reports/impact", impact)
            .auth()
            .role(Role::Teacher)
            .reads(),
    ]
}

/// What a class did in the last seven days. A receipt dates an actual finish,
/// replays included; a touched `Progress` row alone only proves activity.
async fn weekly_evidence(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "WeeklyEvidence"))]
    struct Evidence {
        windowStart: Date,
        windowEnd: Date,
        rosterSize: i64,
        activeStudents: i64,
        gameCompletions: usize,
        studentsWithGameFinish: usize,
    }
    let end = now_ms();
    let (start, end) = (Date::from_ms(end - WEEK_MS), Date::from_ms(end));
    // One statement, so one snapshot: Node needs a repeatable-read transaction.
    let user = req.user()?;
    let row = sqlx::query!(
        r#"WITH class AS (
             SELECT c.id, (SELECT count(*) FROM "Enrollment" e
                           WHERE e."courseId" = c.id AND e."enrolledAt" <= $4) AS roster
             FROM "Course" c WHERE c.id = $1 AND c."teacherId" = $2 AND ($7 OR EXISTS (
             SELECT 1 FROM "User" WHERE id = $2 AND role = $5 AND "sessionVersion" = $6))),
           work AS MATERIALIZED (
             SELECT p."studentId", p."activityId", receipt.finished IS TRUE AS finished
             FROM class JOIN "Enrollment" e ON e."courseId" = class.id
             JOIN "Progress" p ON p."studentId" = e."studentId"
             LEFT JOIN LATERAL (
               SELECT true AS finished FROM "ActivityFinishReceipt" f
               WHERE f."progressId" = p.id
                 AND f."createdAt" >= greatest(e."enrolledAt", $3) AND f."createdAt" <= $4
               LIMIT 1) receipt ON true
             WHERE e."enrolledAt" <= $4
               AND ((p."updatedAt" >= greatest(e."enrolledAt", $3) AND p."updatedAt" <= $4)
                    OR receipt.finished IS TRUE)),
           finishes AS (
             SELECT "activityId", array_agg("studentId") AS students
             FROM work WHERE finished GROUP BY "activityId")
           SELECT class.roster AS "roster!",
                  (SELECT count(DISTINCT "studentId") FROM work) AS "active!",
                  a.content, finishes.students AS "students?"
           FROM class
           LEFT JOIN (finishes JOIN "Activity" a
                      ON a.id = finishes."activityId" AND a.kind = 'INTERACT') ON true"#,
        req.params.get("courseId"),
        user.id,
        start.0,
        end.0,
        user.role.as_str(),
        user.version,
        req.session.is_settled()
    )
    .fetch_all(&req.app.db);
    let rows = req.proven(row).await?;
    let Some(first) = rows.first() else {
        return refuse(404, "Course not found");
    };
    let games = rows
        .iter()
        .filter(|row| declared_key(row.content.as_deref()).is_some_and(|key| !key.is_empty()));
    let finishes: Vec<&String> = games
        .filter_map(|row| row.students.as_ref())
        .flatten()
        .collect();
    let evidence = Evidence {
        windowStart: start,
        windowEnd: end,
        rosterSize: first.roster,
        activeStudents: first.active,
        gameCompletions: finishes.len(),
        studentsWithGameFinish: finishes.iter().collect::<HashSet<_>>().len(),
    };
    Ok(Reply::ok(&evidence).header(header::CACHE_CONTROL, "private, no-store"))
}

#[derive(Default, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "ProgressDistribution"))]
struct Distribution {
    notStarted: i64,
    inProgress: i64,
    completed: i64,
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "ModuleCompletions"))]
struct ModuleCount {
    module: String,
    completed: i64,
}

#[derive(Default, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "ImpactReport"))]
struct Impact {
    totalStudents: i64,
    activitiesCompleted: i64,
    avgPreScore: Option<f64>,
    avgPostScore: Option<f64>,
    completionByModule: Vec<ModuleCount>,
    activeStudents7d: i64,
    totalTimeSpentMinutes: f64,
    progressDistribution: Distribution,
}

/// A mean to one decimal.
pub fn mean(sum: i64, count: i64) -> Option<f64> {
    (count > 0).then(|| js::one_decimal(sum as f64 / count as f64))
}

async fn impact(req: Req) -> Answer<Impact> {
    const FAILED: &str = "Internal server error";
    let (db, user) = (&req.app.db, req.user()?);
    let roster = sqlx::query!(
        r#"SELECT ARRAY(SELECT id FROM "Course" WHERE "teacherId" = $1) AS "courses!",
                  ARRAY(SELECT DISTINCT e."studentId" FROM "Enrollment" e
                        JOIN "Course" c ON c.id = e."courseId"
                        WHERE c."teacherId" = $1) AS "students!"
           WHERE ($4 OR EXISTS (
             SELECT 1 FROM "User" WHERE id = $1 AND role = $2 AND "sessionVersion" = $3))"#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled()
    )
    .fetch_optional(db);
    let Some(roster) = req.proven(roster).await.or_fail(FAILED)? else {
        return Err(auth::invalid_token());
    };
    if roster.courses.is_empty() {
        return Ok(Reply::ok(&Impact::default()));
    }
    // Modules are listed in the order their first row comes in, so the scan keeps
    // the predicate it has in Node and numbers what it finds.
    let modules = sqlx::query!(
        r#"WITH done AS MATERIALIZED (
             SELECT "studentId", "moduleSlug", "timeSpentS", "updatedAt", row_number() OVER () AS n
             FROM "Progress" WHERE "studentId" = ANY($1) AND status = 'COMPLETED')
           SELECT per.*, COALESCE(NULLIF(m.title, ''), per.slug) AS "title!",
                  (SELECT count(DISTINCT "studentId") FROM done) AS "finishers!",
                  (SELECT count(DISTINCT "studentId") FROM done
                   WHERE "updatedAt" >= $2) AS "active!"
           FROM (SELECT "moduleSlug" AS slug, count(*) AS "completed!",
                        sum("timeSpentS")::int8 AS "seconds!", min(n) AS first
                 FROM done GROUP BY "moduleSlug") per
           LEFT JOIN "Module" m ON m.slug = per.slug
           ORDER BY per.first"#,
        &roster.students,
        Date::from_ms(now_ms() - WEEK_MS).0
    )
    .fetch_all(db);
    let rest = sqlx::query!(
        r#"SELECT (SELECT count(DISTINCT "studentId") FROM "Progress"
                   WHERE "studentId" = ANY($1)) AS "started!",
                  COALESCE(sum(score) FILTER (WHERE kind = 'PRE'), 0) AS "pre!",
                  count(*) FILTER (WHERE kind = 'PRE') AS "pres!",
                  COALESCE(sum(score) FILTER (WHERE kind = 'POST'), 0) AS "post!",
                  count(*) FILTER (WHERE kind = 'POST') AS "posts!"
           FROM "PulseResponse" WHERE "courseId" = ANY($2)"#,
        &roster.students,
        &roster.courses
    )
    .fetch_one(db);
    let (modules, rest) = tokio::try_join!(modules, rest).or_fail(FAILED)?;
    let (finishers, active) = modules.first().map_or((0, 0), |m| (m.finishers, m.active));
    let seconds: i64 = modules.iter().map(|m| m.seconds).sum();
    let students = i64::try_from(roster.students.len()).unwrap_or_default();
    Ok(Reply::ok(&Impact {
        totalStudents: students,
        activitiesCompleted: modules.iter().map(|m| m.completed).sum(),
        avgPreScore: mean(rest.pre, rest.pres),
        avgPostScore: mean(rest.post, rest.posts),
        completionByModule: modules
            .into_iter()
            .map(|m| ModuleCount {
                module: m.title,
                completed: m.completed,
            })
            .collect(),
        activeStudents7d: active,
        totalTimeSpentMinutes: js::round(seconds as f64 / 60.0),
        progressDistribution: Distribution {
            notStarted: students - rest.started,
            inProgress: rest.started - finishers,
            completed: finishers,
        },
    }))
}
