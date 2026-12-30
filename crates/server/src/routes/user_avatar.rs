//! `backend/src/routes/userAvatar.ts`: the picture of a user, which is a URL or
//! a small file kept as one.

use std::sync::LazyLock;

use serde::Serialize;

use crate::db::Date;
use crate::http::multipart;
use crate::http::reply::{Answer, OrFail, Reply, Typed, refuse};
use crate::http::route::{By, Req, Route, delete, patch, post};
use crate::js::{Js, Obj, utf16_len};
use crate::services::audit;
use crate::zod::{Schema, first_message, object, string};

pub fn routes() -> Vec<Route> {
    vec![
        post("/api/user/avatar/upload", upload)
            .auth()
            .limit(|l| &l.sensitive_ops, By::Ip),
        patch("/api/user/avatar", replace)
            .auth()
            .limit(|l| &l.sensitive_ops, By::Ip),
        delete("/api/user/avatar", remove)
            .auth()
            .limit(|l| &l.sensitive_ops, By::Ip),
    ]
}

/// Room for a picture in the URL itself. The limit of the body is lower.
const LONGEST_URL: usize = 500_000;

static URL: LazyLock<Schema> = LazyLock::new(|| {
    let url = string().max_msg(LONGEST_URL, "Avatar URL too large");
    object([(
        "avatarUrl",
        url.refine(is_picture, Some("Invalid avatar URL format")),
    )])
});

fn is_picture(url: &Js) -> bool {
    let starts = ["data:image/", "http://", "https://", "/"];
    url.as_str()
        .is_some_and(|url| starts.iter().any(|start| url.starts_with(start)))
}

/// Stores the picture and tells the user what is stored now.
async fn store(
    req: &Req,
    url: Option<&str>,
    action: &str,
    meta: Obj,
) -> Answer<impl Typed + use<>> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "AvatarUser"))]
    struct User<'a> {
        id: &'a str,
        name: String,
        email: Option<String>,
        role: String,
        avatarUrl: Option<&'a str>,
    }
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "AvatarChanged"))]
    struct Body<'a> {
        success: bool,
        avatarUrl: Option<&'a str>,
        user: User<'a>,
    }
    let (db, id) = (&req.app.db, &req.user()?.id);
    let user = sqlx::query!(
        r#"UPDATE "User" SET "avatarUrl" = $2, "updatedAt" = $3 WHERE id = $1
           RETURNING name, email, role"#,
        id,
        url,
        Date::now() as Date
    )
    .fetch_one(db)
    .await
    .or_fail("Internal server error")?;
    audit::log(db, action, Some(id), meta).await;
    Ok(Reply::ok(&Body {
        success: true,
        avatarUrl: url,
        user: User {
            id,
            name: user.name,
            email: user.email,
            role: user.role,
            avatarUrl: url,
        },
    }))
}

async fn upload(req: Req) -> Answer<impl Typed> {
    let Some(picture) = multipart::picture(&req, "avatar").await? else {
        return refuse(400, "No file uploaded");
    };
    let meta = Obj::from_iter([
        ("fileSize", Js::from(picture.bytes.len())),
        ("mimeType", picture.kind.as_str().into()),
    ]);
    store(&req, Some(&picture.data_url()), "AVATAR_UPLOAD", meta).await
}

async fn replace(req: Req) -> Answer<impl Typed> {
    let body = match URL.parse(&req.body) {
        Ok(body) => body,
        Err(issues) => return refuse(400, first_message(&issues)),
    };
    let url = body
        .get("avatarUrl")
        .and_then(Js::as_str)
        .unwrap_or_default();
    let meta = Obj::from_iter([("urlLength", utf16_len(url))]);
    store(&req, Some(url), "AVATAR_UPDATE", meta).await
}

async fn remove(req: Req) -> Answer<impl Typed> {
    store(&req, None, "AVATAR_DELETE", Obj::new()).await
}
