//! The backfill on a real database. `backfill/paid.txt` is what `backfill-gamification.cjs` left there.

use std::{collections::HashMap, path::Path};

use brightboost_parity::scratch::{Database, golden, on_a_database, recorded_from, run_script};
use brightboost_parity::snapshot::{Order, Run, snapshot};
use brightboost_parity::world::now_ms;
use brightboost_server::jobs::backfill::backfill;
use brightboost_server::release::{Mode, release};

const HISTORY: &str = include_str!("backfill/history.sql");

async fn with_history(database: &Database) {
    let done = release(&database.url(), Mode::Apply).await;
    done.expect("an up-to-date database");
    database.run(HISTORY).await;
}

async fn backfilled(database: &Database) -> Vec<String> {
    let mut said = Vec::new();
    let done = backfill(Some(&database.url()), |line| said.push(line.to_owned())).await;
    done.expect("backfilled");
    said
}

async fn rows(database: &Database, from_ms: i64) -> Vec<String> {
    let run = Run {
        from_ms,
        to_ms: now_ms(),
        passwords: &HashMap::new(),
    };
    let rows = snapshot(&database.url(), &run, Order::Sorted).await;
    rows.expect("the rows")
}

/// What was made, in the order in which a learner's page lists it: by time, then by id.
async fn listed(database: &Database) -> String {
    let mut db = database.connect().await;
    let list = r#"SELECT string_agg(what, ' ' ORDER BY who, made, id) FROM (
                    SELECT "userId" AS who, "createdAt" AS made, id, source || ':' || "sourceRefId" AS what
                    FROM "PathwayXpEvent"
                    UNION ALL SELECT "userId" || ' badges', "earnedAt", id, slug FROM "PathwayBadge") made"#;
    let list: String = sqlx::query_scalar(list)
        .fetch_one(&mut db)
        .await
        .expect("the list");
    format!("listed {list}")
}

#[tokio::test]
async fn old_work_is_paid_as_node_paid_it() {
    on_a_database(async |database| {
        with_history(&database).await;
        let from = now_ms();
        let mut said = Vec::new();
        if let Some(root) = recorded_from() {
            let script = ["scripts/backfill-gamification.cjs"];
            let done = run_script(&root, "backend", &script, &database, &[]).expect("backfilled");
            assert!(!done.contains("ERROR"), "{done}");
        } else {
            said = backfilled(&database).await;
        }
        let mut paid = rows(&database, from).await;
        paid.push(listed(&database).await);
        golden(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/backfill/paid.txt"),
            &paid,
        );
        if recorded_from().is_some() {
            return;
        }

        for line in &said {
            for private in ["@example.org", "Modules", "Paid before"] {
                assert!(!line.contains(private), "{line}");
            }
        }
        assert!(
            said.iter().any(|line| line.starts_with("a-modules: +")),
            "{said:?}"
        );
        assert!(
            !said.iter().any(|line| line.contains("e-nothing")),
            "{said:?}"
        );
    })
    .await;
}

#[tokio::test]
async fn a_second_run_pays_nothing() {
    on_a_database(async |database| {
        with_history(&database).await;
        let from = now_ms();
        backfilled(&database).await;
        let once = rows(&database, from).await;
        let said = backfilled(&database).await;
        let mut twice = rows(&database, from).await;
        assert_eq!(
            said.last().map(String::as_str),
            Some("6 learners looked at: +0 XP, 0 new badges")
        );
        let mut once = once;
        once.sort();
        twice.sort();
        assert_eq!(once, twice);
    })
    .await;
}

/// A learner who plays while the backfill runs waits for it, and keeps both.
#[tokio::test]
async fn whoever_holds_the_row_goes_first() {
    on_a_database(async |database| {
        use sqlx::Connection as _;
        with_history(&database).await;
        let mut other = database.connect().await;
        let mut held = other.begin().await.expect("begun");
        let earned = r#"UPDATE "PathwayGamification" SET "totalXp" = "totalXp" + 10 WHERE "userId" = 'd-paid'"#;
        sqlx::raw_sql(earned).execute(&mut *held).await.expect("held");
        let event = r#"INSERT INTO "PathwayXpEvent" (id, "userId", amount, source) VALUES ('live', 'd-paid', 10, 'live')"#;
        sqlx::raw_sql(event).execute(&mut *held).await.expect("earned");
        let url = database.url();
        let waiting = tokio::spawn(async move { backfill(Some(&url), |_| {}).await });
        let waits = "SELECT count(*) FROM pg_stat_activity WHERE datname = current_database() AND wait_event_type = 'Lock'";
        while database.count(waits).await == 0 {
            assert!(!waiting.is_finished(), "it did not wait");
        }
        held.commit().await.expect("committed");
        waiting.await.expect("no panic").expect("backfilled");
        let agrees = r#"SELECT count(*) FROM "PathwayGamification" g WHERE "userId" = 'd-paid'
                        AND "totalXp" = (SELECT sum(amount) FROM "PathwayXpEvent" WHERE "userId" = 'd-paid')
                        AND EXISTS (SELECT 1 FROM "PathwayXpEvent" WHERE id = 'live')"#;
        assert_eq!(database.count(agrees).await, 1);
    })
    .await;
}

/// What is read for a sum must not change until the sum is written.
#[tokio::test]
async fn a_row_is_held_from_before_its_history_is_read() {
    on_a_database(async |database| {
        use sqlx::Connection as _;
        with_history(&database).await;
        let mut other = database.connect().await;
        let mut held = other.begin().await.expect("begun");
        // The badges are read last.
        let badges = r#"LOCK TABLE "PathwayBadge" IN ACCESS EXCLUSIVE MODE"#;
        sqlx::raw_sql(badges).execute(&mut *held).await.expect("held");
        let url = database.url();
        let waiting = tokio::spawn(async move { backfill(Some(&url), |_| {}).await });
        let waits = "SELECT count(*) FROM pg_stat_activity WHERE datname = current_database() AND wait_event_type = 'Lock'";
        while database.count(waits).await == 0 {
            assert!(!waiting.is_finished(), "it did not wait");
        }
        let free = r#"SELECT count(*) FROM (SELECT 1 FROM "PathwayGamification" WHERE "userId" = 'd-paid'
                      FOR UPDATE SKIP LOCKED) free"#;
        assert_eq!(database.count(free).await, 0);
        held.rollback().await.expect("let go");
        waiting.await.expect("no panic").expect("backfilled");
    })
    .await;
}

#[tokio::test]
async fn without_a_database_it_could_not_run() {
    for url in [
        None,
        Some(""),
        Some("  "),
        Some("postgresql://u@127.0.0.1:1/x_test"),
    ] {
        let refusal = backfill(url, |_| {}).await.expect_err("no database");
        assert_eq!(refusal.code, 2, "{url:?}");
    }
}

/// More learners than one transaction pays, and one of the first of them cannot be paid.
#[tokio::test]
async fn a_group_that_fails_keeps_nothing_and_the_next_is_paid() {
    on_a_database(async |database| {
        with_history(&database).await;
        database
            .run(
                r#"INSERT INTO "User" (id, name, role, "updatedAt")
                   SELECT 'n' || n, 'Many', 'student', now() FROM generate_series(101, 220) n;
                   INSERT INTO "PathwayCtfSolve" (id, "userId", "challengeSlug", category, difficulty)
                   SELECT id, id, 'one', 'web', 'easy' FROM "User" WHERE name = 'Many';
                   ALTER TABLE "PathwayBadge" ADD CONSTRAINT refused CHECK ("userId" <> 'a-modules');"#,
            )
            .await;
        let paid = r#"SELECT count(*) FROM "PathwayXpEvent" WHERE metadata ? 'backfilled'"#;
        let mut said = Vec::new();
        let url = database.url();
        let refusal = backfill(Some(&url), |line| said.push(line.to_owned())).await;
        let refusal = refusal.expect_err("one group failed");
        assert_eq!((refusal.code, refusal.reason.as_str()), (1, "100 learners were left as they were"));
        let failed: Vec<_> = said.iter().filter(|l| l.starts_with("not paid, because of ")).collect();
        assert!(failed.len() == 1 && failed[0].contains(": a-modules, b-labs, "), "{failed:?}");
        // A flag and the badge for it.
        let last = said.last().map(String::as_str);
        assert_eq!(last, Some("26 learners looked at: +1560 XP, 26 new badges"));
        assert_eq!(database.count(paid).await, 2 * 26);

        database.run(r#"ALTER TABLE "PathwayBadge" DROP CONSTRAINT refused"#).await;
        let said = backfilled(&database).await;
        assert!(said.last().is_some_and(|l| l.starts_with("126 learners looked at: ")), "{said:?}");
        let many = format!(r#"{paid} AND "userId" LIKE 'n%'"#);
        assert_eq!(database.count(&many).await, 2 * 120);
    })
    .await;
}
