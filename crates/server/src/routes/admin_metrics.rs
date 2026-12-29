//! `backend/src/routes/adminMetrics.ts`: the funnel, counted from the database.
//! Pathways accounts have their own dashboard and are left out.

use serde::Serialize;

use crate::auth::Role;
use crate::db::{Date, now_ms};
use crate::http::reply::{Answer, OrFail, Reply};
use crate::http::route::{Req, Route, get};
use crate::js;

const DAY_MS: i64 = 24 * 60 * 60 * 1000;

pub fn routes() -> Vec<Route> {
    vec![
        get("/api/admin/metrics", metrics)
            .auth()
            .role(Role::Admin)
            .reads(),
    ]
}

async fn metrics(req: Req) -> Answer {
    #[derive(Serialize)]
    struct ByRole {
        teacher: i64,
        student: i64,
    }
    #[derive(Serialize)]
    struct Metrics {
        asOf: Date,
        totalAccounts: i64,
        accountsByRole: ByRole,
        totalClasses: i64,
        avgStudentsPerClass: f64,
        gamesStarted: i64,
        gamesCompleted: i64,
        completionRate: f64,
        signupsLast7Days: i64,
        signupsLast30Days: i64,
        activeUsersLast7Days: i64,
    }
    let now = now_ms();
    let days_ago = |days: i64| Date::from_ms(now - days * DAY_MS).0;
    let row = sqlx::query!(
        r#"SELECT accounts.*, work.*,
                  (SELECT count(*) FROM "Course") AS "classes!",
                  (SELECT count(*) FROM "Enrollment") AS "enrollments!"
           FROM (SELECT count(*) AS "accounts!",
                        count(*) FILTER (WHERE role = 'teacher') AS "teachers!",
                        count(*) FILTER (WHERE role = 'student') AS "students!",
                        count(*) FILTER (WHERE "createdAt" >= $1) AS "week!",
                        count(*) FILTER (WHERE "createdAt" >= $2) AS "month!"
                 FROM "User" WHERE "userType" = 'k8') accounts,
                (SELECT count(*) AS "started!",
                        count(*) FILTER (WHERE status = 'COMPLETED') AS "completed!",
                        count(DISTINCT "studentId") FILTER (WHERE "updatedAt" >= $1) AS "active!"
                 FROM "Progress") work"#,
        days_ago(7),
        days_ago(30)
    )
    .fetch_one(&req.app.db);
    let row = req
        .beside_session(row)
        .await?
        .or_fail("Failed to compute metrics")?;
    let share = |part: i64, whole: i64, print: fn(f64) -> f64| match whole {
        0 => 0.0,
        whole => print(part as f64 / whole as f64),
    };
    Ok(Reply::ok(&Metrics {
        asOf: Date::from_ms(now),
        totalAccounts: row.accounts,
        accountsByRole: ByRole {
            teacher: row.teachers,
            student: row.students,
        },
        totalClasses: row.classes,
        avgStudentsPerClass: share(row.enrollments, row.classes, js::one_decimal),
        gamesStarted: row.started,
        gamesCompleted: row.completed,
        completionRate: share(row.completed, row.started, js::percent),
        signupsLast7Days: row.week,
        signupsLast30Days: row.month,
        activeUsersLast7Days: row.active,
    }))
}
