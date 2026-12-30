//! `backend/src/routes/pulse.ts`: a class's confidence before and after.

use std::sync::LazyLock;

use serde::Serialize;

use super::reports::mean;
use crate::auth::Role;
use crate::db::{Date, Json, cuid};
use crate::http::reply::{Answer, Reply, Typed, refuse};
use crate::http::route::{Req, Route, get, post};
use crate::js::{self, Js};
use crate::services::rewards::int;
use crate::zod::{Schema, any, enumeration, number, object, record, string};

const COURSE_ID_MAX: usize = 50;
/// From "not sure at all" to "very sure".
const FACES: f64 = 5.0;

static PULSE: LazyLock<Schema> = LazyLock::new(|| {
    object([
        ("courseId", string().min(1).max(COURSE_ID_MAX)),
        ("kind", enumeration(&["PRE", "POST"])),
        (
            "score",
            number().int().at_least(1.0, None).at_most(FACES, None),
        ),
        ("answers", record(any()).optional()),
    ])
});

pub fn routes() -> Vec<Route> {
    vec![
        post("/api/pulse", submit).auth().reads(),
        get("/api/teacher/courses/:courseId/pulse/summary", summary)
            .auth()
            .role(Role::Teacher)
            .reads(),
    ]
}

async fn submit(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "PulseResponse"))]
    struct Pulse {
        id: String,
        respondentId: String,
        courseId: String,
        kind: String,
        score: i32,
        answers: Option<Json>,
        createdAt: Date,
    }
    let body = match PULSE.parse(&req.body) {
        Ok(body) => body,
        Err(issues) => {
            let Some(issue) = issues.first() else {
                return refuse(400, "body");
            };
            let field = issue.field().unwrap_or_else(|| "body".to_owned());
            return refuse(400, &format!("{field}: {}", issue.message));
        }
    };
    let user = req.user()?;
    let made = sqlx::query_as!(
        Pulse,
        r#"INSERT INTO "PulseResponse"
             (id, "respondentId", "courseId", kind, score, answers, "createdAt")
           SELECT $6, $1, e."courseId", $7, $8, $9::text::jsonb, $10
           FROM "Enrollment" e
           WHERE e."studentId" = $1 AND e."courseId" = $5 AND ($4 OR EXISTS (
             SELECT 1 FROM "User" WHERE id = $1 AND role = $2 AND "sessionVersion" = $3))
           RETURNING id, "respondentId", "courseId", kind, score,
                     answers::text AS "answers: Json", "createdAt" AS "createdAt: Date""#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled(),
        body.get("courseId").and_then(Js::as_str),
        cuid(),
        body.get("kind").and_then(Js::as_str),
        int(body.get("score")),
        body.get("answers").map(js::stringify_string),
        Date::now().0
    );
    match req.proven(made.fetch_optional(&req.app.db)).await? {
        Some(pulse) => Ok(Reply::json(201, &pulse)),
        None => refuse(403, "Not enrolled in this course"),
    }
}

async fn summary(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "PulseSummary"))]
    struct Summary {
        preCount: i64,
        postCount: i64,
        avgPre: Option<f64>,
        avgPost: Option<f64>,
        delta: Option<f64>,
    }
    let user = req.user()?;
    let row = sqlx::query!(
        r#"SELECT count(*) FILTER (WHERE r.kind = 'PRE') AS "pres!",
                  count(*) FILTER (WHERE r.kind = 'POST') AS "posts!",
                  COALESCE(sum(r.score) FILTER (WHERE r.kind = 'PRE'), 0) AS "pre!",
                  COALESCE(sum(r.score) FILTER (WHERE r.kind = 'POST'), 0) AS "post!"
           FROM "Course" c LEFT JOIN "PulseResponse" r ON r."courseId" = c.id
           WHERE c.id = $1 AND c."teacherId" = $2 AND ($5 OR EXISTS (
             SELECT 1 FROM "User" WHERE id = $2 AND role = $3 AND "sessionVersion" = $4))
           GROUP BY c.id"#,
        req.params.get("courseId"),
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled()
    )
    .fetch_optional(&req.app.db);
    let Some(row) = req.proven(row).await? else {
        return refuse(404, "Course not found");
    };
    let (pre, post) = (mean(row.pre, row.pres), mean(row.post, row.posts));
    Ok(Reply::ok(&Summary {
        preCount: row.pres,
        postCount: row.posts,
        avgPre: pre,
        avgPost: post,
        delta: pre.zip(post).map(|(pre, post)| js::one_decimal(post - pre)),
    }))
}
