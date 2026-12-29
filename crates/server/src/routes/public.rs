//! The probes.

use serde::Serialize;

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
    Ok(Reply::ok(&Health {
        status: "ok",
        shared_engine: SHARED_ENGINE,
    }))
}

async fn ready(req: Req) -> Answer {
    #[derive(Serialize)]
    struct Readiness {
        status: &'static str,
    }
    let ready = req.app.ready.check(&req.app.db).await;
    let (code, status) = if ready {
        (200, "ready")
    } else {
        (503, "unavailable")
    };
    Ok(Reply::json(code, &Readiness { status }))
}
