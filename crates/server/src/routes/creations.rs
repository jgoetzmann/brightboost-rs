//! `backend/src/routes/creations.ts`: what children make, shown to their own
//! group. Adults and the author see a first name; other children see none.

use std::sync::LazyLock;

use serde::Serialize;

use super::schemas::parsed;
use crate::auth::{Role, User};
use crate::db::{Date, Json, cuid};
use crate::http::reply::{Answer, Reply, Stop, Typed, refuse};
use crate::http::route::{By, Req, Route, get, patch, post};
use crate::js::{self, Js, first_name};
use crate::services::creation_content::project;
use crate::services::creation_rules::{self as rules, TYPES};
use crate::services::great_work::MACHINE_TYPE;
use crate::zod::{Schema, any, enumeration, object, string};

const NOT_FOUND: &str = "creation not found";
const NOT_A_MEMBER: &str = "not a member of this group";
/// A retired game's creations stay stored and are never shown.
const RETIRED: &str = "data_dash_challenge";

static LIST: LazyLock<Schema> = LazyLock::new(|| object([("courseId", string().min(1))]));

/// A title is accepted and ignored: the server makes it from the content.
const LONGEST_TITLE: usize = 120;

static CREATE: LazyLock<Schema> = LazyLock::new(|| {
    object([
        ("courseId", string().min(1)),
        ("type", enumeration(TYPES)),
        ("title", string().max(LONGEST_TITLE).optional()),
        ("content", any()),
    ])
});

static CHANGE: LazyLock<Schema> = LazyLock::new(|| {
    let statuses = &["IN_PROGRESS", "SHARED", "COMPLETE"];
    object([
        ("title", string().max(LONGEST_TITLE).nullable().optional()),
        ("content", any().optional()),
        ("status", enumeration(statuses).optional()),
    ])
    .refine(
        |change| change.as_obj().is_some_and(|fields| !fields.is_empty()),
        Some("no fields to update"),
    )
});

pub fn routes() -> Vec<Route> {
    vec![
        post("/api/creations", create)
            .auth()
            .role(Role::Student)
            .limit(|l| &l.creation_create, By::Account)
            .reads(),
        patch("/api/creations/:id", change)
            .auth()
            .role(Role::Student)
            .limit(|l| &l.creation_update, By::Account)
            .reads(),
        get("/api/creations", gallery).auth().reads(),
        get("/api/creations/:id", one).auth().reads(),
        post("/api/creations/:id/encourage", encourage)
            .auth()
            .limit(|l| &l.creation_encouragement, By::Account)
            .reads(),
    ]
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
struct Creation {
    id: String,
    courseId: String,
    r#type: String,
    title: Option<String>,
    #[cfg_attr(test, ts(type = "CreationStatus"))]
    status: String,
    encouragements: i32,
    authorId: String,
    authorName: Option<String>,
    createdAt: Date,
    updatedAt: Date,
    /// Absent, or `null` for content its type does not own.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    content: Option<Js>,
}

/// Names are editable by children, so another child is never shown one.
fn author_name(author: &str, name: &str, viewer: &User) -> Option<String> {
    let may_see = author == viewer.id || viewer.role != Role::Student;
    may_see.then(|| first_name(name).to_owned())
}

/// A child makes something in their own class. It starts as a private draft.
async fn create(req: Req) -> Answer<Creation> {
    let body = parsed(&CREATE, &req.body)?;
    let text = |key| body.get(key).and_then(Js::as_str).unwrap_or_default();
    let (course, kind, content) = (text("courseId"), text("type"), body.get("content"));
    let user = req.user()?;
    let content = match (rules::check(kind, content), content) {
        (Ok(()), Some(content)) => content,
        (refused, _) => {
            let member = sqlx::query_scalar!(
                r#"SELECT EXISTS (SELECT 1 FROM "Enrollment"
                                  WHERE "studentId" = $1 AND "courseId" = $2) AS "member!""#,
                user.id,
                course
            );
            return match req.read(member.fetch_one(&req.app.db)).await? {
                true => refuse(422, &refused.err().unwrap_or_default()),
                false => refuse(403, NOT_A_MEMBER),
            };
        }
    };
    let (id, now) = (cuid(), Date::now());
    let title = rules::title(kind, content);
    let made = sqlx::query!(
        r#"WITH author AS (
             SELECT u.id, u.name FROM "User" u JOIN "Enrollment" e ON e."studentId" = u.id
             WHERE u.id = $1 AND e."courseId" = $5
               AND ($4 OR (u.role = $2 AND u."sessionVersion" = $3)))
           INSERT INTO "Creation" (id, "authorId", "courseId", type, title, content, "createdAt",
                                   "updatedAt")
           SELECT $6, id, $5, $7, $8, $9::text::jsonb, $10, $10 FROM author
           RETURNING status::text AS "status!", encouragements,
                     (SELECT name FROM author) AS "author!""#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled(),
        course,
        id,
        kind,
        title,
        js::stringify_string(content),
        now as Date
    );
    let Some(made) = req.proven(made.fetch_optional(&req.app.db)).await? else {
        return refuse(403, NOT_A_MEMBER);
    };
    let creation = Creation {
        id,
        courseId: course.to_owned(),
        r#type: kind.to_owned(),
        title: title.map(str::to_owned),
        status: made.status,
        encouragements: made.encouragements,
        authorId: user.id.clone(),
        authorName: author_name(&user.id, &made.author, user),
        createdAt: now,
        updatedAt: now,
        content: None,
    };
    Ok(Reply::json(201, &creation))
}

/// Only its author changes a creation, so only a child ever shares their work.
async fn change(req: Req) -> Answer<Creation> {
    let body = parsed(&CHANGE, &req.body)?;
    let (content, status) = (body.get("content"), body.get("status").and_then(Js::as_str));
    let (id, user) = (req.params.get("id"), req.user()?);
    let stored = sqlx::query!(
        r#"SELECT "authorId", type AS kind, content::text AS "content!: Json"
           FROM "Creation" WHERE id = $1"#,
        id
    )
    .fetch_optional(&req.app.db);
    let stored = req.read(stored).await?.filter(|row| row.kind != RETIRED);
    let Some(stored) = stored else {
        return refuse(404, NOT_FOUND);
    };
    if stored.authorId != user.id {
        return refuse(403, "not the author");
    }
    // Partners play on one device; what they keep stays with its author.
    let shown = body.get("title").is_some() || status.is_some_and(|status| status != "IN_PROGRESS");
    if shown && ["gear_pair", "coach_card"].contains(&stored.kind.as_str()) {
        return refuse(422, "private_workshop_draft");
    }
    if stored.kind == MACHINE_TYPE {
        return refuse(403, "use_machine_shelf");
    }
    if content.is_some() {
        rules::check(&stored.kind, content).or_else(|error| refuse(422, &error))?;
    }
    let kept = stored.content.value();
    let changed = sqlx::query!(
        r#"UPDATE "Creation" c
           SET title = $2, content = COALESCE($3::text::jsonb, c.content),
               status = COALESCE($4::text::"CreationStatus", c.status), "updatedAt" = $5
           FROM "User" a WHERE c.id = $1 AND a.id = c."authorId"
           RETURNING c."courseId", c.title, c.status::text AS "status!", c.encouragements,
                     c."createdAt" AS "createdAt: Date", c."updatedAt" AS "updatedAt: Date",
                     a.name AS author"#,
        id,
        rules::title(&stored.kind, content.unwrap_or(&kept)),
        content.map(js::stringify_string),
        status,
        Date::now().0
    )
    .fetch_optional(&req.app.db)
    .await?;
    let Some(changed) = changed else {
        return gone();
    };
    Ok(Reply::ok(&Creation {
        id: id.to_owned(),
        courseId: changed.courseId,
        r#type: stored.kind,
        title: changed.title,
        status: changed.status,
        encouragements: changed.encouragements,
        authorName: author_name(&stored.authorId, &changed.author, user),
        authorId: stored.authorId,
        createdAt: changed.createdAt,
        updatedAt: changed.updatedAt,
        content: None,
    }))
}

/// An adult's wordless "well done", the one thing anybody but the author adds.
async fn encourage(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "Encouragements"))]
    struct Boosted {
        encouragements: i32,
    }
    let user = req.user()?;
    if user.role == Role::Student {
        return refuse(403, "only adults can encourage");
    }
    let boosted = sqlx::query!(
        r#"WITH found AS (
             SELECT c.id, $2 = 'admin' OR EXISTS (
                      SELECT 1 FROM "Course" WHERE id = c."courseId" AND "teacherId" = $1) AS member
             FROM "Creation" c
             WHERE c.id = $5 AND c.type <> $6 AND ($4 OR EXISTS (
               SELECT 1 FROM "User" WHERE id = $1 AND role = $2 AND "sessionVersion" = $3))
           ), boosted AS (
             UPDATE "Creation" c SET encouragements = c.encouragements + 1, "updatedAt" = $7
             FROM found WHERE c.id = found.id AND found.member
             RETURNING c.encouragements)
           SELECT found.member AS "member!", boosted.encouragements AS "encouragements?"
           FROM found LEFT JOIN boosted ON true"#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled(),
        req.params.get("id"),
        RETIRED,
        Date::now().0
    );
    let Some(row) = req.proven(boosted.fetch_optional(&req.app.db)).await? else {
        return refuse(404, NOT_FOUND);
    };
    match row.encouragements {
        Some(encouragements) => Ok(Reply::ok(&Boosted { encouragements })),
        None if row.member => gone(),
        None => refuse(403, NOT_A_MEMBER),
    }
}

/// A creation that went away between two looks at it is an error, as in Node.
fn gone<T>() -> Result<T, Stop> {
    Err(Stop::Unexpected("the creation has just gone".to_owned()))
}

/// What the group shares, and the viewer's own drafts.
async fn gallery(req: Req) -> Answer<Vec<Creation>> {
    if LIST.parse(&Js::Obj(req.query.clone())).is_err() {
        return refuse(400, "courseId is required");
    }
    let course = req.query_str("courseId").unwrap_or_default();
    let viewer = req.user()?;
    let rows = sqlx::query!(
        r#"SELECT member.yes AS "member!", c.id AS "id?", c.type AS "type?", c.title AS "title?",
                  c.status::text AS "status?", c.encouragements AS "encouragements?",
                  c."authorId" AS "authorId?", a.name AS "author?",
                  c."createdAt" AS "createdAt?: Date", c."updatedAt" AS "updatedAt?: Date",
                  CASE WHEN c.type IN ('race_track', 'sound_duet') THEN c.content::text END
                    AS "content: Json"
           FROM (SELECT CASE $3::text
                   WHEN 'admin' THEN true
                   WHEN 'teacher' THEN EXISTS (
                     SELECT 1 FROM "Course" WHERE id = $1 AND "teacherId" = $2)
                   ELSE EXISTS (
                     SELECT 1 FROM "Enrollment" WHERE "studentId" = $2 AND "courseId" = $1)
                 END AS yes) member
           LEFT JOIN "Creation" c ON member.yes AND c."courseId" = $1 AND c.type <> $4
             AND (c.status IN ('SHARED', 'COMPLETE') OR c."authorId" = $2)
           LEFT JOIN "User" a ON a.id = c."authorId"
           WHERE ($6 OR EXISTS (
             SELECT 1 FROM "User" WHERE id = $2 AND role = $3 AND "sessionVersion" = $5))
           ORDER BY c."updatedAt" DESC"#,
        course,
        viewer.id,
        viewer.role.as_str(),
        RETIRED,
        viewer.version,
        req.session.is_settled()
    )
    .fetch_all(&req.app.db);
    let rows = req.proven(rows).await?;
    if !rows.iter().any(|row| row.member) {
        return refuse(403, NOT_A_MEMBER);
    }
    let creations = rows.into_iter().filter_map(|row| {
        let (kind, author) = (row.r#type?, row.authorId?);
        Some(Creation {
            id: row.id?,
            courseId: course.to_owned(),
            title: row.title,
            status: row.status?,
            encouragements: row.encouragements?,
            authorName: author_name(&author, &row.author.unwrap_or_default(), viewer),
            authorId: author,
            createdAt: row.createdAt?,
            updatedAt: row.updatedAt?,
            content: row.content.and_then(|json| project(&kind, &json.value())),
            r#type: kind,
        })
    });
    Ok(Reply::ok(&creations.collect::<Vec<_>>()))
}

async fn one(req: Req) -> Answer<Creation> {
    let viewer = req.user()?;
    let row = sqlx::query!(
        r#"SELECT c.id, c."courseId", c.type AS kind, c.title, c.status::text AS "status!",
                  c.encouragements, c."authorId", a.name AS author,
                  c."createdAt" AS "createdAt: Date", c."updatedAt" AS "updatedAt: Date",
                  c.content::text AS "content!: Json",
                  CASE $3::text
                    WHEN 'admin' THEN true
                    WHEN 'teacher' THEN EXISTS (
                      SELECT 1 FROM "Course" WHERE id = c."courseId" AND "teacherId" = $2)
                    ELSE EXISTS (
                      SELECT 1 FROM "Enrollment"
                      WHERE "studentId" = $2 AND "courseId" = c."courseId")
                  END AS "member!"
           FROM "Creation" c JOIN "User" a ON a.id = c."authorId"
           WHERE c.id = $1 AND ($5 OR EXISTS (
             SELECT 1 FROM "User" WHERE id = $2 AND role = $3 AND "sessionVersion" = $4))"#,
        req.params.get("id"),
        viewer.id,
        viewer.role.as_str(),
        viewer.version,
        req.session.is_settled()
    )
    .fetch_optional(&req.app.db);
    let Some(row) = req.proven(row).await?.filter(|row| row.kind != RETIRED) else {
        return refuse(404, NOT_FOUND);
    };
    if !row.member {
        return refuse(403, NOT_A_MEMBER);
    }
    let shared = ["SHARED", "COMPLETE"].contains(&row.status.as_str());
    if !shared && row.authorId != viewer.id {
        return refuse(403, "creation is not shared");
    }
    let content = project(&row.kind, &row.content.value());
    Ok(Reply::ok(&Creation {
        id: row.id,
        courseId: row.courseId,
        r#type: row.kind,
        title: row.title,
        status: row.status,
        encouragements: row.encouragements,
        authorName: author_name(&row.authorId, &row.author, viewer),
        authorId: row.authorId,
        createdAt: row.createdAt,
        updatedAt: row.updatedAt,
        content: Some(content.unwrap_or(Js::Null)),
    }))
}
