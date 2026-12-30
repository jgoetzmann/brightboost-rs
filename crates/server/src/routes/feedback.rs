//! `backend/src/routes/feedback.ts`.

use std::sync::LazyLock;

use serde::Serialize;

use super::schemas::parsed;
use crate::db::{Date, cuid};
use crate::http::reply::{Answer, Reply, Stop, Typed};
use crate::http::route::{Req, Route, post};
use crate::js::Js;
use crate::zod::{Schema, boolean, enumeration, literal, object, string, union};

const ROLE_MAX: usize = 50;
const ANSWER_MAX: usize = 2000;
const EMAIL_MAX: usize = 200;

static FEEDBACK: LazyLock<Schema> = LazyLock::new(|| {
    let answer = || string().max(ANSWER_MAX).optional();
    let email = string().email(None).max(EMAIL_MAX).optional();
    object([
        ("role", string().max(ROLE_MAX).optional()),
        ("liked", answer()),
        ("confused", answer()),
        ("strongest", answer()),
        (
            "pilotInterest",
            enumeration(&["high", "medium", "low", "na"]).optional(),
        ),
        ("wantsFollowUp", boolean().optional()),
        ("email", union([email, literal("")])),
    ])
});

pub fn routes() -> Vec<Route> {
    vec![post("/api/feedback", give).auth().reads()]
}

async fn give(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "Message"))]
    struct Received {
        message: &'static str,
    }
    let body = parsed(&FEEDBACK, &req.body)?;
    let text = |key| body.get(key).and_then(Js::as_str);
    let user = req.user()?;
    let stored = sqlx::query_scalar!(
        r#"INSERT INTO "Feedback" (id, "userId", role, liked, confused, strongest, "pilotInterest",
                                   "wantsFollowUp", email, "createdAt")
           SELECT $5, $1, $6, $7, $8, $9, $10, $11, $12, $13
           WHERE $4 OR EXISTS (
             SELECT 1 FROM "User" WHERE id = $1 AND role = $2 AND "sessionVersion" = $3)
           RETURNING id"#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled(),
        cuid(),
        text("role"),
        text("liked"),
        text("confused"),
        text("strongest"),
        text("pilotInterest"),
        body.get("wantsFollowUp").and_then(Js::as_bool) == Some(true),
        text("email").filter(|email| !email.is_empty()),
        Date::now().0
    );
    match req.proven(stored.fetch_optional(&req.app.db)).await? {
        Some(_) => Ok(Reply::json(
            201,
            &Received {
                message: "Feedback received",
            },
        )),
        // The pipeline refuses the session, which is why nothing was stored.
        None => Err(Stop::Unexpected("nobody to thank".to_owned())),
    }
}
