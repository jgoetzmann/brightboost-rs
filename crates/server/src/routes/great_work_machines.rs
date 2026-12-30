//! `backend/src/routes/greatWorkMachines.ts`: a learner's own shelf in a class.

use std::sync::LazyLock;

use serde::Serialize;

use crate::auth::Role;
use crate::db::{Date, Json, in_time, transaction};
use crate::http::reply::{Answer, Reply, Typed, refuse};
use crate::http::route::{By, Req, Route, get, put};
use crate::js::Js;
use crate::services::great_work::{MACHINE_TYPE, Machine};
use crate::services::machine_shelf::{self, Sent};
use crate::zod::{Schema, any, is_uuid, number, object, string};

/// The longest class id a request may name.
const MAX_COURSE_ID: usize = 128;

static QUERY: LazyLock<Schema> =
    LazyLock::new(|| object([("courseId", string().min(1).max(MAX_COURSE_ID))]).strict());

/// The next revision has to be a safe integer too.
const LAST_REVISION: f64 = 9_007_199_254_740_990.0;

static SENT: LazyLock<Schema> = LazyLock::new(|| {
    let revision = number()
        .int()
        .at_least(1.0, None)
        .at_most(LAST_REVISION, None);
    object([
        ("courseId", string().min(1).max(MAX_COURSE_ID)),
        ("expectedRevision", revision.nullable()),
        ("parentCreationId", string().uuid(None).optional()),
        ("content", any()),
    ])
    .strict()
});

pub fn routes() -> Vec<Route> {
    vec![
        get("/api/great-work/machines", shelf)
            .auth()
            .role(Role::Student)
            .reads(),
        get("/api/great-work/machines/:id", one)
            .auth()
            .role(Role::Student)
            .reads(),
        put("/api/great-work/machines/:id", save)
            .auth()
            .role(Role::Student)
            .limit_either(
                |req| req.body.get("expectedRevision").is_some_and(Js::is_null),
                [|l| &l.creation_create, |l| &l.creation_update],
                By::Account,
            )
            .reads(),
    ]
}

fn course(req: &Req) -> Option<&str> {
    QUERY.parse(&Js::Obj(req.query.clone())).ok()?;
    req.query_str("courseId")
}

async fn shelf(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "MachineShelf"))]
    struct Shelf {
        machines: Vec<Machine>,
    }
    let Some(course) = course(&req) else {
        return refuse(400, "invalid_course");
    };
    let user = req.user()?;
    let rows = sqlx::query!(
        r#"SELECT c.id AS "id?", c.content::text AS "content: Json",
                  c."updatedAt" AS "updatedAt?: Date"
           FROM "Enrollment" e
           LEFT JOIN "Creation" c ON c."courseId" = e."courseId" AND c."authorId" = e."studentId"
             AND c.type = $3
           WHERE e."studentId" = $1 AND e."courseId" = $2 AND ($6 OR EXISTS (
             SELECT 1 FROM "User" WHERE id = $1 AND role = $4 AND "sessionVersion" = $5))
           ORDER BY c."updatedAt" DESC, c.id ASC"#,
        user.id,
        course,
        MACHINE_TYPE,
        user.role.as_str(),
        user.version,
        req.session.is_settled()
    )
    .fetch_all(&req.app.db);
    let rows = req.proven(rows).await?;
    if rows.is_empty() {
        return refuse(403, "not_enrolled");
    }
    let mut machines = Vec::new();
    for row in rows {
        if let (Some(id), Some(content), Some(updated)) = (row.id, row.content, row.updatedAt) {
            // The client drops the whole list for one machine that it cannot read, so a damaged one
            // is left out here (`port/differences.md`).
            match Machine::read(id.clone(), course.to_owned(), updated, &content) {
                Ok(machine) => machines.push(machine),
                Err(_) => eprintln!("[great-work] machine {id} is damaged and left off the shelf"),
            }
        }
    }
    Ok(Reply::ok(&Shelf { machines }))
}

async fn one(req: Req) -> Answer<Machine> {
    let id = req.params.get("id");
    let Some(course) = course(&req).filter(|_| is_uuid(id)) else {
        return refuse(400, "invalid_machine_request");
    };
    let user = req.user()?;
    let row = sqlx::query!(
        r#"SELECT content::text AS "content!: Json", "updatedAt" AS "updatedAt: Date"
           FROM "Creation" c
           WHERE id = $1 AND "courseId" = $2 AND "authorId" = $3 AND type = $4
             AND EXISTS (SELECT 1 FROM "Enrollment" e
                         WHERE e."studentId" = $3 AND e."courseId" = c."courseId")
             AND ($7 OR EXISTS (
             SELECT 1 FROM "User" WHERE id = $3 AND role = $5 AND "sessionVersion" = $6))"#,
        id,
        course,
        user.id,
        MACHINE_TYPE,
        user.role.as_str(),
        user.version,
        req.session.is_settled()
    )
    .fetch_optional(&req.app.db);
    match req.proven(row).await? {
        Some(row) => Ok(Reply::ok(&Machine::read(
            id.to_owned(),
            course.to_owned(),
            row.updatedAt,
            &row.content,
        )?)),
        None => refuse(404, "machine_not_found"),
    }
}

/// A save with the answer to a lost one is answered the same.
async fn save(req: Req) -> Answer<Machine> {
    let id = req.params.get("id");
    let Some(body) = SENT.parse(&req.body).ok().filter(|_| is_uuid(id)) else {
        return refuse(400, "invalid_machine_request");
    };
    let text = |key| body.get(key).and_then(Js::as_str);
    // An older client sends the last result back; it is worked out anew. What is
    // no object is no machine either.
    let mut content = body
        .get("content")
        .and_then(Js::as_obj)
        .cloned()
        .unwrap_or_default();
    content.remove("lastRun");
    let sent = Sent {
        id,
        course: text("courseId").unwrap_or_default(),
        expected: body.get("expectedRevision").and_then(Js::as_f64),
        parent: text("parentCreationId"),
        content,
    };
    in_time(transaction(&req.app.db, async |tx| {
        let (machine, is_new) = machine_shelf::save(&req, tx, sent).await?;
        Ok(Reply::json(if is_new { 201 } else { 200 }, &machine))
    }))
    .await
}
