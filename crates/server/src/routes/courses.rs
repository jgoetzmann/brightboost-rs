//! `backend/src/routes/courses.ts`.

use std::sync::LazyLock;

use indexmap::IndexMap;
use serde::Serialize;

use super::schemas::{BANDS, parsed};
use crate::auth::Role;
use crate::db::{Date, Db, cuid, now_ms, transaction};
use crate::http::reply::{Answer, OrFail, Reply, Stop, Typed, refuse};
use crate::http::route::{Req, Route, delete, get, post, put};
use crate::js::{self, Js, Obj};
use crate::services::passwords;
use crate::zod::{Schema, array, enumeration, object, string};

const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// Days without a finish before a learner is suggested for a nudge.
const STALE_DAYS: i64 = 3;
/// A teacher may ask for up to this many instead.
const MAX_STALE_DAYS: f64 = 60.0;
const NO_COURSE: &str = "Course not found";
/// Fits the heading of a class page.
const NAME_MAX: usize = 200;
const CODE_MAX: usize = 50;
const STUDENT_NAME_MAX: usize = 100;
/// One emoji is up to four UTF-16 units, unless it is joined from several.
const ICON_MAX: usize = 4;
const PIN_LENGTH: usize = 4;
/// No I, O, 0 or 1: children read the code off a board.
const CODE_LETTERS: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
const CODE_LENGTH: usize = 6;

static COURSE: LazyLock<Schema> = LazyLock::new(|| {
    object([
        ("name", string().min(1).max(NAME_MAX)),
        ("defaultLanguage", enumeration(&["en", "es"]).optional()),
        ("gradeBand", enumeration(BANDS).optional()),
        // A parent is a teacher whose group is a home group.
        ("kind", enumeration(&["class", "home"]).optional()),
    ])
});
static JOIN: LazyLock<Schema> =
    LazyLock::new(|| object([("joinCode", string().min(1).max(CODE_MAX))]));
static NEW_STUDENTS: LazyLock<Schema> =
    LazyLock::new(|| with_icons("name", string().min(1).max(STUDENT_NAME_MAX)));
static ICONS: LazyLock<Schema> = LazyLock::new(|| with_icons("studentId", string().min(1)));

fn with_icons(key: &'static str, whom: Schema) -> Schema {
    let digits = |text: &str| text.len() == PIN_LENGTH && text.bytes().all(|b| b.is_ascii_digit());
    let pin = string().length(PIN_LENGTH, None).regex(digits, None);
    let student = object([
        (key, whom),
        ("icon", string().min(1).max(ICON_MAX)),
        ("pin", pin.optional()),
    ]);
    object([("students", array(student))])
}

pub fn routes() -> Vec<Route> {
    vec![
        get("/api/teacher/courses", list)
            .auth()
            .role(Role::Teacher)
            .reads(),
        post("/api/teacher/courses", create)
            .auth()
            .role(Role::Teacher)
            .reads(),
        get("/api/teacher/courses/:courseId", detail)
            .auth()
            .role(Role::Teacher)
            .reads(),
        get("/api/teacher/courses/:courseId/attention", attention)
            .auth()
            .role(Role::Teacher)
            .reads(),
        put("/api/teacher/courses/:courseId", rename)
            .auth()
            .role(Role::Teacher)
            .reads(),
        delete("/api/teacher/courses/:courseId", remove)
            .auth()
            .role(Role::Teacher)
            .reads(),
        post("/api/student/join-course", join)
            .auth()
            .role(Role::Student)
            .reads(),
        get("/api/student/courses", of_student)
            .auth()
            .role(Role::Student)
            .reads(),
        post("/api/teacher/courses/:courseId/add-students", add_students)
            .auth()
            .role(Role::Teacher)
            .reads(),
        post("/api/teacher/courses/:courseId/setup-icons", set_icons)
            .auth()
            .role(Role::Teacher)
            .reads(),
        get("/api/teacher/courses/:courseId/login-cards", login_cards)
            .auth()
            .role(Role::Teacher)
            .reads(),
    ]
}

async fn list(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "TeacherCourse"))]
    struct Course {
        id: String,
        name: String,
        joinCode: String,
        kind: String,
        enrollmentCount: i64,
        createdAt: Date,
    }
    let user = req.user()?;
    let courses = sqlx::query_as!(
        Course,
        r#"SELECT id, name, "joinCode", kind,
                  (SELECT count(*) FROM "Enrollment" e WHERE e."courseId" = c.id)
                    AS "enrollmentCount!",
                  "createdAt" AS "createdAt: Date"
           FROM "Course" c WHERE "teacherId" = $1 AND ($4 OR EXISTS (
             SELECT 1 FROM "User" WHERE id = $1 AND role = $2 AND "sessionVersion" = $3))
           ORDER BY c."createdAt" DESC"#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled()
    )
    .fetch_all(&req.app.db);
    Ok(Reply::ok(&req.proven(courses).await?))
}

async fn detail(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "CourseStudent"))]
    struct Student {
        id: String,
        name: String,
        email: Option<String>,
        enrolledAt: Date,
        homeAccessEnabled: bool,
        canInviteHomeAccess: bool,
    }
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "CourseDetail"))]
    struct Course {
        id: String,
        name: String,
        joinCode: String,
        gradeBand: String,
        kind: String,
        enrollmentCount: usize,
        students: Vec<Student>,
        createdAt: Date,
    }
    // The lateral join keeps the roster in the order its rows are stored, which
    // is the order Node lists it in.
    let user = req.user()?;
    let rows = sqlx::query!(
        r#"SELECT c.id, c.name, c."joinCode", c."gradeBand", c.kind,
                  c."createdAt" AS "createdAt: Date",
                  s.id AS "student?", s.name AS "studentName?", s.email AS "email?",
                  e."enrolledAt" AS "enrolledAt?: Date",
                  s."homeAccessEnabled" AS "homeAccess?",
                  (s.role = 'student' AND s.email IS NULL AND s.password IS NULL
                   AND NOT s."homeAccessEnabled") IS TRUE AS "canInvite!"
           FROM "Course" c
           LEFT JOIN "Enrollment" e ON e."courseId" = c.id
           LEFT JOIN LATERAL (
             SELECT id, name, email, role, password, "homeAccessEnabled"
             FROM "User" WHERE id = e."studentId" OFFSET 0) s ON true
           WHERE c.id = $1 AND c."teacherId" = $2 AND ($5 OR EXISTS (
             SELECT 1 FROM "User" WHERE id = $2 AND role = $3 AND "sessionVersion" = $4))"#,
        req.params.get("courseId"),
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled()
    )
    .fetch_all(&req.app.db);
    let rows = req.proven(rows).await?;
    let mut course: Option<Course> = None;
    for row in rows {
        let course = course.get_or_insert_with(|| Course {
            id: row.id,
            name: row.name,
            joinCode: row.joinCode,
            gradeBand: row.gradeBand,
            kind: row.kind,
            enrollmentCount: 0,
            students: Vec::new(),
            createdAt: row.createdAt,
        });
        if let (Some(id), Some(name), Some(enrolledAt)) =
            (row.student, row.studentName, row.enrolledAt)
        {
            course.enrollmentCount += 1;
            course.students.push(Student {
                id,
                name,
                email: row.email,
                enrolledAt,
                homeAccessEnabled: row.homeAccess.unwrap_or_default(),
                canInviteHomeAccess: row.canInvite,
            });
        }
    }
    match course {
        Some(course) => Ok(Reply::ok(&course)),
        None => refuse(404, NO_COURSE),
    }
}

/// Learners with something begun and left for days, longest first.
async fn attention(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "IdleStudent"))]
    struct Learner {
        studentId: String,
        studentName: String,
        moduleSlug: String,
        activityId: String,
        lastActiveAt: Date,
        daysSinceActive: i64,
        inProgressCount: u32,
    }
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "CourseAttention"))]
    struct Attention {
        staleDays: i64,
        students: Vec<Learner>,
    }
    let (db, user) = (&req.app.db, req.user()?);
    let roster = sqlx::query_scalar!(
        r#"SELECT ARRAY(SELECT "studentId" FROM "Enrollment" e WHERE e."courseId" = c.id)
                    AS "students!"
           FROM "Course" c WHERE id = $1 AND "teacherId" = $2 AND ($5 OR EXISTS (
             SELECT 1 FROM "User" WHERE id = $2 AND role = $3 AND "sessionVersion" = $4))"#,
        req.params.get("courseId"),
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled()
    )
    .fetch_optional(db);
    let Some(roster) = req.proven(roster).await? else {
        return refuse(404, NO_COURSE);
    };
    let asked = js::to_number(req.query.get("staleDays"))
        .ok_or_else(|| Stop::Unexpected("staleDays is an object that is no text".to_owned()))?;
    let stale_days = if (1.0..=MAX_STALE_DAYS).contains(&asked) {
        asked.floor() as i64
    } else {
        STALE_DAYS
    };
    let now = now_ms();
    let stale = if roster.is_empty() {
        Vec::new()
    } else {
        sqlx::query!(
            r#"SELECT p."studentId", p."moduleSlug", p."activityId",
                      p."updatedAt" AS "updatedAt: Date",
                      (SELECT name FROM "User" u WHERE u.id = p."studentId") AS "name?"
               FROM "Progress" p
               WHERE p."studentId" = ANY($1) AND p.status = 'IN_PROGRESS' AND p."updatedAt" < $2
               ORDER BY p."updatedAt" ASC"#,
            &roster,
            Date::from_ms(now - stale_days * DAY_MS).0
        )
        .fetch_all(db)
        .await?
    };
    let mut students: IndexMap<String, Learner> = IndexMap::new();
    for row in stale {
        students
            .entry(row.studentId.clone())
            .and_modify(|learner| learner.inProgressCount += 1)
            .or_insert_with(|| Learner {
                studentId: row.studentId,
                studentName: row.name.unwrap_or_default(),
                moduleSlug: row.moduleSlug,
                activityId: row.activityId,
                lastActiveAt: row.updatedAt,
                daysSinceActive: (now - row.updatedAt.ms()).div_euclid(DAY_MS),
                inProgressCount: 1,
            });
    }
    Ok(Reply::ok(&Attention {
        staleDays: stale_days,
        students: students.into_values().collect(),
    }))
}

async fn of_student(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "StudentCourse"))]
    struct Enrolled {
        courseId: String,
        courseName: String,
        gradeBand: String,
        kind: String,
        enrolledAt: Date,
    }
    let user = req.user()?;
    let courses = sqlx::query_as!(
        Enrolled,
        r#"SELECT c.id AS "courseId!", c.name AS "courseName!", c."gradeBand" AS "gradeBand!",
                  c.kind AS "kind!", e."enrolledAt" AS "enrolledAt: Date"
           FROM "Enrollment" e
           LEFT JOIN LATERAL (
             SELECT id, name, "gradeBand", kind FROM "Course"
             WHERE id = e."courseId" OFFSET 0) c ON true
           WHERE e."studentId" = $1 AND ($4 OR EXISTS (
             SELECT 1 FROM "User" WHERE id = $1 AND role = $2 AND "sessionVersion" = $3))"#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled()
    )
    .fetch_all(&req.app.db);
    Ok(Reply::ok(&req.proven(courses).await?))
}

async fn login_cards(req: Req) -> Answer<impl Typed> {
    const FAILED: &str = "Internal server error";
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "LoginCard"))]
    struct Card {
        name: String,
        icon: String,
        hasPin: bool,
    }
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "LoginCards"))]
    struct Cards {
        className: String,
        joinCode: String,
        defaultLanguage: String,
        cards: Vec<Card>,
    }
    let user = req.user()?;
    let rows = sqlx::query!(
        r#"SELECT c.name, c."joinCode", c."defaultLanguage",
                  s.name AS "student?", s."loginIcon" AS "icon?",
                  (s."loginPin" <> '') IS TRUE AS "hasPin!"
           FROM "Course" c
           LEFT JOIN "Enrollment" e ON e."courseId" = c.id
           LEFT JOIN LATERAL (
             SELECT name, "loginIcon", "loginPin" FROM "User"
             WHERE id = e."studentId" OFFSET 0) s ON true
           WHERE c.id = $1 AND c."teacherId" = $2 AND ($5 OR EXISTS (
             SELECT 1 FROM "User" WHERE id = $2 AND role = $3 AND "sessionVersion" = $4))"#,
        req.params.get("courseId"),
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled()
    )
    .fetch_all(&req.app.db);
    let rows = req.proven(rows).await.or_fail(FAILED)?;
    let mut out: Option<Cards> = None;
    for row in rows {
        let class = out.get_or_insert_with(|| Cards {
            className: row.name,
            joinCode: row.joinCode,
            defaultLanguage: row.defaultLanguage,
            cards: Vec::new(),
        });
        if let (Some(name), Some(icon)) = (row.student, row.icon.filter(|i| !i.is_empty())) {
            class.cards.push(Card {
                name,
                icon,
                hasPin: row.hasPin,
            });
        }
    }
    match out {
        Some(cards) => Ok(Reply::ok(&cards)),
        None => refuse(404, NO_COURSE),
    }
}

fn join_code() -> Result<String, Stop> {
    let mut random = [0; CODE_LENGTH];
    getrandom::fill(&mut random).map_err(|cause| Stop::Unexpected(cause.to_string()))?;
    // 256 is a multiple of 32, so no letter is likelier than another.
    let letter = |byte: &u8| char::from(CODE_LETTERS[usize::from(*byte) % CODE_LETTERS.len()]);
    Ok(random.iter().map(letter).collect())
}

async fn create(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "NewCourse"))]
    struct Course {
        id: String,
        name: String,
        joinCode: String,
        gradeBand: String,
        kind: String,
        enrollmentCount: i32,
        createdAt: Date,
    }
    let body = parsed(&COURSE, &req.body)?;
    let or = |key, default| body.get(key).and_then(Js::as_str).unwrap_or(default);
    let user = req.user()?;
    let made = sqlx::query_as!(
        Course,
        r#"INSERT INTO "Course"
             (id, name, "joinCode", "teacherId", "gradeBand", kind, "defaultLanguage",
              "createdAt", "updatedAt")
           SELECT $5, $6, $7, $1, $8, $9, $10, $11, $11
           WHERE $4 OR EXISTS (
             SELECT 1 FROM "User" WHERE id = $1 AND role = $2 AND "sessionVersion" = $3)
           RETURNING id, name, "joinCode", "gradeBand", kind, 0 AS "enrollmentCount!",
                     "createdAt" AS "createdAt: Date""#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled(),
        cuid(),
        or("name", ""),
        join_code()?,
        or("gradeBand", "k2"),
        or("kind", "class"),
        or("defaultLanguage", "en"),
        Date::now().0
    );
    let Some(course) = req.proven(made.fetch_optional(&req.app.db)).await? else {
        // The pipeline refuses the session, which is why nothing was made.
        return Err(Stop::Unexpected("nobody to own the class".to_owned()));
    };
    let mut event = Obj::new();
    event.set("class_id", course.id.as_str());
    event.set("grade_band", course.gradeBand.as_str());
    event.set("group_kind", course.kind.as_str());
    req.app.analytics.track(&user.id, "class_created", event);
    Ok(Reply::json(201, &course))
}

async fn rename(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "RenamedCourse"))]
    struct Course {
        id: String,
        name: String,
        joinCode: String,
        enrollmentCount: i64,
        createdAt: Date,
    }
    let body = parsed(&COURSE, &req.body)?;
    let user = req.user()?;
    let renamed = sqlx::query_as!(
        Course,
        r#"UPDATE "Course" c SET name = $6, "updatedAt" = $7
           WHERE c.id = $5 AND c."teacherId" = $1 AND ($4 OR EXISTS (
             SELECT 1 FROM "User" WHERE id = $1 AND role = $2 AND "sessionVersion" = $3))
           RETURNING c.id, c.name, c."joinCode",
                     (SELECT count(*) FROM "Enrollment" e WHERE e."courseId" = c.id)
                       AS "enrollmentCount!",
                     c."createdAt" AS "createdAt: Date""#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled(),
        req.params.get("courseId"),
        body.get("name").and_then(Js::as_str).map(js::storable),
        // No time is an error, but only once the class is found.
        body.is_storable().then(|| Date::now().0)
    );
    match req.proven(renamed.fetch_optional(&req.app.db)).await? {
        Some(course) => Ok(Reply::ok(&course)),
        None => refuse(404, NO_COURSE),
    }
}

/// A class of the caller's own.
pub struct Owned {
    id: String,
    defaultLanguage: String,
}

/// The class in the path, if the caller teaches it.
pub async fn owned(req: &Req) -> Result<Option<Owned>, Stop> {
    let course = sqlx::query_as!(
        Owned,
        r#"SELECT id, "defaultLanguage" FROM "Course" WHERE id = $1 AND "teacherId" = $2"#,
        req.params.get("courseId"),
        req.user()?.id
    );
    req.read(course.fetch_optional(&req.app.db)).await
}

/// Deletes a class nobody has made anything in. Attempts and creations stop it,
/// those handed in at this moment included.
async fn remove(req: Req) -> Answer<impl Typed> {
    let Some(course) = owned(&req).await? else {
        return refuse(404, NO_COURSE);
    };
    let (db, teacher) = (&req.app.db, &req.user()?.id);
    match delete_all(db, &course.id, teacher).await {
        Ok(()) => {}
        Err(sqlx::Error::RowNotFound) => return refuse(404, NO_COURSE),
        Err(sqlx::Error::Database(error)) if error.is_foreign_key_violation() => {
            let work = sqlx::query_scalar!(
                r#"SELECT EXISTS (
                     SELECT 1 FROM "Course" c WHERE c.id = $1 AND c."teacherId" = $2 AND (
                       EXISTS (SELECT 1 FROM "Creation" m WHERE m."courseId" = c.id)
                       OR EXISTS (
                         SELECT 1 FROM "BenchmarkAssignment" b
                         JOIN "BenchmarkAttempt" a ON a."assignmentId" = b.id
                         WHERE b."courseId" = c.id))) AS "work!""#,
                course.id,
                teacher
            )
            .fetch_one(db)
            .await?;
            return refuse(
                409,
                if work {
                    "class_has_learning_records"
                } else {
                    "class_changed_retry"
                },
            );
        }
        Err(error) => return Err(error.into()),
    }
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "Message"))]
    struct Deleted {
        message: &'static str,
    }
    Ok(Reply::ok(&Deleted {
        message: "Course deleted",
    }))
}

/// The class and what hangs on it; `RowNotFound` if it was gone already.
///
/// Accepting a home invitation locks the enrollment before the invitation, so an
/// invitation is touched only after the enrollments are gone (#872).
async fn delete_all(db: &Db, course: &str, teacher: &str) -> Result<(), sqlx::Error> {
    transaction(db, async |tx| {
        sqlx::query!(
            r#"DELETE FROM "PulseResponse" WHERE "courseId" = $1"#,
            course
        )
        .execute(&mut *tx)
        .await?;
        sqlx::query!(r#"DELETE FROM "Enrollment" WHERE "courseId" = $1"#, course)
            .execute(&mut *tx)
            .await?;
        sqlx::query!(r#"DELETE FROM "Assignment" WHERE "courseId" = $1"#, course)
            .execute(&mut *tx)
            .await?;
        sqlx::query!(
            r#"DELETE FROM "BenchmarkAssignment" b WHERE "courseId" = $1
           AND NOT EXISTS (SELECT 1 FROM "BenchmarkAttempt" a WHERE a."assignmentId" = b.id)"#,
            course
        )
        .execute(&mut *tx)
        .await?;
        let gone = sqlx::query!(
            r#"DELETE FROM "Course" WHERE id = $1 AND "teacherId" = $2"#,
            course,
            teacher
        )
        .execute(&mut *tx)
        .await?;
        if gone.rows_affected() == 0 {
            return Err(sqlx::Error::RowNotFound);
        }
        // No emailed link outlives the class it came from.
        sqlx::query!(
            r#"UPDATE "HomeAccessInvite" SET "revokedAt" = $2
           WHERE "courseId" = $1 AND "usedAt" IS NULL AND "revokedAt" IS NULL"#,
            course,
            Date::now().0
        )
        .execute(&mut *tx)
        .await?;
        Ok(())
    })
    .await
}

async fn join(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "JoinedCourse"))]
    struct Joined {
        message: &'static str,
        courseId: String,
        courseName: String,
    }
    let body = parsed(&JOIN, &req.body)?;
    let user = req.user()?;
    // Two joins at once both try, and the second fails on the unique pair.
    let found = sqlx::query!(
        r#"WITH course AS (
             SELECT c.id, c.name, EXISTS (
               SELECT 1 FROM "Enrollment" e WHERE e."studentId" = $1 AND e."courseId" = c.id
             ) AS already
             FROM "Course" c WHERE c."joinCode" = $5 AND ($4 OR EXISTS (
               SELECT 1 FROM "User" WHERE id = $1 AND role = $2 AND "sessionVersion" = $3))
           ), joined AS (
             INSERT INTO "Enrollment" (id, "studentId", "courseId", "enrolledAt")
             SELECT $6, $1, id, $7 FROM course WHERE NOT already
           )
           SELECT id, name, already AS "already!" FROM course"#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled(),
        body.get("joinCode").and_then(Js::as_str),
        cuid(),
        Date::now().0
    );
    let Some(course) = req.proven(found.fetch_optional(&req.app.db)).await? else {
        return refuse(404, "Invalid join code");
    };
    if course.already {
        return Ok(Reply::ok(&Joined {
            message: "Already enrolled",
            courseId: course.id,
            courseName: course.name,
        }));
    }
    let mut event = Obj::new();
    event.set("class_id", course.id.as_str());
    event.set("join_method", "class_code");
    let analytics = &req.app.analytics;
    analytics.track(&user.id, "student_joined_class", event);
    Ok(Reply::json(
        201,
        &Joined {
            message: "Enrolled successfully",
            courseId: course.id,
            courseName: course.name,
        },
    ))
}

/// A child in a list a teacher sent, with the PIN hashed.
struct Child<'a> {
    /// A name or an id.
    whom: &'a str,
    icon: &'a str,
    pin: Option<String>,
}

/// Hashes the PINs of a class together: one takes a core for 50 ms.
async fn children<'a>(key: &str, body: &'a Js) -> Result<Vec<Child<'a>>, Stop> {
    let all = body
        .get("students")
        .and_then(Js::as_arr)
        .unwrap_or_default();
    let hashes = all.iter().map(|child| {
        let pin = child.get("pin").and_then(Js::as_str).map(str::to_owned);
        pin.map(|pin| tokio::spawn(async move { passwords::hash(&pin).await }))
    });
    let mut out = Vec::with_capacity(all.len());
    for (child, hash) in all.iter().zip(hashes.collect::<Vec<_>>()) {
        let text = |key| child.get(key).and_then(Js::as_str).unwrap_or_default();
        let pin = match hash {
            Some(hash) => Some(
                hash.await
                    .map_err(|cause| Stop::Unexpected(cause.to_string()))??,
            ),
            None => None,
        };
        out.push(Child {
            whom: text(key),
            icon: text("icon"),
            pin,
        });
    }
    Ok(out)
}

/// Accounts for children who sign in with an icon. Not one transaction: those
/// before one that fails stay, and the teacher sees them.
async fn add_students(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "AddedStudent"))]
    struct Added<'a> {
        id: String,
        name: &'a str,
        icon: &'a str,
    }
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "AddedStudents"))]
    struct AllAdded<'a> {
        message: &'static str,
        students: Vec<Added<'a>>,
    }
    let body = parsed(&NEW_STUDENTS, &req.body)?;
    let Some(course) = owned(&req).await? else {
        return refuse(404, NO_COURSE);
    };
    let db = &req.app.db;
    let mut students = Vec::new();
    for child in children("name", &body).await? {
        let (id, now) = (cuid(), Date::now().0);
        sqlx::query!(
            r#"INSERT INTO "User"
                 (id, name, role, "loginIcon", "loginPin", "preferredLanguage", "accountMode",
                  "homeAccessEnabled", "createdAt", "updatedAt")
               VALUES ($1, $2, 'student', $3, $4, $5, 'CLASS_CODE_ONLY', false, $6, $6)"#,
            id,
            child.whom,
            child.icon,
            child.pin,
            course.defaultLanguage,
            now
        )
        .execute(db)
        .await?;
        sqlx::query!(
            r#"INSERT INTO "Enrollment" (id, "studentId", "courseId", "enrolledAt")
               VALUES ($1, $2, $3, $4)"#,
            cuid(),
            id,
            course.id,
            now
        )
        .execute(db)
        .await?;
        students.push(Added {
            id,
            name: child.whom,
            icon: child.icon,
        });
    }
    Ok(Reply::json(
        201,
        &AllAdded {
            message: "Students created",
            students,
        },
    ))
}

/// New icons, and new PINs where given. Whoever is not in the class is passed
/// over, and counted all the same.
async fn set_icons(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "UpdatedIcons"))]
    struct Updated {
        message: &'static str,
        count: usize,
    }
    let body = parsed(&ICONS, &req.body)?;
    let Some(course) = owned(&req).await? else {
        return refuse(404, NO_COURSE);
    };
    let children = children("studentId", &body).await?;
    for child in &children {
        // What Postgres refuses is an error only for a child of this class.
        if !js::is_storable(child.icon) {
            let is_here = sqlx::query_scalar!(
                r#"SELECT EXISTS (SELECT 1 FROM "Enrollment"
                                  WHERE "studentId" = $1 AND "courseId" = $2) AS "is_here!""#,
                child.whom,
                course.id
            );
            if !is_here.fetch_one(&req.app.db).await? {
                continue;
            }
        }
        sqlx::query!(
            r#"UPDATE "User" SET "loginIcon" = $3, "preferredLanguage" = $4,
                      "loginPin" = COALESCE($5, "loginPin"), "updatedAt" = $6
               WHERE id = $1 AND EXISTS (
                 SELECT 1 FROM "Enrollment" WHERE "studentId" = $1 AND "courseId" = $2)"#,
            child.whom,
            course.id,
            child.icon,
            course.defaultLanguage,
            child.pin,
            Date::now().0
        )
        .execute(&req.app.db)
        .await?;
    }
    Ok(Reply::ok(&Updated {
        message: "Icons updated",
        count: children.len(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_join_code_can_be_read_off_a_board() -> Result<(), Stop> {
        for _ in 0..200 {
            let code = join_code()?;
            assert_eq!(code.len(), 6);
            assert!(!code.contains(['I', 'O', '0', '1']), "{code}");
        }
        Ok(())
    }
}
