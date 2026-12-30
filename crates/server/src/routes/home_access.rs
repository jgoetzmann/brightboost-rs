//! `backend/src/routes/homeAccess.ts`: the sign-in for home, as far as it needs a
//! session (#872). The routes of the emailed proof are in `auth`.

use serde::Serialize;

use super::schemas;
use crate::auth::{Role, SessionAuth, User};
use crate::db::Date;
use crate::http::reply::{Answer, OrFail, Reply, Stop, Typed, refuse};
use crate::http::route::{By, Req, Route, post};
use crate::js::{Js, Obj};
use crate::services::audit;
use crate::services::home_access::{Change, Ground, Holder, Home, asked, discard, invite};

const WRONG_PASSWORD: &str = "invalid_current_password";
const FAILED: &str = "Internal server error";

pub fn routes() -> Vec<Route> {
    vec![
        post("/api/auth/home-access/enable", enable),
        post(
            "/api/teacher/courses/:courseId/students/:studentId/home-access/invite",
            send_invite,
        )
        .auth()
        .limit(|l| &l.sensitive_ops, By::Ip)
        .reads(),
        post("/api/auth/home-access/credentials", change)
            .auth()
            .limit(|l| &l.sensitive_ops, By::Ip)
            .reads(),
    ]
}

/// Any session of a child could once set an account's address and password here.
/// Everyone who still asks is told that it is gone.
async fn enable(_: Req) -> Answer {
    refuse(410, "home_access_enable_removed")
}

/// Exactly this role, not staff, and a session that began with a password.
fn signed_in_as(role: Role, user: &User) -> Result<(), Stop> {
    if user.role != role {
        return refuse(403, "forbidden");
    }
    if user.auth != Some(SessionAuth::Password) {
        return refuse(403, "reauthentication_required");
    }
    Ok(())
}

fn or_fail<T>(done: Result<Result<T, sqlx::Error>, Stop>) -> Result<T, Stop> {
    done?.or_fail(FAILED)
}

/// A teacher, or the parent who keeps a home group, invites an adult to set up a
/// sign-in for a child of theirs, and gives their own password again to do it.
async fn send_invite(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "HomeAccessInviteSent"))]
    struct Sent {
        ok: bool,
        expiresAt: Date,
    }
    let teacher = req.user()?;
    signed_in_as(Role::Teacher, teacher)?;
    let (course, student) = (req.params.get("courseId"), req.params.get("studentId"));
    if !schemas::ID.accepts(course) || !schemas::ID.accepts(student) {
        return refuse(400, "Invalid ID format");
    }
    let asked = asked(&req.body)?;
    let db = &req.app.db;
    let ground = req.beside_session(Ground::find(db, &teacher.id, course, student));
    let ground = or_fail(ground.await)?;
    let mut meta = Obj::new();
    meta.set("studentId", student);
    let ground = match ground {
        Some(ground) if ground.proven_by(&asked.password).await? => ground,
        _ => {
            meta.set("reason", WRONG_PASSWORD);
            meta.set("ip", req.ip.as_str());
            audit::log(db, "HOME_ACCESS_INVITE_DENIED", Some(&teacher.id), meta).await;
            return refuse(403, WRONG_PASSWORD);
        }
    };
    let issued = invite(db, ground, &teacher.id, student, &asked.adult).await?;
    let link = format!(
        "{}/home-access/accept#token={}",
        req.app.config.frontend_url, issued.token
    );
    let mail = &req.app.mail;
    if !mail
        .home_access_invite(&asked.adult, &link, &issued.child)
        .await
    {
        discard(db, &issued).await?;
        return refuse(503, "mail_unavailable");
    }
    meta.set("courseId", course);
    meta.set("adultEmail", asked.adult);
    meta.set("expiresAt", issued.expires.iso());
    meta.set("ip", req.ip.as_str());
    audit::log(db, "HOME_ACCESS_INVITE_SENT", Some(&teacher.id), meta).await;
    Ok(Reply::json(
        202,
        &Sent {
            ok: true,
            expiresAt: issued.expires,
        },
    ))
}

/// The holder of a home sign-in changes its address or password, or the parent it
/// names, and gives the current password again to do it.
async fn change(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "HomeAccessChanged"))]
    struct Changed {
        ok: bool,
        user: Home,
    }
    let user = req.user()?;
    signed_in_as(Role::Student, user)?;
    let change = Change::asked(&req.body)?;
    let db = &req.app.db;
    let holder = or_fail(req.beside_session(Holder::find(db, &user.id)).await)?;
    let mut meta = Obj::new();
    let Some((home, fields)) = change.apply(db, &user.id, holder).await? else {
        meta.set("reason", WRONG_PASSWORD);
        meta.set("ip", req.ip.as_str());
        audit::log(db, "HOME_ACCESS_CREDENTIALS_DENIED", Some(&user.id), meta).await;
        return refuse(403, WRONG_PASSWORD);
    };
    let fields = fields.into_iter().map(Js::from).collect();
    meta.set("changedFields", Js::Arr(fields));
    meta.set("ip", req.ip.as_str());
    audit::log(db, "HOME_ACCESS_CREDENTIALS_UPDATED", Some(&user.id), meta).await;
    Ok(Reply::ok(&Changed {
        ok: true,
        user: home,
    }))
}
