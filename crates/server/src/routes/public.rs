//! The probes.

use std::sync::LazyLock;

use axum::http::StatusCode;
use serde::Serialize;

use crate::http::encode::{Stored, StoredAs};
use crate::http::reply::{Answer, Reply, Typed};
use crate::http::route::{Req, Route, get};

/// `describeGreatWorkEngine` with the stub id and version `/health` reports.
const SHARED_ENGINE: &str = "greatwork-engine-stub-730@0.0.0";

pub fn routes() -> Vec<Route> {
    vec![get("/health", health), get("/api/ready", ready)]
}

async fn health(_: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS))]
    #[serde(rename_all = "camelCase")]
    struct Health {
        status: &'static str,
        shared_engine: &'static str,
    }
    static BODY: LazyLock<StoredAs<Health>> = LazyLock::new(|| {
        Stored::json(&Health {
            status: "ok",
            shared_engine: SHARED_ENGINE,
        })
    });
    Ok(Reply::stored(&BODY))
}

async fn ready(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS))]
    struct Readiness {
        status: &'static str,
    }
    static BODIES: LazyLock<[StoredAs<Readiness>; 2]> = LazyLock::new(|| {
        ["ready", "unavailable"].map(|status| Stored::json(&Readiness { status }))
    });
    let [ready, unavailable] = &*BODIES;
    if req.app.ready.check(&req.app.db).await {
        return Ok(Reply::stored(ready));
    }
    let mut reply = Reply::stored(unavailable);
    reply.status = StatusCode::SERVICE_UNAVAILABLE;
    Ok(reply)
}
