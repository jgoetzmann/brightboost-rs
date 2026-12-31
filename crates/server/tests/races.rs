//! What somebody else stores while an act is on its way is seen, and not written over. Node takes no
//! such care, so the corpus cannot compare it.

use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;

use axum::body::Body;
use axum::http::Request;
use brightboost_parity::auth::token;
use brightboost_parity::scratch::{Database, on_a_database};
use brightboost_parity::world::now_ms;
use brightboost_server::app::{App, handle};
use brightboost_server::config::Config;
use brightboost_server::db::{Db, WAIT};
use brightboost_server::release::{Mode, release};
use http_body_util::BodyExt as _;
use sqlx::Connection as _;

const SECRET: &str = "a secret of these tests alone";

/// A learner who was here today, with today's goals to come and a cohort with a track not shared yet.
const LEARNER: &str = r#"
INSERT INTO "User" (id, name, email, role, "updatedAt") VALUES
  ('learner', 'Somebody', 'learner@example.org', 'student', '2026-01-01'), ('lead', 'Lead', 'lead@example.org', 'teacher', '2026-01-01');
INSERT INTO "PathwayGamification" ("userId", "totalXp", "currentLevel", "currentStreak", "lastActiveDate", "lastFreezeRefresh", "updatedAt")
VALUES ('learner', 0, 1, 1, date_trunc('day', timezone('UTC', now())), date_trunc('day', timezone('UTC', now())), '2026-01-01');
INSERT INTO "PathwayMilestone" (id, "userId", "trackSlug", "moduleSlug", "updatedAt") VALUES ('m', 'learner', 't', 'old', '2026-01-01');
INSERT INTO "PathwayCohort" (id, name, band, "trackIds", "joinCode", "facilitatorId", "startDate", "endDate", status, "updatedAt")
VALUES ('cohort', 'Cohort', 'launch', '{one,two}', 'COHORT', 'lead', '2026-01-01', '2036-01-01', 'active', '2026-01-01');
INSERT INTO "PathwayEnrollment" (id, "userId", "cohortId", status, source, "acceptedAt", "trackBoundaries")
VALUES ('e', 'learner', 'cohort', 'active', 'join_code', '2026-01-02', '{"one":"2026-01-02T00:00:00.000Z"}');
"#;

struct Race {
    database: Database,
    app: Arc<App>,
}

impl Race {
    async fn new(database: Database) -> Self {
        let url = database.url();
        release(&url, Mode::Apply).await.expect("migrated");
        database.run(LEARNER).await;
        let config = Config {
            session_secret: SECRET.to_owned(),
            ..Config::default()
        };
        let pool = Db::new(&url, WAIT).expect("a pool");
        let app = App::new(config, pool).expect("an app");
        Self { database, app }
    }

    fn send(
        &self,
        method: &str,
        uri: &str,
        body: &str,
    ) -> impl Future<Output = (u16, String)> + 'static {
        let auth = token(SECRET, now_ms() / 1000, "learner", "student", None, Some(0));
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header("host", "test")
            .header("content-type", "application/json")
            .header("content-length", body.len())
            .header("authorization", format!("Bearer {auth}"))
            .body(Body::from(body.to_owned()));
        let app = self.app.clone();
        let request = request.expect("a request");
        async move {
            let answer = handle(app, IpAddr::V4(Ipv4Addr::LOCALHOST), request).await;
            let status = answer.status().as_u16();
            let body = answer.into_body().collect().await.expect("a body");
            (
                status,
                String::from_utf8_lossy(&body.to_bytes()).into_owned(),
            )
        }
    }

    /// Sends a request that has to wait for `first`, which then is committed. What it answers.
    async fn meets(&self, first: &str, method: &str, uri: &str, body: &str) -> (u16, String) {
        let mut other = self.database.connect().await;
        let mut held = other.begin().await.expect("begun");
        let first = sqlx::AssertSqlSafe(first.to_owned());
        sqlx::raw_sql(first)
            .execute(&mut *held)
            .await
            .expect("held");
        let waiting = tokio::spawn(self.send(method, uri, body));
        let waits = "SELECT count(*) FROM pg_stat_activity WHERE datname = current_database() AND wait_event_type = 'Lock'";
        while self.database.count(waits).await == 0 {
            assert!(
                !waiting.is_finished(),
                "it did not wait: {:?}",
                waiting.await
            );
        }
        held.commit().await.expect("committed");
        waiting.await.expect("no panic")
    }

    async fn is_so(&self, what: &str) {
        let so = format!("SELECT ({what})::int::bigint");
        assert_eq!(self.database.count(&so).await, 1, "{what}");
    }
}

const LAB: (&str, &str) = ("POST", "/api/pathways/student/labs/attempt");
const SECTION: (&str, &str) = ("PATCH", "/api/pathways/student/milestones/section");

#[tokio::test]
async fn points_of_the_same_moment_are_added() {
    on_a_database(async |database| {
        let race = Race::new(database).await;
        let first = r#"UPDATE "PathwayGamification" SET "totalXp" = 1000"#;
        let (status, body) = race.meets(first, LAB.0, LAB.1, r#"{"labSlug":"lab","score":0}"#).await;
        assert_eq!(status, 200, "{body}");
        race.is_so(r#"(SELECT "totalXp" FROM "PathwayGamification") = 1000 + (SELECT sum(amount) FROM "PathwayXpEvent")"#).await;
    })
    .await;
}

#[tokio::test]
async fn a_freeze_of_the_same_moment_stays() {
    on_a_database(async |database| {
        let race = Race::new(database).await;
        let first = r#"UPDATE "PathwayGamification" SET "streakFreezesAvailable" = 5"#;
        let (status, body) = race
            .meets(first, LAB.0, LAB.1, r#"{"labSlug":"lab","score":0}"#)
            .await;
        assert_eq!(status, 200, "{body}");
        race.is_so(r#"(SELECT "streakFreezesAvailable" FROM "PathwayGamification") = 5"#)
            .await;
    })
    .await;
}

#[tokio::test]
async fn a_goal_of_the_same_moment_stays_met() {
    on_a_database(async |database| {
        let race = Race::new(database).await;
        let (status, body) = race.send("GET", "/api/pathways/gamification/me/daily-goals", "").await;
        assert_eq!(status, 200, "{body}");
        let first = r#"UPDATE "PathwayDailyGoal" SET goals = (SELECT jsonb_agg(CASE WHEN g->>'slug' = 'complete_section' THEN g || '{"current":1}' ELSE g END) FROM jsonb_array_elements(goals) g)"#;
        let (status, body) = race.meets(first, LAB.0, LAB.1, r#"{"labSlug":"lab","score":0}"#).await;
        assert_eq!(status, 200, "{body}");
        race.is_so(r#"(SELECT count(*) FROM "PathwayDailyGoal", jsonb_array_elements(goals) g WHERE (g->>'current')::int > 0 AND g->>'slug' IN ('complete_section', 'try_lab_or_quiz')) = 2"#).await;
    })
    .await;
}

#[tokio::test]
async fn a_badge_of_the_same_moment_is_paid_once() {
    on_a_database(async |database| {
        let race = Race::new(database).await;
        let first = r#"INSERT INTO "PathwayBadge" (id, "userId", slug) VALUES ('b', 'learner', 'sandbox_survivor')"#;
        let (status, body) = race.meets(first, LAB.0, LAB.1, r#"{"labSlug":"lab","score":1}"#).await;
        assert_eq!(status, 200, "{body}");
        race.is_so(r#"NOT EXISTS (SELECT 1 FROM "PathwayXpEvent" WHERE source = 'badge_earned' AND "sourceRefId" = 'sandbox_survivor')"#).await;
        race.is_so(r#"(SELECT "totalXp" FROM "PathwayGamification") = (SELECT sum(amount) FROM "PathwayXpEvent")"#).await;
    })
    .await;
}

/// Of a module that was begun before, and of one that is new.
#[tokio::test]
async fn a_section_finished_at_the_same_moment_is_paid_once() {
    on_a_database(async |database| {
        let race = Race::new(database).await;
        for (module, first) in [
            ("old", r#"UPDATE "PathwayMilestone" SET "hookCompleted" = true, status = 'in_progress' WHERE id = 'm'"#),
            ("new", r#"INSERT INTO "PathwayMilestone" (id, "userId", "trackSlug", "moduleSlug", status, "hookCompleted", "updatedAt") VALUES ('n', 'learner', 't', 'new', 'in_progress', true, '2026-01-01')"#),
        ] {
            let body = format!(r#"{{"trackSlug":"t","moduleSlug":"{module}","section":"hook","completed":true}}"#);
            let (status, body) = race.meets(first, SECTION.0, SECTION.1, &body).await;
            assert_eq!(status, 200, "{body}");
            race.is_so(r#"NOT EXISTS (SELECT 1 FROM "PathwayXpEvent" WHERE source = 'section')"#).await;
        }
    })
    .await;
}

#[tokio::test]
async fn what_is_shared_at_the_same_moment_is_not_written_over() {
    on_a_database(async |database| {
        let race = Race::new(database).await;
        let (status, preview) = race.send("GET", "/api/pathways/enroll/preview?joinCode=COHORT", "").await;
        assert_eq!(status, 200, "{preview}");
        let version = preview.split(r#""version":""#).nth(1).and_then(|rest| rest.split('"').next());
        let body = format!(r#"{{"joinCode":"COHORT","version":"{}"}}"#, version.expect("a version"));
        let first = r#"UPDATE "PathwayEnrollment" SET "trackBoundaries" = "trackBoundaries" || '{"three":"2026-01-03T00:00:00.000Z"}'"#;
        let (status, body) = race.meets(first, "POST", "/api/pathways/enroll", &body).await;
        assert_eq!((status, body.as_str()), (409, r#"{"error":"preview_changed"}"#));
        race.is_so(r#"(SELECT "trackBoundaries" ?& ARRAY['one', 'three'] FROM "PathwayEnrollment")"#).await;
    })
    .await;
}
