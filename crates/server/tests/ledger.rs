//! `ledger check` on real databases: what the server's own payments leave agrees, what was lost is
//! found and put right, and what cannot be told stays.

use std::collections::HashMap;
use std::time::Duration;

use brightboost_parity::scratch::{Database, on_a_database};
use brightboost_parity::snapshot::{Order, Run, differences, snapshot};
use brightboost_parity::world::now_ms;
use brightboost_server::db::Db;
use brightboost_server::jobs::{ledger::check, seed::seed, target::Settings};
use brightboost_server::release::{Mode, release};
use brightboost_server::services::rewards::{Award, Finish, Play, make_avatar, reward};
use sqlx::Connection as _;

/// The curriculum, and learners of every kind. The activity ids are the seed's own.
const LEARNERS: &str = r#"
INSERT INTO "User" (id, name, email, role, "createdAt", "updatedAt")
SELECT id, 'Somebody Real', id || '@example.org', 'student', '2026-01-01', '2026-01-01'
FROM unnest(ARRAY['a-right', 'b-behind', 'c-none', 'd-ability', 'e-given', 'f-total', 'g-opened', 'h-studio', 'i-gone', 'j-points', 'k-short']) id;
INSERT INTO "Progress" (id, "studentId", "activityId", "moduleSlug", status, "updatedAt")
SELECT who || n, who, (ARRAY['lost-steps', 'tank-trek', 'bounce-buds', 'rhyme-ride'])[n], 'x', 'COMPLETED', '2026-01-02'
FROM (VALUES ('a-right', 4), ('b-behind', 4), ('c-none', 3), ('d-ability', 4), ('e-given', 2), ('g-opened', 2)) p(who, many),
     generate_series(1, many) n;
INSERT INTO "Progress" (id, "studentId", "activityId", "moduleSlug", status, "updatedAt")
VALUES ('h1', 'h-studio', 'great-work', 'x', 'COMPLETED', '2026-01-02'), ('a9', 'a-right', 'biotrail', 'x', 'IN_PROGRESS', '2026-01-02'),
  ('k1', 'k-short', 'lost-steps', 'x', 'COMPLETED', '2026-01-02'),
  -- Nobody can tell any more whether these two had rounds.
  ('i1', 'i-gone', 'gone-one', 'x', 'COMPLETED', '2026-01-02'), ('i2', 'i-gone', 'gone-two', 'x', 'COMPLETED', '2026-01-02');
INSERT INTO "Avatar" (id, "studentId", level, xp, stage, archetype) VALUES
  ('a', 'a-right', 3, 400, 'GENERAL', 'QUANTUM'), ('b', 'b-behind', 2, 300, 'GENERAL', NULL),
  ('d', 'd-ability', 3, 400, 'SPECIALIZED', 'AI'), ('e', 'e-given', 9, 5000, 'GENERAL', NULL),
  ('g', 'g-opened', 1, 0, 'GENERAL', NULL), ('i', 'i-gone', 2, 110, 'GENERAL', NULL),
  ('k', 'k-short', 1, 20, 'GENERAL', NULL);
-- A list of no rounds pays like none.
UPDATE "Activity" SET content = '{"rounds":[]}' WHERE id = 'lost-steps';
UPDATE "Avatar" SET speed = 1, control = 1, focus = 1 WHERE id = 'b';
INSERT INTO "UnlockedAbility" (id, "avatarId", "abilityId")
SELECT 'one', 'd', id FROM "Ability" WHERE archetype = 'AI' AND "reqLevel" = 1 LIMIT 1;
INSERT INTO "PathwayXpEvent" (id, "userId", amount, source) VALUES ('p1', 'f-total', 45, 'x'), ('p2', 'f-total', 10, 'x'), ('p3', 'j-points', 55, 'x');
INSERT INTO "PathwayGamification" ("userId", "totalXp", "currentLevel", "currentStreak", "updatedAt")
VALUES ('f-total', 45, 1, 6, '2026-01-02');
"#;

async fn with_learners(database: &Database) {
    let done = release(&database.url(), Mode::Apply).await;
    done.expect("an up-to-date database");
    let settings = Settings {
        database_url: Some(database.url()),
        ..Settings::default()
    };
    seed(&settings, |_| {}).await.expect("seeded");
    database.run(LEARNERS).await;
}

async fn checked(database: &Database, repair: bool) -> (Option<u8>, Vec<String>) {
    let mut said = Vec::new();
    let done = check(Some(&database.url()), repair, |line| {
        said.push(line.to_owned())
    })
    .await;
    (done.err().map(|refusal| refusal.code), said)
}

/// Those a line begins with, and whether it is about something that cannot be told.
fn named(said: &[String]) -> Vec<(&str, bool)> {
    let lines = said.iter().filter_map(|line| line.split_once(": "));
    lines
        .filter(|(id, _)| !id.contains(' '))
        .map(|(id, what)| (id, what.starts_with("cannot tell")))
        .collect()
}

async fn rows(database: &Database) -> Vec<String> {
    let run = Run {
        from_ms: 0,
        to_ms: now_ms(),
        passwords: &HashMap::new(),
    };
    let rows = snapshot(&database.url(), &run, Order::Sorted).await;
    rows.expect("the rows")
}

/// Runs the check beside a transaction that has done `held`, until it waits for that. Then `meanwhile`
/// looks, or does something in the same transaction, which is committed.
async fn beside(
    database: &Database,
    repair: bool,
    held: &str,
    meanwhile: &str,
    seen: Option<&str>,
) -> (Vec<String>, i64) {
    let mut other = database.connect().await;
    let mut other = other.begin().await.expect("begun");
    let held = sqlx::raw_sql(sqlx::AssertSqlSafe(held.to_owned())).execute(&mut *other);
    held.await.expect("held");
    let url = database.url();
    let waiting = tokio::spawn(async move {
        let mut said = Vec::new();
        let done = check(Some(&url), repair, |line| said.push(line.to_owned())).await;
        done.map(|()| said)
    });
    while database.count(WAITS).await == 0 {
        assert!(!waiting.is_finished(), "it did not wait");
    }
    let seen = match seen {
        Some(query) => database.count(query).await,
        None => 0,
    };
    let more = sqlx::raw_sql(sqlx::AssertSqlSafe(meanwhile.to_owned())).execute(&mut *other);
    more.await.expect("done");
    other.commit().await.expect("committed");
    let said = waiting.await.expect("no panic").expect("nobody differs");
    (said, seen)
}

const WAITS: &str = "SELECT count(*) FROM pg_stat_activity WHERE datname = current_database() AND wait_event_type = 'Lock'";

const UNSURE: [(&str, bool); 2] = [("e-given", true), ("explorer-set2", true)];

#[tokio::test]
async fn what_was_lost_is_found_and_put_right_and_the_rest_stays() {
    on_a_database(async |database| {
        with_learners(&database).await;
        let before = rows(&database).await;
        let (code, said) = checked(&database, false).await;
        assert_eq!(code, Some(1), "{said:?}");
        let wrong = ["b-behind", "c-none", "d-ability", "f-total", "g-opened", "j-points", "k-short"];
        let mut want: Vec<_> = wrong.iter().map(|id| (*id, false)).chain(UNSURE).collect();
        want.sort_unstable();
        assert_eq!(named(&said), want, "{said:#?}");
        for line in &said {
            assert!(!line.contains("Real") && !line.contains('@'), "{line}");
        }
        assert_eq!(rows(&database).await, before, "a check writes nothing");

        let (code, said) = checked(&database, true).await;
        assert_eq!(code, None, "{said:#?}");
        let after = rows(&database).await;
        let changed = differences(&before, &after);
        let tables = ["Avatar ", "UnlockedAbility ", "PathwayGamification "];
        for line in &changed {
            assert!(tables.iter().any(|table| line[2..].starts_with(table)), "{line}");
            assert!(!line.contains("e-given") && !line.contains("explorer"), "{line}");
        }
        let right = r#"SELECT count(*) FROM (VALUES
              ('a-right', 3, 400), ('b-behind', 3, 400), ('c-none', 2, 250), ('d-ability', 3, 400),
              ('e-given', 9, 5000), ('g-opened', 2, 200), ('k-short', 1, 50)) AS v(id, level, xp)
            JOIN "Avatar" a ON a."studentId" = v.id AND a.level = v.level AND a.xp = v.xp"#;
        assert_eq!(database.count(right).await, 7);
        let stats = r#"SELECT count(*) FROM "Avatar" WHERE id = 'b' AND speed = 1 AND control = 1 AND focus = 1"#;
        assert_eq!(database.count(stats).await, 1, "a repair keeps them");
        let total = r#"SELECT count(*) FROM "PathwayGamification"
                       WHERE "totalXp" = 55 AND "currentLevel" = 2
                         AND "currentStreak" = CASE "userId" WHEN 'f-total' THEN 6 WHEN 'j-points' THEN 0 END"#;
        assert_eq!(database.count(total).await, 2);
        let missing = r#"SELECT count(*) FROM "Ability" b WHERE archetype = 'AI' AND "reqLevel" <= 3
                         AND NOT EXISTS (SELECT 1 FROM "UnlockedAbility" WHERE "avatarId" = 'd' AND "abilityId" = b.id)"#;
        assert_eq!(database.count(missing).await, 0);

        let (code, said) = checked(&database, true).await;
        assert_eq!((code, named(&said)), (None, UNSURE.to_vec()), "{said:#?}");
        assert_eq!(rows(&database).await, after, "a second repair writes nothing");
    })
    .await;
}

/// Whatever the server pays, by its own functions, the check agrees with.
#[tokio::test]
async fn what_the_server_paid_agrees() {
    on_a_database(async |database| {
        with_learners(&database).await;
        checked(&database, true).await;
        let pool = Db::new(&database.url(), Duration::from_secs(5)).expect("a pool");
        let rounds =
            r#"UPDATE "Activity" SET content = '{"rounds":[1,2,3]}' WHERE id = 'biotrail'"#;
        database.run(rounds).await;
        for (student, activity, played, upper) in [
            ("a-right", "biotrail", Some(0), false),
            ("a-right", "maze-maps", None, true),
            ("d-ability", "maze-maps", None, false),
            ("d-ability", "biotrail", Some(2), true),
            ("h-studio", "biotrail", Some(1), false),
            ("h-studio", "tank-trek", None, true),
        ] {
            make_avatar(&pool, student).await.expect("an avatar");
            let play = Play {
                rounds_completed: played,
                ..Play::default()
            };
            let finish = Finish {
                student,
                activity,
                slug: "x",
                lesson: "x",
                seconds: 1,
                attempt: None,
                report: None,
            };
            let award = Award::of(&play, 3, upper);
            let paid = reward(&pool, &finish, &award, None).await.expect("paid");
            assert!(paid.is_some(), "{student} {activity}");
        }
        pool.close().await;
        let (code, said) = checked(&database, false).await;
        assert_eq!((code, named(&said)), (None, UNSURE.to_vec()), "{said:#?}");
    })
    .await;
}

/// A finish that is on its way holds the avatar. The repair waits, and counts it.
#[tokio::test]
async fn a_repair_waits_for_a_finish() {
    on_a_database(async |database| {
        with_learners(&database).await;
        let mut other = database.connect().await;
        let mut finish = other.begin().await.expect("begun");
        let half = r#"INSERT INTO "Progress" (id, "studentId", "activityId", "moduleSlug", status, "updatedAt")
                        VALUES ('late', 'b-behind', 'biotrail', 'x', 'COMPLETED', now());
                      UPDATE "Avatar" SET xp = xp + 150, level = 3 WHERE id = 'b';"#;
        sqlx::raw_sql(half).execute(&mut *finish).await.expect("half a finish");
        let url = database.url();
        let waiting = tokio::spawn(async move { check(Some(&url), true, |_| {}).await });
        while database.count(WAITS).await == 0 {
            assert!(!waiting.is_finished(), "it did not wait");
        }
        finish.commit().await.expect("committed");
        waiting.await.expect("no panic").expect("repaired");
        let right = r#"SELECT count(*) FROM "Avatar" WHERE id = 'b' AND level = 3 AND xp = 450"#;
        assert_eq!(database.count(right).await, 1);
    })
    .await;
}

/// `Progress`, then `Avatar`, then the sum of Pathways: another order would wait for a finish that waits
/// for it.
#[tokio::test]
async fn a_repair_takes_the_locks_of_a_finish_in_their_order() {
    on_a_database(async |database| {
        with_learners(&database).await;
        let total = r#"INSERT INTO "PathwayGamification" ("userId", "updatedAt") VALUES ('b-behind', now())"#;
        database.run(total).await;
        let free = |table: &str, of: &str| {
            format!(r#"SELECT count(*) FROM (SELECT 1 FROM "{table}" WHERE "{of}" = 'b-behind' FOR UPDATE SKIP LOCKED) free"#)
        };
        let hold = |table: &str, of: &str| {
            format!(r#"SELECT 1 FROM "{table}" WHERE "{of}" = 'b-behind' FOR UPDATE"#)
        };
        for (held, looked_at, are_free) in [
            (("Progress", "studentId"), ("Avatar", "studentId"), 1),
            (("Avatar", "studentId"), ("Progress", "studentId"), 0),
            (("Avatar", "studentId"), ("PathwayGamification", "userId"), 1),
            (("PathwayGamification", "userId"), ("Avatar", "studentId"), 0),
        ] {
            database.run(r#"UPDATE "Avatar" SET level = 2, xp = 300 WHERE id = 'b'"#).await;
            let hold = hold(held.0, held.1);
            let look = free(looked_at.0, looked_at.1);
            let (_, seen) = beside(&database, true, &hold, "", Some(&look)).await;
            assert_eq!(seen, are_free, "waits for {held:?}: {looked_at:?}");
        }
    })
    .await;
}

#[tokio::test]
async fn a_repair_that_fails_is_told_and_the_others_are_done() {
    on_a_database(async |database| {
        with_learners(&database).await;
        let refuse =
            r#"ALTER TABLE "Avatar" ADD CONSTRAINT refused CHECK (id <> 'b' OR level < 3)"#;
        database.run(refuse).await;
        let (code, said) = checked(&database, true).await;
        assert_eq!(code, Some(1), "{said:#?}");
        let told = said
            .iter()
            .any(|l| l.starts_with("b-behind: not repaired: "));
        assert!(told, "{said:#?}");
        let last = said.last().expect("a sum");
        assert!(last.contains(": 7 differ, 6 repaired; "), "{last}");
        let (_, said) = checked(&database, false).await;
        assert_eq!(
            named(&said),
            [("b-behind", false), UNSURE[0], UNSURE[1]],
            "{said:#?}"
        );
    })
    .await;
}

/// What is paid while it reads is all there or not at all.
#[tokio::test]
async fn a_check_is_of_one_moment() {
    on_a_database(async |database| {
        with_learners(&database).await;
        checked(&database, true).await;
        // The abilities are read with the learners, after the rules.
        let held = r#"LOCK TABLE "UnlockedAbility" IN ACCESS EXCLUSIVE MODE"#;
        let later = r#"UPDATE "Avatar" SET xp = 1 WHERE id = 'a'"#;
        let (said, _) = beside(&database, false, held, later, None).await;
        assert_eq!(named(&said), UNSURE, "{said:#?}");
        assert_eq!(checked(&database, false).await.0, Some(1));
    })
    .await;
}

#[tokio::test]
async fn a_game_that_is_not_where_it_belongs_is_missed() {
    on_a_database(async |database| {
        with_learners(&database).await;
        checked(&database, true).await;
        let good = "every game of the curriculum is in its place";
        assert!(checked(&database, false).await.1.contains(&good.to_owned()));
        for (hide, show, id) in [
            (
                r#"UPDATE "Module" SET published = false WHERE slug = 'k2-stem-tank-trek'"#,
                r#"UPDATE "Module" SET published = true WHERE slug = 'k2-stem-tank-trek'"#,
                "tank-trek",
            ),
            (
                r#"UPDATE "Activity" SET kind = 'INFO' WHERE id = 'biotrail'"#,
                r#"UPDATE "Activity" SET kind = 'INTERACT' WHERE id = 'biotrail'"#,
                "biotrail",
            ),
            (
                r#"UPDATE "Activity" SET id = 'moved' WHERE id = 'track-maker'"#,
                r#"UPDATE "Activity" SET id = 'track-maker' WHERE id = 'moved'"#,
                "track-maker",
            ),
            (
                r#"UPDATE "Module" SET slug = 'moved' WHERE slug = 'k2-stem-tank-trek'"#,
                r#"UPDATE "Module" SET slug = 'k2-stem-tank-trek' WHERE slug = 'moved'"#,
                "tank-trek",
            ),
        ] {
            database.run(hide).await;
            let (code, said) = checked(&database, true).await;
            assert_eq!(code, Some(1));
            let line = format!("missing, unpublished or misplaced games: {id}");
            assert!(said.contains(&line), "{said:?}");
            database.run(show).await;
        }
        assert_eq!(checked(&database, false).await.0, None);
    })
    .await;
}

#[tokio::test]
async fn without_a_database_it_could_not_tell() {
    for url in [None, Some(""), Some("postgresql://u@127.0.0.1:1/x_test")] {
        let refusal = check(url, false, |_| {}).await.expect_err("no database");
        assert_eq!(refusal.code, 2, "{url:?}");
    }
}
