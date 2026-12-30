//! `backend/src/routes/context.ts`: aggregate rates for the Task Ranker.
//! Public on purpose: rates only, no identities.

use axum::http::header;
use serde::Serialize;
use tokio::sync::Mutex;

use crate::db::{Db, now_ms};
use crate::http::encode::{Stored, StoredAs};
use crate::http::reply::{Answer, Reply};
use crate::http::route::{Req, Route, get};
use crate::js;

const FRESH_MS: i64 = 60_000;
/// An outage must not become a query storm.
const RETRY_MS: i64 = 5_000;

pub fn routes() -> Vec<Route> {
    vec![get("/context", context)]
}

/// The last answer, or that there was none, and when to ask again. Callers wait
/// on the lock while one of them computes.
#[derive(Debug, Default)]
pub struct Signals(Mutex<Option<(i64, Option<StoredAs<Body>>)>>);

impl Signals {
    async fn get(&self, db: &Db) -> Option<StoredAs<Body>> {
        let mut last = self.0.lock().await;
        if let Some((until, answer)) = last.as_ref()
            && now_ms() < *until
        {
            return answer.clone();
        }
        let (answer, keep) = match compute(db).await {
            Ok(answer) => (Some(answer), FRESH_MS),
            Err(error) => {
                eprintln!("/context aggregate refresh failed: {error}");
                (None, RETRY_MS)
            }
        };
        *last = Some((now_ms() + keep, answer.clone()));
        answer
    }
}

async fn context(req: Req) -> Answer<Body> {
    let reply = match req.app.signals.get(&req.app.db).await {
        Some(signals) => Reply::stored(&signals),
        None => Reply::error(500, "Failed to compute signals"),
    };
    Ok(reply.header(header::CACHE_CONTROL, "no-store"))
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "ContextSignal"))]
struct Signal {
    r#type: &'static str,
    value: f64,
    label: String,
    boost: u8,
    threshold_dir: &'static str,
    threshold: f64,
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "ContextSignals"))]
struct Body {
    app: &'static str,
    signals: [Signal; 3],
}

fn rate(part: i64, whole: i64) -> f64 {
    if whole > 0 {
        js::round(part as f64 / whole as f64 * 100.0) / 100.0
    } else {
        0.0
    }
}

fn percent(rate: f64, what: &str) -> String {
    format!("{}% {what}", js::number_to_string(js::round(rate * 100.0)))
}

async fn compute(db: &Db) -> Result<StoredAs<Body>, sqlx::Error> {
    let n = sqlx::query!(
        r#"SELECT count(*) FILTER (WHERE role = 'student') AS "students!",
                  count(*) FILTER (WHERE role = 'student' AND started) AS "active_students!",
                  count(*) FILTER (WHERE role = 'teacher') AS "teachers!",
                  count(*) FILTER (WHERE role = 'teacher' AND teaches) AS "active_teachers!",
                  count(*) FILTER (WHERE started) AS "started!",
                  count(*) FILTER (WHERE finished) AS "finished!"
           FROM (SELECT role,
                        EXISTS(SELECT 1 FROM "Progress" p WHERE p."studentId" = u.id) AS started,
                        EXISTS(SELECT 1 FROM "Progress" p
                               WHERE p."studentId" = u.id AND p.status = 'COMPLETED') AS finished,
                        role = 'teacher' AND EXISTS(
                          SELECT 1 FROM "Course" c WHERE c."teacherId" = u.id) AS teaches
                 FROM "User" u) users"#
    )
    .fetch_one(db)
    .await?;
    let activation = rate(n.active_students, n.students);
    let adoption = rate(n.active_teachers, n.teachers);
    let drop_off = rate(n.started - n.finished, n.started);
    Ok(Stored::json(&Body {
        app: "Bright Boost",
        signals: [
            Signal {
                r#type: "activation_rate",
                value: activation,
                label: percent(activation, "students activated"),
                boost: 2,
                threshold_dir: "below",
                threshold: 0.5,
            },
            Signal {
                r#type: "drop_off",
                value: drop_off,
                label: percent(drop_off, "drop-off after first module"),
                boost: 3,
                threshold_dir: "above",
                threshold: 0.4,
            },
            Signal {
                r#type: "teacher_adoption",
                value: adoption,
                label: percent(adoption, "of teachers set up class"),
                boost: 2,
                threshold_dir: "below",
                threshold: 0.6,
            },
        ],
    }))
}
