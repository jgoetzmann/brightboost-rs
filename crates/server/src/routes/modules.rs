//! `backend/src/routes/modules.ts`.

use super::schemas;
use crate::auth::Role;
use crate::http::reply::{Answer, Reply, refuse};
use crate::http::route::{Req, Route, get};
use crate::js::Js;
use crate::services::modules::{Module, Published};

/// How long a client may keep a published module.
const CLIENT_CACHE_SECONDS: u32 = 300;

pub fn routes() -> Vec<Route> {
    vec![
        get("/api/modules", list).auth().reads(),
        get("/api/module/:slug", one).auth().reads(),
    ]
}

async fn list(req: Req) -> Answer<Published> {
    let level = req.query.get("level").filter(|l| l.truthy());
    if level.is_some_and(|l| schemas::LEVEL.parse(l).is_err()) {
        return refuse(400, "Invalid level format");
    }
    let level = level.and_then(Js::as_str);
    let list = req.read(req.app.modules.list(&req.app.db, level)).await?;
    Ok(Reply::stored(&list).cached_for(CLIENT_CACHE_SECONDS))
}

async fn one(req: Req) -> Answer<Module> {
    let slug = req.params.get("slug");
    if !schemas::SLUG.accepts(slug) {
        return refuse(400, "Invalid slug format");
    }
    let (modules, db) = (&req.app.modules, &req.app.db);
    let found = if req.query_str("structure") == Some("true") {
        req.read(modules.structure(db, slug)).await?
    } else {
        req.read(modules.whole(db, slug)).await?
    };
    let Some(found) = found else {
        return refuse(404, "not_found");
    };
    let published = found.module.published;
    if !published && req.user()?.role == Role::Student {
        return refuse(404, "not_found");
    }
    let reply = Reply::stored(&found.json);
    Ok(if published {
        reply.cached_for(CLIENT_CACHE_SECONDS)
    } else {
        reply
    })
}
