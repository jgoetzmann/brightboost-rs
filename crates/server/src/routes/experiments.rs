//! `backend/src/routes/experiments.ts`.

use std::sync::LazyLock;

use indexmap::IndexMap;
use serde::Serialize;

use super::schemas::parsed;
use crate::db::{Date, cuid};
use crate::http::reply::{Answer, Reply, Stop, Typed, refuse};
use crate::http::route::{Req, Route, get, post, put};
use crate::js::{self, Js, Obj};
use crate::services::rewards::int;
use crate::services::slack;
use crate::zod::{Schema, any, enumeration, number, object, string};

const CHANNEL: &str = "#experiments";
const NOT_FOUND: &str = "not_found";
const SLUG_MAX: usize = 100;
const NAME_MAX: usize = 200;
const HYPOTHESIS_MAX: usize = 1000;
/// Of a metric, and of an event, whose name a metric is.
const METRIC_MAX: usize = 100;
const CONCLUSION_MAX: usize = 2000;
/// Percent of the learners who get the variant.
const ALL: usize = 100;
const HALF: i32 = 50;
/// How many learners are worth a message to the team.
const MILESTONES: [i64; 3] = [25, 50, 100];

static NEW: LazyLock<Schema> = LazyLock::new(|| {
    let kebab = |slug: &str| {
        let allowed = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-';
        !slug.is_empty() && slug.bytes().all(allowed)
    };
    object([
        (
            "slug",
            string()
                .min(1)
                .max(SLUG_MAX)
                .regex(kebab, Some("slug must be kebab-case")),
        ),
        ("name", string().min(1).max(NAME_MAX)),
        ("hypothesis", string().min(1).max(HYPOTHESIS_MAX)),
        ("metric", string().min(1).max(METRIC_MAX)),
        ("trafficSplit", number().int().min(0).max(ALL).optional()),
    ])
});
static CHANGES: LazyLock<Schema> = LazyLock::new(|| {
    let states = enumeration(&["draft", "running", "completed", "archived"]);
    object([
        ("status", states.optional()),
        ("conclusion", string().max(CONCLUSION_MAX).optional()),
        ("trafficSplit", number().int().min(0).max(ALL).optional()),
        ("name", string().min(1).max(NAME_MAX).optional()),
        ("hypothesis", string().min(1).max(HYPOTHESIS_MAX).optional()),
        ("metric", string().min(1).max(METRIC_MAX).optional()),
    ])
});
static EVENT: LazyLock<Schema> = LazyLock::new(|| {
    object([
        ("eventName", string().min(1).max(METRIC_MAX)),
        ("eventValue", number().optional()),
        ("metadata", any().optional()),
    ])
});

pub fn routes() -> Vec<Route> {
    vec![
        get("/api/experiments", list).auth().staff().reads(),
        post("/api/experiments", create).auth().staff().reads(),
        put("/api/experiments/:id", change).auth().staff().reads(),
        get("/api/experiments/:slug/variant", variant)
            .auth()
            .reads(),
        post("/api/experiments/:slug/event", event).auth().reads(),
        get("/api/experiments/:id/results", results)
            .auth()
            .staff()
            .reads(),
    ]
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "Experiment"))]
struct Stored {
    id: String,
    slug: String,
    name: String,
    hypothesis: String,
    metric: String,
    status: String,
    trafficSplit: i32,
    createdBy: String,
    createdAt: Date,
    completedAt: Option<Date>,
    conclusion: Option<String>,
}

async fn create(req: Req) -> Answer<Stored> {
    let body = parsed(&NEW, &req.body)?;
    let text = |key| body.get(key).and_then(Js::as_str).map(js::storable);
    let user = req.user()?;
    // Two with one slug at once both try, and the second fails.
    let row = sqlx::query!(
        r#"WITH me AS (
             SELECT EXISTS (SELECT 1 FROM "Experiment" WHERE slug = $6) AS taken
             WHERE ($4 OR EXISTS (
             SELECT 1 FROM "User" WHERE id = $1 AND role = $2 AND "sessionVersion" = $3))
           ), made AS (
             INSERT INTO "Experiment"
               (id, slug, name, hypothesis, metric, "trafficSplit", "createdBy", "createdAt")
             SELECT $5, $6, $7, $8, $9, $10, $1, $11 FROM me WHERE NOT taken
             RETURNING *)
           SELECT made.id AS "id?", made.slug AS "slug?", made.name AS "name?",
                  made.hypothesis AS "hypothesis?", made.metric AS "metric?",
                  made.status AS "status?", made."trafficSplit" AS "trafficSplit?",
                  made."createdBy" AS "createdBy?", made."createdAt" AS "createdAt?: Date"
           FROM me LEFT JOIN made ON true"#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled(),
        // No id, no row: what cannot be stored is an error once the slug is known to be free.
        body.is_storable().then(cuid),
        text("slug"),
        text("name"),
        text("hypothesis"),
        text("metric"),
        int(body.get("trafficSplit")).unwrap_or(HALF),
        Date::now().0
    );
    let Some(row) = req.proven(row.fetch_optional(&req.app.db)).await? else {
        // The pipeline refuses the session, which is why nothing was made.
        return Err(Stop::Unexpected("nobody to own the experiment".to_owned()));
    };
    let experiment = (|| {
        Some(Stored {
            id: row.id?,
            slug: row.slug?,
            name: row.name?,
            hypothesis: row.hypothesis?,
            metric: row.metric?,
            status: row.status?,
            trafficSplit: row.trafficSplit?,
            createdBy: row.createdBy?,
            createdAt: row.createdAt?,
            completedAt: None,
            conclusion: None,
        })
    })();
    match experiment {
        Some(experiment) => Ok(Reply::json(201, &experiment)),
        None => refuse(409, "slug_already_exists"),
    }
}

async fn change(req: Req) -> Answer<Stored> {
    let body = parsed(&CHANGES, &req.body)?;
    let text = |key| body.get(key).and_then(Js::as_str).map(js::storable);
    let (user, status) = (req.user()?, text("status"));
    let row = sqlx::query!(
        r#"WITH before AS (
             SELECT id, status FROM "Experiment" WHERE id = $5 AND ($4 OR EXISTS (
             SELECT 1 FROM "User" WHERE id = $1 AND role = $2 AND "sessionVersion" = $3)))
           UPDATE "Experiment" x
           SET status = COALESCE($6, x.status), conclusion = COALESCE($7, x.conclusion),
               "trafficSplit" = COALESCE($8, x."trafficSplit"), name = COALESCE($9, x.name),
               hypothesis = COALESCE($10, x.hypothesis), metric = COALESCE($11, x.metric),
               "completedAt" = CASE WHEN $6 = 'completed' THEN COALESCE(x."completedAt", $12)
                                    ELSE x."completedAt" END,
               "createdBy" = CASE WHEN $13 THEN x."createdBy" END
           FROM before WHERE x.id = before.id
           RETURNING before.status AS before, x.id, x.slug, x.name, x.hypothesis, x.metric,
                     x.status, x."trafficSplit", x."createdBy", x."createdAt" AS "createdAt: Date",
                     x."completedAt" AS "completedAt: Date", x.conclusion"#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled(),
        req.params.get("id"),
        status,
        text("conclusion"),
        int(body.get("trafficSplit")),
        text("name"),
        text("hypothesis"),
        text("metric"),
        Date::now().0,
        // Nobody's experiment is an error, but only once there is one.
        body.is_storable()
    );
    let Some(row) = req.proven(row.fetch_optional(&req.app.db)).await? else {
        return refuse(404, NOT_FOUND);
    };
    let news = match status.filter(|status| *status != row.before) {
        Some("running") => Some(format!(
            "🧪 Experiment started: \"{}\"\nHypothesis: {}\nTraffic split: {}% variant",
            row.name, row.hypothesis, row.trafficSplit
        )),
        Some("completed") => Some(format!(
            "✅ Experiment completed: \"{}\"\nConclusion: {}",
            row.name,
            row.conclusion
                .as_deref()
                .unwrap_or("(no conclusion recorded)")
        )),
        _ => None,
    };
    if let Some(news) = news {
        slack::notify(&req.app, CHANNEL, news);
    }
    Ok(Reply::ok(&Stored {
        id: row.id,
        slug: row.slug,
        name: row.name,
        hypothesis: row.hypothesis,
        metric: row.metric,
        status: row.status,
        trafficSplit: row.trafficSplit,
        createdBy: row.createdBy,
        createdAt: row.createdAt,
        completedAt: row.completedAt,
        conclusion: row.conclusion,
    }))
}

/// Which side a learner is on. The first question decides it by lot, and it
/// stays. Until an experiment runs, everyone is in the control group.
async fn variant(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "AssignedVariant"))]
    struct Side<'a> {
        variant: &'a str,
        #[serde(skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        experimentStatus: Option<&'a str>,
    }
    let caller = req.user()?;
    let user = &caller.id;
    let found = sqlx::query!(
        r#"SELECT x.id, x.status, x."trafficSplit", a.variant AS "variant?"
           FROM "Experiment" x
           LEFT JOIN "ExperimentAssignment" a ON a."experimentId" = x.id AND a."userId" = $2
           WHERE x.slug = $1 AND ($5 OR EXISTS (
             SELECT 1 FROM "User" WHERE id = $2 AND role = $3 AND "sessionVersion" = $4))"#,
        req.params.get("slug"),
        user,
        caller.role.as_str(),
        caller.version,
        req.session.is_settled()
    )
    .fetch_optional(&req.app.db);
    let Some(row) = req.proven(found).await? else {
        return refuse(404, NOT_FOUND);
    };
    let side = |variant| Side {
        variant,
        experimentStatus: None,
    };
    if row.status != "running" {
        return Ok(Reply::ok(&Side {
            variant: "control",
            experimentStatus: Some(&row.status),
        }));
    }
    if let Some(variant) = &row.variant {
        return Ok(Reply::ok(&side(variant)));
    }
    let mut lot = [0; 4];
    getrandom::fill(&mut lot).map_err(|cause| Stop::Unexpected(cause.to_string()))?;
    let roll = f64::from(u32::from_le_bytes(lot)) / (f64::from(u32::MAX) + 1.0) * ALL as f64;
    let variant = if roll < f64::from(row.trafficSplit) {
        "variant"
    } else {
        "control"
    };
    sqlx::query!(
        r#"INSERT INTO "ExperimentAssignment" (id, "experimentId", "userId", variant, "assignedAt")
           VALUES ($1, $2, $3, $4, $5)"#,
        cuid(),
        row.id,
        user,
        variant,
        Date::now().0
    )
    .execute(&req.app.db)
    .await?;
    Ok(Reply::ok(&side(variant)))
}

async fn event(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS))]
    struct Done {
        ok: bool,
    }
    let body = parsed(&EVENT, &req.body)?;
    // Prisma stores a `null` as one of JSON, and what is absent as nothing.
    let metadata = body.get("metadata");
    let user = req.user()?;
    let row = sqlx::query!(
        r#"WITH x AS (
             SELECT id, name,
                    (SELECT count(*) FROM "ExperimentAssignment" a WHERE a."experimentId" = x.id)
                      AS users
             FROM "Experiment" x WHERE slug = $5 AND ($4 OR EXISTS (
             SELECT 1 FROM "User" WHERE id = $1 AND role = $2 AND "sessionVersion" = $3))
           ), stored AS (
             INSERT INTO "ExperimentEvent"
               (id, "experimentId", "userId", variant, "eventName", "eventValue", metadata,
                timestamp)
             SELECT $6, x.id, $1, COALESCE(a.variant, 'control'), $7, $8, $9::text::jsonb, $10
             FROM x LEFT JOIN "ExperimentAssignment" a
               ON a."experimentId" = x.id AND a."userId" = $1)
           SELECT name, users AS "users!" FROM x"#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled(),
        req.params.get("slug"),
        // No id, no row: what cannot be stored is an error once the experiment is found.
        body.is_storable().then(cuid),
        body.get("eventName").and_then(Js::as_str).map(js::storable),
        body.get("eventValue")
            .and_then(Js::as_f64)
            .filter(|value| value.is_finite())
            // -0 is 0 on its way through JSON.
            .map(|value| value + 0.0),
        metadata
            .filter(|value| value.is_storable())
            .map(js::stringify_string),
        Date::now().0
    );
    let Some(row) = req.proven(row.fetch_optional(&req.app.db)).await? else {
        return refuse(404, NOT_FOUND);
    };
    if MILESTONES.contains(&row.users) {
        let news = format!(
            "📊 \"{}\" has reached {} users. Time for a progress check!",
            row.name, row.users
        );
        slack::notify(&req.app, CHANNEL, news);
    }
    Ok(Reply::json(201, &Done { ok: true }))
}

async fn list(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "ExperimentCounts"))]
    struct Count {
        assignments: i64,
        events: i64,
    }
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "ListedExperiment"))]
    struct Experiment {
        id: String,
        slug: String,
        name: String,
        hypothesis: String,
        metric: String,
        status: String,
        trafficSplit: i32,
        createdBy: String,
        createdAt: Date,
        completedAt: Option<Date>,
        conclusion: Option<String>,
        _count: Count,
    }
    let user = req.user()?;
    let rows = sqlx::query!(
        r#"SELECT x.id, slug, name, hypothesis, metric, status, "trafficSplit", "createdBy",
                  "createdAt" AS "createdAt: Date", "completedAt" AS "completedAt: Date",
                  conclusion,
                  (SELECT count(*) FROM "ExperimentAssignment" a WHERE a."experimentId" = x.id)
                    AS "assignments!",
                  (SELECT count(*) FROM "ExperimentEvent" e WHERE e."experimentId" = x.id)
                    AS "events!"
           FROM "Experiment" x
           WHERE ($4 OR EXISTS (
             SELECT 1 FROM "User" WHERE id = $1 AND role = $2 AND "sessionVersion" = $3))
           ORDER BY x."createdAt" DESC"#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled()
    )
    .fetch_all(&req.app.db);
    let experiments = req.proven(rows).await?.into_iter().map(|row| Experiment {
        id: row.id,
        slug: row.slug,
        name: row.name,
        hypothesis: row.hypothesis,
        metric: row.metric,
        status: row.status,
        trafficSplit: row.trafficSplit,
        createdBy: row.createdBy,
        createdAt: row.createdAt,
        completedAt: row.completedAt,
        conclusion: row.conclusion,
        _count: Count {
            assignments: row.assignments,
            events: row.events,
        },
    });
    Ok(Reply::ok(&experiments.collect::<Vec<_>>()))
}

async fn results(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "ExperimentSummary"))]
    struct Experiment {
        id: String,
        slug: String,
        name: String,
        hypothesis: String,
        metric: String,
        status: String,
        trafficSplit: i32,
        conclusion: Option<String>,
    }
    #[derive(Default, Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "ExperimentSide"))]
    struct Side {
        users: i64,
        /// How often each happened.
        #[cfg_attr(test, ts(type = "Record<string, number>"))]
        events: Obj,
        avgMetricPerUser: f64,
        avgMetricValue: Option<f64>,
    }
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "ExperimentResults"))]
    struct Results {
        experiment: Experiment,
        control: Side,
        variant: Side,
    }
    // Event names are listed as they first come up, and values are added in the
    // order they are stored.
    let user = req.user()?;
    let rows = sqlx::query!(
        r#"SELECT x.id, x.slug, x.name, x.hypothesis, x.metric, x.status, x."trafficSplit",
                  x.conclusion, side AS "side!",
                  (SELECT count(*) FROM "ExperimentAssignment" a
                   WHERE a."experimentId" = x.id AND a.variant = side) AS "users!",
                  e."eventName" AS "event?", e.count AS "count?", e.values AS "values?",
                  e.total AS "total?"
           FROM "Experiment" x
           CROSS JOIN unnest(ARRAY['control', 'variant']) side
           LEFT JOIN (
             SELECT variant, "eventName", count(*), count("eventValue") AS values,
                    sum("eventValue" ORDER BY n) AS total, min(n) AS first
             FROM (SELECT *, row_number() OVER () AS n FROM "ExperimentEvent"
                   WHERE "experimentId" = $1) e
             GROUP BY variant, "eventName") e ON e.variant = side
           WHERE x.id = $1 AND ($5 OR EXISTS (
             SELECT 1 FROM "User" WHERE id = $2 AND role = $3 AND "sessionVersion" = $4))
           ORDER BY e.first"#,
        req.params.get("id"),
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled()
    )
    .fetch_all(&req.app.db);
    let rows = req.proven(rows).await?;
    let mut sides: IndexMap<String, Side> = IndexMap::new();
    let mut experiment = None;
    for row in rows {
        let side = sides.entry(row.side).or_default();
        side.users = row.users;
        if let (Some(event), Some(count)) = (row.event, row.count) {
            if event == row.metric {
                if row.users > 0 {
                    side.avgMetricPerUser = count as f64 / row.users as f64;
                }
                let values = row.values.filter(|values| *values > 0);
                side.avgMetricValue = row
                    .total
                    .zip(values)
                    .map(|(total, values)| total / values as f64);
            }
            side.events.set(event, count as f64);
        }
        experiment.get_or_insert(Experiment {
            id: row.id,
            slug: row.slug,
            name: row.name,
            hypothesis: row.hypothesis,
            metric: row.metric,
            status: row.status,
            trafficSplit: row.trafficSplit,
            conclusion: row.conclusion,
        });
    }
    let Some(experiment) = experiment else {
        return refuse(404, NOT_FOUND);
    };
    let mut side = |name: &str| sides.swap_remove(name).unwrap_or_default();
    Ok(Reply::ok(&Results {
        experiment,
        control: side("control"),
        variant: side("variant"),
    }))
}
