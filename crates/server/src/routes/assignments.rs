//! `backend/src/routes/assignments.ts`.

use brightboost_shared::progression::stem_set_ids::RETIRED_DATA_DASH_SLUG;
use std::sync::LazyLock;

use serde::Serialize;

use super::courses::owned;
use crate::auth::Role;
use crate::db::{Date, cuid};
use crate::http::reply::{Answer, Reply, Typed, refuse};
use crate::http::route::{Req, Route, get, post};
use crate::js::{self, Js};
use crate::zod::{Schema, first_message, object, string};

/// The retired game's activity: an old assignment may still name it.
const RETIRED_ACTIVITY_ID: &str = "data-dash-sort-discover";
const NO_COURSE: &str = "Course not found";
const TITLE_MAX: usize = 200;
const DESCRIPTION_MAX: usize = 1000;
const ID_MAX: usize = 100;
/// Kept as the text the teacher's browser sent.
const DUE_DATE_MAX: usize = 30;

static ASSIGNMENT: LazyLock<Schema> = LazyLock::new(|| {
    object([
        ("title", string().min(1).max(TITLE_MAX)),
        ("description", string().max(DESCRIPTION_MAX).optional()),
        ("activityId", string().min(1).max(ID_MAX)),
        ("dueDate", string().min(1).max(DUE_DATE_MAX)),
    ])
});

pub fn routes() -> Vec<Route> {
    vec![
        post("/api/teacher/courses/:courseId/assignments", create)
            .auth()
            .role(Role::Teacher)
            .reads(),
        get("/api/teacher/courses/:courseId/assignments", of_course)
            .auth()
            .role(Role::Teacher)
            .reads(),
        get("/api/student/assignments", of_student)
            .auth()
            .role(Role::Student)
            .reads(),
    ]
}

async fn create(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "NewAssignment"))]
    struct Assignment {
        id: String,
        title: String,
        description: Option<String>,
        dueDate: String,
        status: String,
        activityId: Option<String>,
        courseId: String,
        createdAt: Date,
        updatedAt: Date,
    }
    let body = match ASSIGNMENT.parse(&req.body) {
        Ok(body) => body,
        // Whose class it is comes first.
        Err(issues) => {
            return match owned(&req).await? {
                Some(_) => refuse(400, first_message(&issues)),
                None => refuse(404, NO_COURSE),
            };
        }
    };
    let text = |key| body.get(key).and_then(Js::as_str).map(js::storable);
    let user = req.user()?;
    // Old databases have made-up ids for both activities of the retired game.
    let made = sqlx::query!(
        r#"WITH course AS (
             SELECT id FROM "Course" WHERE id = $5 AND "teacherId" = $1 AND ($4 OR EXISTS (
               SELECT 1 FROM "User" WHERE id = $1 AND role = $2 AND "sessionVersion" = $3))
           ), made AS (
             INSERT INTO "Assignment"
               (id, title, description, "activityId", "dueDate", status, "courseId",
                "createdAt", "updatedAt")
             SELECT $6, $7, $8, $9, $10, 'Open', id, $13, $13 FROM course
             WHERE $9 <> $11 AND NOT EXISTS (
               SELECT 1 FROM "Activity" a JOIN "Lesson" l ON l.id = a."lessonId"
               JOIN "Unit" u ON u.id = l."unitId" JOIN "Module" m ON m.id = u."moduleId"
               WHERE a.id = $9 AND m.slug = $12)
             RETURNING *)
           SELECT course.id AS course, made.id AS "id?", made.title AS "title?",
                  made.description, made."dueDate" AS "dueDate?", made.status AS "status?",
                  made."activityId", made."createdAt" AS "createdAt?: Date"
           FROM course LEFT JOIN made ON true"#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled(),
        req.params.get("courseId"),
        // No id, no row: what cannot be stored is an error once class and activity are looked at.
        body.is_storable().then(cuid),
        text("title"),
        text("description"),
        text("activityId"),
        text("dueDate"),
        RETIRED_ACTIVITY_ID,
        RETIRED_DATA_DASH_SLUG,
        Date::now().0
    );
    let Some(row) = req.proven(made.fetch_optional(&req.app.db)).await? else {
        return refuse(404, NO_COURSE);
    };
    let assignment = (|| {
        let createdAt = row.createdAt?;
        Some(Assignment {
            id: row.id?,
            title: row.title?,
            description: row.description,
            dueDate: row.dueDate?,
            status: row.status?,
            activityId: row.activityId,
            courseId: row.course,
            createdAt,
            updatedAt: createdAt,
        })
    })();
    match assignment {
        Some(assignment) => Ok(Reply::json(201, &assignment)),
        None => refuse(404, "Activity not found"),
    }
}

async fn of_course(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "CourseAssignment"))]
    struct Assignment {
        id: String,
        title: String,
        description: Option<String>,
        activityId: Option<String>,
        dueDate: String,
        status: String,
        enrolledCount: i64,
        completedCount: i64,
        avgTimeSpentS: f64,
        createdAt: Date,
    }
    let user = req.user()?;
    let rows = sqlx::query!(
        r#"SELECT (SELECT count(*) FROM "Enrollment" e WHERE e."courseId" = c.id) AS "enrolled!",
                  a.id AS "id?", a.title AS "title?", a.description AS "description?",
                  a."activityId" AS "activityId?", a."dueDate" AS "dueDate?", a.status AS "status?",
                  a."createdAt" AS "createdAt?: Date",
                  done.count AS "completed!", done.seconds AS "seconds!"
           FROM "Course" c
           LEFT JOIN "Assignment" a ON a."courseId" = c.id
           LEFT JOIN LATERAL (
             SELECT count(*), COALESCE(sum(p."timeSpentS"), 0) AS seconds
             FROM "Enrollment" e JOIN "Progress" p ON p."studentId" = e."studentId"
             WHERE e."courseId" = c.id AND p."activityId" = a."activityId"
               AND p.status = 'COMPLETED') done ON true
           WHERE c.id = $1 AND c."teacherId" = $2 AND ($5 OR EXISTS (
             SELECT 1 FROM "User" WHERE id = $2 AND role = $3 AND "sessionVersion" = $4))
           ORDER BY a."createdAt" DESC"#,
        req.params.get("courseId"),
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled()
    )
    .fetch_all(&req.app.db);
    let rows = req.proven(rows).await?;
    if rows.is_empty() {
        return refuse(404, "Course not found");
    }
    let assignments = rows.into_iter().filter_map(|row| {
        Some(Assignment {
            id: row.id?,
            title: row.title?,
            description: row.description,
            activityId: row.activityId,
            dueDate: row.dueDate?,
            status: row.status?,
            enrolledCount: row.enrolled,
            completedCount: row.completed,
            avgTimeSpentS: match row.completed {
                0 => 0.0,
                n => js::round(row.seconds as f64 / n as f64),
            },
            createdAt: row.createdAt?,
        })
    });
    Ok(Reply::ok(&assignments.collect::<Vec<_>>()))
}

async fn of_student(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "StudentAssignment"))]
    struct Assignment {
        id: String,
        title: String,
        description: Option<String>,
        activityId: Option<String>,
        activityTitle: String,
        moduleSlug: Option<String>,
        lessonId: Option<String>,
        dueDate: String,
        courseName: String,
        completed: bool,
    }
    let rows = sqlx::query_as!(
        Assignment,
        r#"SELECT a.id AS "id!", a.title AS "title!", a.description, a."activityId",
                  COALESCE(act.title, a.title) AS "activityTitle!",
                  m.slug AS "moduleSlug?", act."lessonId" AS "lessonId?",
                  a."dueDate" AS "dueDate!", c.name AS "courseName!",
                  (p.status = 'COMPLETED') IS TRUE AS "completed!"
           FROM (SELECT *, row_number() OVER (ORDER BY "createdAt" DESC) AS n FROM "Assignment"
                 WHERE "courseId" = ANY(ARRAY(SELECT "courseId" FROM "Enrollment"
                                              WHERE "studentId" = $1))
                   AND status = 'Open') a
           JOIN "Course" c ON c.id = a."courseId"
           LEFT JOIN "Activity" act ON act.id = a."activityId"
           LEFT JOIN "Lesson" l ON l.id = act."lessonId"
           LEFT JOIN "Unit" u ON u.id = l."unitId"
           LEFT JOIN "Module" m ON m.id = u."moduleId"
           LEFT JOIN "Progress" p ON p."studentId" = $1 AND p."activityId" = a."activityId"
           ORDER BY a.n"#,
        req.user()?.id
    )
    .fetch_all(&req.app.db);
    let mut rows = req.read(rows).await?;
    rows.retain(|a| {
        a.moduleSlug.as_deref() != Some(RETIRED_DATA_DASH_SLUG)
            && a.activityId.as_deref() != Some(RETIRED_ACTIVITY_ID)
    });
    Ok(Reply::ok(&rows))
}
