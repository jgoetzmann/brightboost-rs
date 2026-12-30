//! `backend/src/routes/pd.ts`: teachers' professional development and their
//! message board.

use serde::Serialize;

use crate::auth::{self, Role};
use crate::db::{Date, Json, cuid, rows};
use crate::http::reply::{Answer, OrFail, Reply, Stop, Typed, refuse};
use crate::http::route::{Req, Route, delete, get, post, put};
use crate::js::{self, Js};
use crate::js_date::date_ms;

const NO_SESSION: &str = "PD session not found";
const NO_CONTENT: &str = "Content is required";

pub fn routes() -> Vec<Route> {
    vec![
        get("/api/teacher/pd-sessions", sessions)
            .role(Role::Teacher)
            .reads(),
        post("/api/teacher/pd-sessions", create_session)
            .role(Role::Teacher)
            .reads(),
        put("/api/teacher/pd-sessions/:id", change_session)
            .role(Role::Teacher)
            .reads(),
        delete("/api/teacher/pd-sessions/:id", delete_session)
            .role(Role::Teacher)
            .reads(),
        get("/api/teacher/pd-sessions/hours", hours)
            .role(Role::Teacher)
            .reads(),
        get("/api/teacher/pd-reflections", reflections)
            .role(Role::Teacher)
            .reads(),
        post("/api/teacher/pd-reflections", reflect)
            .role(Role::Teacher)
            .reads(),
        get("/api/teacher/faculty-board", board)
            .role(Role::Teacher)
            .reads(),
        post("/api/teacher/faculty-board", create_post)
            .role(Role::Teacher)
            .reads(),
        post("/api/teacher/faculty-board/:id/reply", reply)
            .role(Role::Teacher)
            .reads(),
    ]
}

/// A value its column does not take.
struct Misfit;

/// `value || null` or `value ?? undefined`, by what the caller lets through.
fn text(value: Option<&Js>) -> Result<Option<&str>, Misfit> {
    match value {
        None | Some(Js::Null) => Ok(None),
        Some(value @ Js::Str(text)) if value.is_storable() => Ok(Some(text)),
        Some(_) => Err(Misfit),
    }
}

/// The same for a column that may be null. JSON has no infinite number, so that is how Prisma
/// passes one on.
fn nullable(value: Option<&Js>) -> Result<Option<&str>, Misfit> {
    text(value.filter(|value| !is_infinite(value)))
}

fn is_infinite(value: &Js) -> bool {
    matches!(value, Js::Num(number) if number.is_infinite())
}

/// What a body says, unless it is one of JavaScript's false values.
fn given<'a>(body: &'a Js, key: &str) -> Option<&'a Js> {
    body.get(key).filter(|value| value.truthy())
}

/// `new Date(value)`, for the years a timestamp is printed with four digits of.
fn date(value: &Js) -> Result<Date, Misfit> {
    let ms = date_ms(value).ok_or(Misfit)?;
    let date = Date::from_ms(ms);
    if date.ms() == ms && date.0.year() >= 0 {
        Ok(date)
    } else {
        Err(Misfit)
    }
}

/// `Number(value)` for an integer column, which drops the fraction.
fn whole(value: &Js) -> Result<i32, Misfit> {
    let number = js::to_number(Some(value)).ok_or(Misfit)?.trunc();
    if (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&number) {
        #[expect(clippy::cast_possible_truncation, reason = "whole and in range")]
        let number = number as i32;
        Ok(number)
    } else {
        Err(Misfit)
    }
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "PdReflection"))]
struct Reflection {
    id: String,
    teacherId: String,
    pdSessionId: String,
    moduleSlug: Option<String>,
    whatWorked: Option<String>,
    whatToChange: Option<String>,
    studentObservations: Option<String>,
    createdAt: Date,
    updatedAt: Date,
}

/// The columns of a session a body can set; `None` for what it does not say. The two lists are
/// stored as a JSON `null` then, as Prisma does.
struct Fields<'a> {
    date: Option<Date>,
    minutes: Option<i32>,
    topic: Option<&'a str>,
    facilitator: Option<&'a str>,
    notes: Option<&'a str>,
    actionItems: Option<String>,
    relatedModuleSlugs: Option<String>,
}

impl<'a> Fields<'a> {
    fn new(body: &'a Js, optional: fn(&'a Js, &str) -> Option<&'a Js>) -> Result<Self, Misfit> {
        let json = |key| {
            let value = optional(body, key).filter(|value| !value.is_null());
            value.map(js::stringify_string)
        };
        if !["actionItems", "relatedModuleSlugs"]
            .iter()
            .all(|key| body.get(key).is_none_or(Js::is_storable))
        {
            return Err(Misfit);
        }
        Ok(Self {
            date: given(body, "date").map(date).transpose()?,
            minutes: given(body, "durationMinutes").map(whole).transpose()?,
            topic: text(given(body, "topic"))?,
            facilitator: nullable(optional(body, "facilitator"))?,
            notes: nullable(optional(body, "notes"))?,
            actionItems: json("actionItems"),
            relatedModuleSlugs: json("relatedModuleSlugs"),
        })
    }
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "PdSession"))]
struct Session {
    id: String,
    teacherId: String,
    date: Date,
    durationMinutes: i32,
    topic: String,
    facilitator: Option<String>,
    notes: Option<String>,
    actionItems: Option<Json>,
    relatedModuleSlugs: Option<Json>,
    isTemplate: bool,
    createdAt: Date,
    updatedAt: Date,
}

async fn sessions(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "PdSessionWithReflections"))]
    struct WithReflections {
        #[serde(flatten)]
        session: Session,
        reflections: Vec<Reflection>,
    }
    /// A reflection beside its session, or none.
    struct Written {
        reflection: Option<String>,
        by: Option<String>,
        moduleSlug: Option<String>,
        whatWorked: Option<String>,
        whatToChange: Option<String>,
        studentObservations: Option<String>,
        written: Option<Date>,
        rewritten: Option<Date>,
    }
    let user = req.user()?;
    let templates = req.query_str("includeTemplates") == Some("true");
    // Node reads the reflections by session and asks for no order, so they come as they are stored.
    let found = sqlx::query!(
        r#"SELECT $5 OR EXISTS (SELECT 1 FROM "User" WHERE id = $1 AND role = $3
                                AND "sessionVersion" = $4) AS "live!",
                  array_agg(id) AS id, array_agg("teacherId") AS "teacherId",
                  array_agg(date) AS "date: Vec<Date>",
                  array_agg("durationMinutes") AS "durationMinutes", array_agg(topic) AS topic,
                  array_agg(facilitator) AS "facilitator: Vec<Option<String>>",
                  array_agg(notes) AS "notes: Vec<Option<String>>",
                  array_agg("actionItems"::text) AS "actionItems: Vec<Option<Json>>",
                  array_agg("relatedModuleSlugs"::text) AS "relatedModuleSlugs: Vec<Option<Json>>",
                  array_agg("isTemplate") AS "isTemplate",
                  array_agg("createdAt") AS "createdAt: Vec<Date>",
                  array_agg("updatedAt") AS "updatedAt: Vec<Date>",
                  array_agg(reflection) AS "reflection: Vec<Option<String>>",
                  array_agg(by) AS "by: Vec<Option<String>>",
                  array_agg("moduleSlug") AS "moduleSlug: Vec<Option<String>>",
                  array_agg("whatWorked") AS "whatWorked: Vec<Option<String>>",
                  array_agg("whatToChange") AS "whatToChange: Vec<Option<String>>",
                  array_agg("studentObservations") AS "studentObservations: Vec<Option<String>>",
                  array_agg(written) AS "written: Vec<Option<Date>>",
                  array_agg(rewritten) AS "rewritten: Vec<Option<Date>>"
           FROM (SELECT s.*, r.id AS reflection, r."teacherId" AS by, r."moduleSlug",
                        r."whatWorked", r."whatToChange", r."studentObservations",
                        r."createdAt" AS written, r."updatedAt" AS rewritten
                 FROM "PDSession" s LEFT JOIN "PDReflection" r ON r."pdSessionId" = s.id
                 WHERE s."teacherId" = $1 OR ($2 AND s."isTemplate")
                 ORDER BY s.date DESC, s.ctid, r.ctid) s"#,
        user.id,
        templates,
        user.role.as_str(),
        user.version,
        req.session.is_settled()
    )
    .fetch_one(&req.app.db);
    let found = req.proven_by(found, |found| found.live).await;
    let found = found.or_fail("Failed to fetch PD sessions")?;
    let listed = rows!(found => Session {
        id, teacherId, date, durationMinutes, topic, facilitator, notes, actionItems,
        relatedModuleSlugs, isTemplate, createdAt, updatedAt
    });
    let written = rows!(found => Written {
        reflection, by, moduleSlug, whatWorked, whatToChange, studentObservations, written,
        rewritten
    });
    let mut sessions: Vec<WithReflections> = Vec::new();
    for (session, row) in listed.zip(written) {
        if sessions
            .last()
            .is_none_or(|last| last.session.id != session.id)
        {
            sessions.push(WithReflections {
                session,
                reflections: Vec::new(),
            });
        }
        if let (Some(last), Some(id), Some(teacherId), Some(createdAt), Some(updatedAt)) = (
            sessions.last_mut(),
            row.reflection,
            row.by,
            row.written,
            row.rewritten,
        ) {
            last.reflections.push(Reflection {
                id,
                teacherId,
                pdSessionId: last.session.id.clone(),
                moduleSlug: row.moduleSlug,
                whatWorked: row.whatWorked,
                whatToChange: row.whatToChange,
                studentObservations: row.studentObservations,
                createdAt,
                updatedAt,
            });
        }
    }
    Ok(Reply::ok(&sessions))
}

async fn hours(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "PdHours"))]
    struct Hours {
        totalMinutes: i64,
        totalHours: f64,
        sessionCount: i64,
    }
    let user = req.user()?;
    let row = sqlx::query!(
        r#"SELECT COALESCE(sum("durationMinutes"), 0) AS "minutes!", count(id) AS "sessions!"
           FROM "PDSession" WHERE "teacherId" = $1 AND NOT "isTemplate"
           HAVING ($4 OR EXISTS (
             SELECT 1 FROM "User" WHERE id = $1 AND role = $2 AND "sessionVersion" = $3))"#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled()
    )
    .fetch_optional(&req.app.db);
    let row = req.proven(row).await;
    let Some(row) = row.or_fail("Failed to calculate PD hours")? else {
        return Err(auth::invalid_token());
    };
    Ok(Reply::ok(&Hours {
        totalMinutes: row.minutes,
        totalHours: js::one_decimal(row.minutes as f64 / 60.0),
        sessionCount: row.sessions,
    }))
}

async fn reflections(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "PdReflectionSession"))]
    struct About {
        topic: String,
        date: Date,
    }
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "PdReflectionWithSession"))]
    struct WithSession {
        #[serde(flatten)]
        reflection: Reflection,
        pdSession: About,
    }
    let user = req.user()?;
    let found = sqlx::query!(
        r#"SELECT $4 OR EXISTS (SELECT 1 FROM "User" WHERE id = $1 AND role = $2
                                AND "sessionVersion" = $3) AS "live!",
                  array_agg(id) AS id, array_agg("pdSessionId") AS "pdSessionId",
                  array_agg("moduleSlug") AS "moduleSlug: Vec<Option<String>>",
                  array_agg("whatWorked") AS "whatWorked: Vec<Option<String>>",
                  array_agg("whatToChange") AS "whatToChange: Vec<Option<String>>",
                  array_agg("studentObservations") AS "studentObservations: Vec<Option<String>>",
                  array_agg("createdAt") AS "createdAt: Vec<Date>",
                  array_agg("updatedAt") AS "updatedAt: Vec<Date>",
                  array_agg(topic) AS topic, array_agg(date) AS "date: Vec<Date>"
           FROM (SELECT r.*, s.topic, s.date
                 FROM "PDReflection" r JOIN "PDSession" s ON s.id = r."pdSessionId"
                 WHERE r."teacherId" = $1 ORDER BY r."createdAt" DESC) r"#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled()
    )
    .fetch_one(&req.app.db);
    let found = req.proven_by(found, |found| found.live).await;
    let found = found.or_fail("Failed to fetch reflections")?;
    let about = rows!(found => About { topic, date });
    let reflections = rows!(found => Reflection {
        id, pdSessionId, moduleSlug, whatWorked, whatToChange, studentObservations, createdAt,
        updatedAt; teacherId: user.id.clone()
    });
    let reflections = reflections
        .zip(about)
        .map(|(reflection, pdSession)| WithSession {
            reflection,
            pdSession,
        });
    Ok(Reply::ok(&reflections.collect::<Vec<_>>()))
}

async fn create_session(req: Req) -> Answer<Session> {
    const FAILED: &str = "Failed to create PD session";
    let body = &req.body;
    let needed = ["date", "durationMinutes", "topic"];
    if needed.iter().any(|key| given(body, key).is_none()) {
        return refuse(400, "Date, duration, and topic are required");
    }
    let Ok(fields) = Fields::new(body, given) else {
        return refuse(500, FAILED);
    };
    let (user, now) = (req.user()?, Date::now().0);
    let made = sqlx::query_as!(
        Session,
        r#"INSERT INTO "PDSession"
             (id, "teacherId", date, "durationMinutes", topic, facilitator, notes, "actionItems",
              "relatedModuleSlugs", "createdAt", "updatedAt")
           SELECT $5, $1, $6, $7, $8, $9, $10, COALESCE($11::text::jsonb, 'null'),
                  COALESCE($12::text::jsonb, 'null'), $13, $13
           WHERE $4 OR EXISTS (
             SELECT 1 FROM "User" WHERE id = $1 AND role = $2 AND "sessionVersion" = $3)
           RETURNING id, "teacherId", date AS "date: Date", "durationMinutes", topic, facilitator,
                     notes, "actionItems"::text AS "actionItems: Json",
                     "relatedModuleSlugs"::text AS "relatedModuleSlugs: Json", "isTemplate",
                     "createdAt" AS "createdAt: Date", "updatedAt" AS "updatedAt: Date""#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled(),
        cuid(),
        fields.date.map(|date| date.0),
        fields.minutes,
        fields.topic,
        fields.facilitator,
        fields.notes,
        fields.actionItems,
        fields.relatedModuleSlugs,
        now
    );
    match req
        .proven(made.fetch_optional(&req.app.db))
        .await
        .or_fail(FAILED)?
    {
        Some(session) => Ok(Reply::json(201, &session)),
        // The session has ended, which the pipeline is about to find out.
        None => refuse(500, FAILED),
    }
}

/// Changes what the body says; an empty date, duration or topic says nothing.
async fn change_session(req: Req) -> Answer<Session> {
    const FAILED: &str = "Failed to update PD session";
    let user = req.user()?;
    let id = req.params.get("id");
    let Ok(fields) = Fields::new(&req.body, Js::get) else {
        // Whose session it is comes first.
        let found = sqlx::query_scalar!(
            r#"SELECT 1 AS "one!" FROM "PDSession" WHERE id = $1 AND "teacherId" = $2"#,
            id,
            user.id
        )
        .fetch_optional(&req.app.db);
        return match req.beside_session(found).await?.or_fail(FAILED)? {
            Some(_) => refuse(500, FAILED),
            None => refuse(404, NO_SESSION),
        };
    };
    let clears = |key| req.body.get(key).is_some_and(is_infinite);
    let changed = sqlx::query_as!(
        Session,
        r#"UPDATE "PDSession"
           SET date = COALESCE($6, date), "durationMinutes" = COALESCE($7, "durationMinutes"),
               topic = COALESCE($8, topic),
               facilitator = CASE WHEN $14 THEN NULL ELSE COALESCE($9, facilitator) END,
               notes = CASE WHEN $15 THEN NULL ELSE COALESCE($10, notes) END,
               "actionItems" = COALESCE($11::text::jsonb, "actionItems", 'null'),
               "relatedModuleSlugs" =
                 COALESCE($12::text::jsonb, "relatedModuleSlugs", 'null'),
               "updatedAt" = $13
           WHERE id = $5 AND "teacherId" = $1 AND ($4 OR EXISTS (
             SELECT 1 FROM "User" WHERE id = $1 AND role = $2 AND "sessionVersion" = $3))
           RETURNING id, "teacherId", date AS "date: Date", "durationMinutes", topic, facilitator,
                     notes, "actionItems"::text AS "actionItems: Json",
                     "relatedModuleSlugs"::text AS "relatedModuleSlugs: Json", "isTemplate",
                     "createdAt" AS "createdAt: Date", "updatedAt" AS "updatedAt: Date""#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled(),
        id,
        fields.date.map(|date| date.0),
        fields.minutes,
        fields.topic,
        fields.facilitator,
        fields.notes,
        fields.actionItems,
        fields.relatedModuleSlugs,
        Date::now().0,
        clears("facilitator"),
        clears("notes")
    );
    match req
        .proven(changed.fetch_optional(&req.app.db))
        .await
        .or_fail(FAILED)?
    {
        Some(session) => Ok(Reply::ok(&session)),
        None => refuse(404, NO_SESSION),
    }
}

/// Everybody's reflections on it go with it.
async fn delete_session(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "Success"))]
    struct Deleted {
        success: bool,
    }
    let user = req.user()?;
    let deleted = sqlx::query_scalar!(
        r#"DELETE FROM "PDSession" WHERE id = $5 AND "teacherId" = $1 AND ($4 OR EXISTS (
             SELECT 1 FROM "User" WHERE id = $1 AND role = $2 AND "sessionVersion" = $3))
           RETURNING id"#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled(),
        req.params.get("id")
    );
    match req
        .proven(deleted.fetch_optional(&req.app.db))
        .await
        .or_fail("Failed to delete PD session")?
    {
        Some(_) => Ok(Reply::ok(&Deleted { success: true })),
        None => refuse(404, NO_SESSION),
    }
}

async fn has_session(req: &Req, failed: &str) -> Result<bool, Stop> {
    let any = sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM "PDSession" WHERE "teacherId" = $1) AS "any!""#,
        req.user()?.id
    )
    .fetch_one(&req.app.db);
    req.beside_session(any).await?.or_fail(failed)
}

async fn reflect(req: Req) -> Answer<Reflection> {
    const FAILED: &str = "Failed to create reflection";
    let body = &req.body;
    let Some(session) = given(body, "pdSessionId") else {
        return refuse(400, "PD session ID is required");
    };
    let Some(session) = session.as_str() else {
        // Prisma reads an empty object as no condition, so any session of the
        // caller is found, and only then is the object no id to store.
        let any = matches!(session, Js::Obj(id) if id.is_empty());
        if any && !has_session(&req, FAILED).await? {
            return refuse(404, NO_SESSION);
        }
        return refuse(500, FAILED);
    };
    let keys = [
        "moduleSlug",
        "whatWorked",
        "whatToChange",
        "studentObservations",
    ];
    let texts = keys.map(|key| nullable(given(body, key)));
    let fits = texts.iter().all(Result::is_ok);
    let [module, worked, change, seen] = texts.map(Result::unwrap_or_default);
    let user = req.user()?;
    let made = sqlx::query_as!(
        Reflection,
        r#"WITH session AS (
             SELECT id FROM "PDSession" WHERE id = $5 AND "teacherId" = $1 AND ($4 OR EXISTS (
               SELECT 1 FROM "User" WHERE id = $1 AND role = $2 AND "sessionVersion" = $3)))
           INSERT INTO "PDReflection"
             (id, "teacherId", "pdSessionId", "moduleSlug", "whatWorked", "whatToChange",
              "studentObservations", "createdAt", "updatedAt")
           SELECT $6, $1, id, $7, $8, $9, $10, $11, $11 FROM session
           RETURNING id, "teacherId", "pdSessionId", "moduleSlug", "whatWorked", "whatToChange",
                     "studentObservations", "createdAt" AS "createdAt: Date",
                     "updatedAt" AS "updatedAt: Date""#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled(),
        session,
        // No id, no row: what does not fit is an error once the session is found.
        fits.then(cuid),
        module,
        worked,
        change,
        seen,
        Date::now().0
    );
    match req
        .proven(made.fetch_optional(&req.app.db))
        .await
        .or_fail(FAILED)?
    {
        Some(reflection) => Ok(Reply::json(201, &reflection)),
        None => refuse(404, NO_SESSION),
    }
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "BoardAuthor"))]
struct Author {
    id: String,
    name: String,
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "BoardPost"))]
struct Post {
    id: String,
    authorId: String,
    moduleSlug: Option<String>,
    title: Option<String>,
    content: String,
    isPinned: bool,
    parentId: Option<String>,
    createdAt: Date,
    updatedAt: Date,
    author: Author,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    replies: Option<Vec<Post>>,
}

/// The text of a post, trimmed. Empty is refused, and so is what is no text.
fn content<'a>(req: &'a Req, failed: &str) -> Result<&'a str, Stop> {
    match given(&req.body, "content") {
        None => refuse(400, NO_CONTENT),
        Some(Js::Str(text)) => match js::trim(text) {
            "" => refuse(400, NO_CONTENT),
            text => Ok(text),
        },
        Some(_) => refuse(500, failed),
    }
}

async fn create_post(req: Req) -> Answer<Post> {
    const FAILED: &str = "Failed to create post";
    let content = content(&req, FAILED)?;
    let (title, module) = (given(&req.body, "title"), given(&req.body, "moduleSlug"));
    let (Ok(title), Ok(module)) = (nullable(title), nullable(module)) else {
        return refuse(500, FAILED);
    };
    let (user, now) = (req.user()?, Date::now());
    let made = sqlx::query!(
        r#"WITH me AS (
             SELECT id, name FROM "User"
             WHERE id = $1 AND ($4 OR (role = $2 AND "sessionVersion" = $3))
           ), made AS (
             INSERT INTO "FacultyPost"
               (id, "authorId", title, content, "moduleSlug", "createdAt", "updatedAt")
             SELECT $5, id, $6, $7, $8, $9, $9 FROM me RETURNING id, "isPinned")
           SELECT made.id, made."isPinned", me.name FROM made, me"#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled(),
        cuid(),
        title,
        content,
        module,
        now.0
    );
    let Some(row) = req
        .proven(made.fetch_optional(&req.app.db))
        .await
        .or_fail(FAILED)?
    else {
        return refuse(500, FAILED);
    };
    Ok(Reply::json(
        201,
        &Post {
            id: row.id,
            authorId: user.id.clone(),
            moduleSlug: module.map(str::to_owned),
            title: title.map(str::to_owned),
            content: content.to_owned(),
            isPinned: row.isPinned,
            parentId: None,
            createdAt: now,
            updatedAt: now,
            author: Author {
                id: user.id.clone(),
                name: row.name,
            },
            replies: Some(Vec::new()),
        },
    ))
}

/// Answers a post, or an answer, which then no list shows.
async fn reply(req: Req) -> Answer<Post> {
    const FAILED: &str = "Failed to create reply";
    let content = content(&req, FAILED)?;
    let (user, now) = (req.user()?, Date::now());
    let made = sqlx::query!(
        r#"WITH me AS (
             SELECT id, name FROM "User"
             WHERE id = $1 AND ($4 OR (role = $2 AND "sessionVersion" = $3))
           ), made AS (
             INSERT INTO "FacultyPost"
               (id, "authorId", content, "parentId", "moduleSlug", "createdAt", "updatedAt")
             SELECT $5, me.id, $7, p.id, p."moduleSlug", $8, $8
             FROM me, "FacultyPost" p WHERE p.id = $6
             RETURNING id, "isPinned", "parentId", "moduleSlug")
           SELECT made.id, made."isPinned", made."parentId", made."moduleSlug", me.name
           FROM made, me"#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled(),
        // No id, no row: what cannot be stored is an error once the post is found.
        js::is_storable(content).then(cuid),
        req.params.get("id"),
        js::storable(content),
        now.0
    );
    let Some(row) = req
        .proven(made.fetch_optional(&req.app.db))
        .await
        .or_fail(FAILED)?
    else {
        return refuse(404, "Post not found");
    };
    Ok(Reply::json(
        201,
        &Post {
            id: row.id,
            authorId: user.id.clone(),
            moduleSlug: row.moduleSlug,
            title: None,
            content: content.to_owned(),
            isPinned: row.isPinned,
            parentId: row.parentId,
            createdAt: now,
            updatedAt: now,
            author: Author {
                id: user.id.clone(),
                name: row.name,
            },
            replies: None,
        },
    ))
}

async fn board(req: Req) -> Answer<Vec<Post>> {
    const FAILED: &str = "Failed to fetch posts";
    let module = req.query.get("moduleSlug").filter(|value| value.truthy());
    let module = match module.filter(|value| value.as_str() != Some("all")) {
        None => None,
        Some(value) => match js::to_string(value) {
            Some(text) => Some(text),
            None => return refuse(500, FAILED),
        },
    };
    // Posts newest first with the pinned ones on top, then replies oldest first.
    let rows = sqlx::query!(
        r#"WITH top AS (
             SELECT id FROM "FacultyPost"
             WHERE "parentId" IS NULL AND ($1::text IS NULL OR "moduleSlug" = $1))
           SELECT p.id, p."authorId", p."moduleSlug", p.title, p.content, p."isPinned", p."parentId",
                  p."createdAt" AS "createdAt: Date", p."updatedAt" AS "updatedAt: Date",
                  a.name AS author
           FROM "FacultyPost" p JOIN "User" a ON a.id = p."authorId"
           WHERE p.id IN (SELECT id FROM top) OR p."parentId" IN (SELECT id FROM top)
           ORDER BY p."parentId" IS NOT NULL,
                    CASE WHEN p."parentId" IS NULL THEN p."isPinned" END DESC,
                    CASE WHEN p."parentId" IS NULL THEN p."createdAt" END DESC,
                    p."createdAt" ASC"#,
        module
    )
    .fetch_all(&req.app.db);
    let rows = req.beside_session(rows).await?.or_fail(FAILED)?;
    let mut posts: Vec<Post> = Vec::new();
    for row in rows {
        let parent = row.parentId.clone();
        let post = Post {
            id: row.id,
            author: Author {
                id: row.authorId.clone(),
                name: row.author,
            },
            authorId: row.authorId,
            moduleSlug: row.moduleSlug,
            title: row.title,
            content: row.content,
            isPinned: row.isPinned,
            parentId: row.parentId,
            createdAt: row.createdAt,
            updatedAt: row.updatedAt,
            replies: parent.is_none().then(Vec::new),
        };
        match parent {
            None => posts.push(post),
            Some(id) => {
                let above = posts.iter_mut().find(|post| post.id == id);
                if let Some(replies) = above.and_then(|post| post.replies.as_mut()) {
                    replies.push(post);
                }
            }
        }
    }
    Ok(Reply::ok(&posts))
}
