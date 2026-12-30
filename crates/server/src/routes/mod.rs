//! Every route this server owns, in the order Express tries them.
//! `port/routes.toml` lists the same endpoints; a test compares the two.

mod admin_metrics;
mod assignments;
mod auth;
mod avatar;
mod benchmarks;
mod class_login;
mod context;
mod courses;
mod creations;
mod donations;
mod experiments;
mod feedback;
mod great_work_machines;
mod home_access;
mod module_catalog;
mod modules;
mod pathways;
mod pd;
mod profile;
mod progress;
mod public;
mod pulse;
mod reports;
mod resources;
pub mod schemas;
mod student_stats;
mod teacher_prep;
mod user_avatar;

pub use context::Signals;

use crate::http::reply::{Answer, Reply, Typed};
use crate::http::route::{Req, Route, get};
use serde::Serialize;

/// Mounted before the session check: a stale token does not matter here.
pub fn public() -> Vec<Route> {
    [
        public::routes(),
        auth::routes(),
        class_login::routes(),
        donations::routes(),
        context::routes(),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Mounted after it: an invalid token is refused before the route is found.
pub fn private() -> Vec<Route> {
    [
        modules::routes(),
        progress::routes(),
        avatar::routes(),
        profile::routes(),
        user_avatar::routes(),
        courses::routes(),
        module_catalog::routes(),
        pathways::routes(),
        assignments::routes(),
        pulse::routes(),
        teacher_prep::routes(),
        resources::routes(),
        pd::routes(),
        reports::routes(),
        student_stats::routes(),
        feedback::routes(),
        benchmarks::routes(),
        home_access::routes(),
        creations::routes(),
        great_work_machines::routes(),
        experiments::routes(),
        admin_metrics::routes(),
        vec![get("/", root)],
    ]
    .into_iter()
    .flatten()
    .collect()
}

async fn root(_: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "ServiceStatus"))]
    struct Status {
        status: &'static str,
        service: &'static str,
    }
    Ok(Reply::ok(&Status {
        status: "ok",
        service: "backend",
    }))
}
