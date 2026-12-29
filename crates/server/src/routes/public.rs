//! The probes.

use std::sync::{Arc, LazyLock};

use axum::http::StatusCode;
use serde::Serialize;

use crate::http::encode::Stored;
use crate::http::reply::{Answer, Reply};
use crate::http::route::{Req, Route, get};

/// `describeGreatWorkEngine` with the stub id and version `/health` reports.
const SHARED_ENGINE: &str = "greatwork-engine-stub-730@0.0.0";

pub fn routes() -> Vec<Route> {
    vec![get("/health", health), get("/api/ready", ready)]
}

async fn health(_: Req) -> Answer {
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Health {
        status: &'static str,
        shared_engine: &'static str,
    }
    static BODY: LazyLock<Arc<Stored>> = LazyLock::new(|| {
        Stored::json(&Health {
            status: "ok",
            shared_engine: SHARED_ENGINE,
        })
    });
    Ok(Reply::stored(&BODY))
}

async fn ready(req: Req) -> Answer {
    #[derive(Serialize)]
    struct Readiness {
        status: &'static str,
    }
    static BODIES: LazyLock<[Arc<Stored>; 2]> = LazyLock::new(|| {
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
