//! `backend/src/routes/profile.ts`. The pipeline withholds the family's address
//! from a classroom session.

use std::sync::LazyLock;

use serde::Serialize;

use super::schemas::{self, name, safe_string};
use crate::auth;
use crate::db::Date;
use crate::http::reply::{Answer, OrFail, Reply, Typed, refuse};
use crate::http::route::{By, Req, Route, get, post};
use crate::js::{Js, Obj};
use crate::services::audit;
use crate::zod::{Schema, first_message, object};

pub fn routes() -> Vec<Route> {
    vec![
        get("/api/profile", own).auth().reads(),
        get("/api/users/:id", of_user).auth().reads(),
        post("/api/edit-profile", edit)
            .auth()
            .limit(|l| &l.sensitive_ops, By::Ip),
    ]
}

/// `text || undefined`.
fn present(text: Option<String>) -> Option<String> {
    text.filter(|t| !t.is_empty())
}

async fn own(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "OwnProfile"))]
    struct Profile {
        id: String,
        name: String,
        email: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        school: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        subject: Option<String>,
        role: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        avatar: Option<String>,
        created_at: Date,
        homeAccessEnabled: bool,
        #[cfg_attr(test, ts(type = "AccountMode"))]
        accountMode: String,
    }
    let user = req.user()?;
    let user = sqlx::query!(
        r#"SELECT id, name, email, school, subject, role, "avatarUrl",
                  "createdAt" AS "createdAt: Date", "homeAccessEnabled",
                  "accountMode"::text AS "accountMode!"
           FROM "User" WHERE id = $1 AND ($4 OR role = $2 AND "sessionVersion" = $3)"#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled()
    )
    .fetch_optional(&req.app.db);
    let user = req.proven(user).await.or_fail("Internal server error")?;
    let Some(user) = user else {
        return refuse(404, "User not found");
    };
    Ok(Reply::ok(&Profile {
        id: user.id,
        name: user.name,
        email: user.email,
        school: present(user.school),
        subject: present(user.subject),
        role: user.role,
        avatar: present(user.avatarUrl),
        created_at: user.createdAt,
        homeAccessEnabled: user.homeAccessEnabled,
        accountMode: user.accountMode,
    }))
}

async fn of_user(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "UserProfile"))]
    struct Profile {
        id: String,
        name: String,
        email: Option<String>,
        role: String,
        school: Option<String>,
        subject: Option<String>,
        avatar: Option<String>,
        created_at: Date,
    }
    let id = req.params.get("id");
    if !schemas::ID.accepts(id) {
        return refuse(400, "Invalid user ID format");
    }
    let db = &req.app.db;
    // Resolved before the target is looked up, so a refused caller learns
    // nothing about the id.
    let may_read = auth::may_read_student(db, req.user()?, id).await;
    if !may_read.or_fail("Internal server error")? {
        return refuse(403, "Forbidden");
    }
    let user = req.user()?;
    let user = sqlx::query_as!(
        Profile,
        r#"SELECT id, name, email, role, school, subject, "avatarUrl" AS avatar,
                  "createdAt" AS "created_at: Date"
           FROM "User" WHERE id = $1 AND ($5 OR EXISTS (
             SELECT 1 FROM "User" WHERE id = $2 AND role = $3 AND "sessionVersion" = $4))"#,
        id,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled()
    )
    .fetch_optional(db);
    let user = req.proven(user).await.or_fail("Internal server error")?;
    match user {
        Some(user) => Ok(Reply::ok(&user)),
        None => refuse(404, "User not found"),
    }
}

static EDIT: LazyLock<Schema> = LazyLock::new(|| {
    object([
        ("name", name().optional()),
        (
            "school",
            safe_string()
                .max_msg(100, "School name too long")
                .optional(),
        ),
        (
            "subject",
            safe_string()
                .max_msg(100, "Subject name too long")
                .optional(),
        ),
    ])
});

async fn edit(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "EditedProfile"))]
    struct Profile<'a> {
        id: &'a str,
        name: String,
        email: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        school: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        subject: Option<String>,
        role: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        avatar: Option<String>,
        created_at: Date,
    }
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "ProfileEdited"))]
    struct Body<'a> {
        success: bool,
        user: Profile<'a>,
    }
    let edit = match EDIT.parse(&req.body) {
        Ok(edit) => edit,
        Err(issues) => return refuse(400, first_message(&issues)),
    };
    let text = |key| edit.get(key).and_then(Js::as_str);
    let fields = edit.as_obj().into_iter().flat_map(Obj::iter);
    let fields: Vec<Js> = fields.map(|(key, _)| key.as_str().into()).collect();
    let (db, id) = (&req.app.db, &req.user()?.id);
    let user = sqlx::query!(
        r#"UPDATE "User" SET name = COALESCE($2, name), school = COALESCE($3, school),
                  subject = COALESCE($4, subject),
                  "updatedAt" = CASE WHEN $6 THEN "updatedAt" ELSE $5 END
           WHERE id = $1
           RETURNING name, email, school, subject, role, "avatarUrl",
                     "createdAt" AS "createdAt: Date""#,
        id,
        text("name"),
        text("school"),
        text("subject"),
        Date::now() as Date,
        fields.is_empty()
    )
    .fetch_one(db)
    .await
    .or_fail("Internal server error")?;
    let meta = Obj::from_iter([("updatedFields", Js::Arr(fields))]);
    audit::log(db, "PROFILE_UPDATE", Some(id), meta).await;
    Ok(Reply::ok(&Body {
        success: true,
        user: Profile {
            id,
            name: user.name,
            email: user.email,
            school: present(user.school),
            subject: present(user.subject),
            role: user.role,
            avatar: present(user.avatarUrl),
            created_at: user.createdAt,
        },
    }))
}
