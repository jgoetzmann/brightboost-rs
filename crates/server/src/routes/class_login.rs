//! `backend/src/routes/classLogin.ts`.

use std::sync::LazyLock;

use serde::Serialize;

use crate::auth::{self, Role, SessionAuth, User};
use crate::db::now_ms;
use crate::http::limit::ip_key;
use crate::http::reply::{Answer, OrFail, Reply, Stop, Typed, refuse};
use crate::http::route::{By, Req, Route, get, post};
use crate::js::{self, Js, Obj};
use crate::services::{audit, passwords};
use crate::zod::{Schema, object, string};

const PIN_LENGTH: usize = 4;

static SIGN_IN: LazyLock<Schema> = LazyLock::new(|| {
    object([
        ("courseId", string().min(1)),
        ("studentId", string().min(1)),
        ("pin", string().length(PIN_LENGTH, None).optional()),
    ])
});

pub fn routes() -> Vec<Route> {
    vec![
        get("/api/classes/by-code/:code", by_code).limit(|l| &l.class_discovery, By::Ip),
        // Wrong answers are counted twice: per address, and per child, so that a
        // PIN stays hard to guess from however many addresses.
        post("/api/auth/class-login", sign_in)
            .limit(|l| &l.class_login_ip, By::Ip)
            .limit(|l| &l.class_login_account, By::Request(child)),
    ]
}

/// The child a sign-in is about, or the address if it names none.
fn child(req: &Req) -> String {
    let text = |key| req.body.get(key).and_then(Js::as_str).unwrap_or_default();
    match (text("courseId"), text("studentId")) {
        ("", _) | (_, "") => format!("addr:{}", ip_key(&req.ip)),
        (course, student) => format!("class:{course}:{student}"),
    }
}

/// The roster a class code opens: children who sign in with an icon.
async fn by_code(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "ClassRosterStudent"))]
    struct Student {
        id: String,
        name: String,
        loginIcon: String,
        hasPin: bool,
    }
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "ClassRoster"))]
    struct Class {
        courseId: String,
        className: String,
        teacherName: String,
        defaultLanguage: String,
        students: Vec<Student>,
    }
    let code = req.params.get("code").to_uppercase();
    let rows = sqlx::query!(
        r#"SELECT c.id, c.name, c."defaultLanguage", t.name AS teacher,
                  s.id AS "student_id?", s.name AS "student_name?", s."loginIcon" AS "icon?",
                  s.pin AS "has_pin?"
           FROM "Course" c JOIN "User" t ON t.id = c."teacherId"
           LEFT JOIN "Enrollment" e ON e."courseId" = c.id
           LEFT JOIN LATERAL (
             SELECT id, name, "loginIcon", COALESCE("loginPin", '') <> '' AS pin
             FROM "User" WHERE id = e."studentId" OFFSET 0) s ON true
           WHERE c."joinCode" = $1"#,
        js::trim(&code)
    )
    .fetch_all(&req.app.db)
    .await
    .or_fail("Internal server error")?;
    let mut class = None;
    for row in rows {
        let class = class.get_or_insert_with(|| Class {
            courseId: row.id,
            className: row.name,
            teacherName: row.teacher,
            defaultLanguage: row.defaultLanguage,
            students: Vec::new(),
        });
        let icon = row.icon.filter(|icon| !icon.is_empty());
        if let (Some(id), Some(name), Some(icon)) = (row.student_id, row.student_name, icon) {
            class.students.push(Student {
                id,
                name,
                loginIcon: icon,
                hasPin: row.has_pin.unwrap_or_default(),
            });
        }
    }
    match class {
        Some(class) => Ok(Reply::ok(&class)),
        None => refuse(404, "Class not found"),
    }
}

/// A child signs in with the class code, their icon and, if they have one, a PIN.
async fn sign_in(req: Req) -> Answer<impl Typed> {
    /// No address: whoever holds the class code can ask, and a family's is half
    /// of its password sign-in (#872).
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "ClassLoginStudent"))]
    struct Student {
        id: String,
        name: String,
        role: String,
        loginIcon: Option<String>,
        level: String,
        xp: i32,
        streak: i32,
        avatarUrl: Option<String>,
        preferredLanguage: Option<String>,
        homeAccessEnabled: bool,
    }
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "SignedInToClass"))]
    struct SignedIn {
        message: &'static str,
        user: Student,
        token: String,
    }
    let Ok(asked) = SIGN_IN.parse(&req.body) else {
        return refuse(400, "Invalid request");
    };
    let text = |key| asked.get(key).and_then(Js::as_str).unwrap_or_default();
    let (course, student) = (text("courseId"), text("studentId"));
    let db = &req.app.db;
    let found = sqlx::query!(
        r#"SELECT u.id, u.name, u.role, u."sessionVersion", u."loginIcon",
                  COALESCE(u."loginPin", '') AS "pin!", u.level, u.xp, u.streak, u."avatarUrl",
                  u."preferredLanguage", u."homeAccessEnabled"
           FROM "Enrollment" e JOIN "User" u ON u.id = e."studentId"
           WHERE e."studentId" = $1 AND e."courseId" = $2 AND u."loginIcon" <> ''"#,
        student,
        course
    )
    .fetch_optional(db)
    .await?;
    let mut meta = Obj::default();
    meta.set("courseId", course);
    let Some(found) = found else {
        passwords::match_nobody().await?;
        meta.set("studentId", student);
        meta.set("reason", "not_found_or_no_icon");
        meta.set("ip", req.ip.as_str());
        audit::log(db, "CLASS_LOGIN_FAILED", None, meta).await;
        return refuse(401, "Student not found in class");
    };
    let auth = if found.pin.is_empty() {
        passwords::match_nobody().await?;
        SessionAuth::ClassCode
    } else if passwords::matches(text("pin"), &found.pin).await? {
        SessionAuth::ClassCodePin
    } else {
        meta.set("reason", "invalid_pin");
        meta.set("ip", req.ip.as_str());
        audit::log(db, "CLASS_LOGIN_FAILED", Some(&found.id), meta).await;
        return refuse(401, "Wrong PIN");
    };
    meta.set("ip", req.ip.as_str());
    audit::log(db, "CLASS_LOGIN", Some(&found.id), meta).await;
    let role = Role::parse(&found.role)
        .ok_or_else(|| Stop::Unexpected(format!("no such role: {}", found.role)))?;
    let user = User {
        id: found.id.clone(),
        role,
        auth: Some(auth),
        version: found.sessionVersion,
    };
    Ok(Reply::ok(&SignedIn {
        message: "Login successful",
        user: Student {
            id: found.id,
            name: found.name,
            role: found.role,
            loginIcon: found.loginIcon,
            level: found.level,
            xp: found.xp,
            streak: found.streak,
            avatarUrl: found.avatarUrl,
            preferredLanguage: found.preferredLanguage,
            homeAccessEnabled: found.homeAccessEnabled,
        },
        token: auth::issue(&user, &req.app.session_key, now_ms() / 1000),
    }))
}
