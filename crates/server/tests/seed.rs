//! The seed on real databases. `seed/*.txt` is what the database held after the Node seed did the same.
//!
//! After a wanted change of `seed/`, `BB_WRITE_GOLDEN=1 cargo test -p brightboost-server --test seed`
//! writes those files anew; their diff in the pull request is what the change does to a database.
//! `BB_RECORD_NODE=<checkout of the Node server>` writes them from the Node seed.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use brightboost_parity::scratch::{
    Database, compared, golden, on_a_database, recorded_from, run_script,
};
use brightboost_parity::snapshot::{Order, Run, differences, snapshot};
use brightboost_parity::world::now_ms;
use brightboost_server::jobs::seed::seed;
use brightboost_server::jobs::target::{Refusal, Settings};
use brightboost_server::release::{Mode, release};
use sqlx::Connection as _;

const CHANGED: &str = include_str!("seed/changed.sql");
const CLASSROOM: &str = include_str!("seed/classroom.sql");

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

async fn migrated(database: &Database) {
    let done = release(&database.url(), Mode::Apply).await;
    done.expect("an up-to-date database");
}

async fn seeded(database: &Database, reset: Option<&str>) -> Result<Vec<String>, Refusal> {
    let settings = Settings {
        database_url: Some(database.url()),
        reset: reset.map(str::to_owned),
        ..Settings::default()
    };
    let mut said = Vec::new();
    seed(&settings, |line| said.push(line.to_owned())).await?;
    Ok(said)
}

/// The same by the Node seed while its rows are recorded.
async fn seeded_for_the_record(database: &Database, reset: Option<&str>) {
    let Some(root) = recorded_from() else {
        seeded(database, reset).await.expect("seeded");
        return;
    };
    let reset: Vec<_> = reset
        .map(|reset| ("SEED_RESET", reset))
        .into_iter()
        .collect();
    run_script(&root, "backend", &["prisma/seed.cjs"], database, &reset).expect("seeded");
}

fn passwords() -> HashMap<String, String> {
    let file = std::fs::read_to_string(root().join("seed/demo.json")).expect("seed/demo.json");
    let file: serde_json::Value = serde_json::from_str(&file).expect("JSON");
    let users = file["users"].as_array().expect("users").iter();
    let mut all: HashMap<String, String> = users
        .filter_map(|user| {
            let of = |key: &str| user.get(key)?.as_str().map(str::to_owned);
            Some((of("email")?, of("password")?))
        })
        .collect();
    // `changed.sql` gives the student another address.
    all.insert("moved@test.com".into(), all["student@test.com"].clone());
    all
}

async fn rows(database: &Database, from_ms: i64, order: Order) -> Vec<String> {
    let run = Run {
        from_ms,
        to_ms: now_ms(),
        passwords: &passwords(),
    };
    snapshot(&database.url(), &run, order)
        .await
        .expect("the rows")
}

fn file(name: &str) -> PathBuf {
    root().join("crates/server/tests/seed").join(name)
}

/// The rows in the order they are stored in, which a list without an `ORDER BY` shows. The parts of a
/// module are never listed so, and Node stored them in another order on every run: they are sorted.
async fn stored(database: &Database, from_ms: i64) -> Vec<String> {
    let mut rows = rows(database, from_ms, Order::Stored).await;
    let table = |row: &String| row.split(' ').next().map(str::to_owned);
    for part in rows.chunk_by_mut(|a, b| table(a) == table(b)) {
        if ["Unit ", "Lesson ", "Activity "]
            .iter()
            .any(|table| part[0].starts_with(table))
        {
            part.sort();
        }
    }
    rows
}

fn is_the_order(recorded: &[String], rows: &[String]) {
    assert!(recorded == rows, "the rows are stored in another order");
}

#[tokio::test]
async fn an_empty_database_gets_the_rows_node_wrote() {
    on_a_database(async |database| {
        migrated(&database).await;
        let from = now_ms();
        // Its name allows a wipe, which finds nothing here.
        seeded_for_the_record(&database, None).await;
        let found = stored(&database, from).await;
        is_the_order(&golden(&file("fresh.txt"), &found), &found);
    })
    .await;
}

/// What lists sort the demo rows by.
const LISTED_BY: [(&str, &str); 4] = [
    ("Course", "createdAt"),
    ("GamePersonalBest", "lastPlayedAt"),
    ("PathwayCohort", "createdAt"),
    ("Progress", "updatedAt"),
];

#[tokio::test]
async fn a_list_by_time_shows_the_rows_in_the_order_node_wrote_them() {
    on_a_database(async |database| {
        migrated(&database).await;
        // The second changes the times of what it refreshes.
        for round in ["first", "second"] {
            seeded(&database, Some("false")).await.expect("seeded");
            let mut db = sqlx::PgConnection::connect(&database.url())
                .await
                .expect("a connection");
            for (table, time) in LISTED_BY {
                let rows = format!(
                    r#"SELECT count(*), count(DISTINCT "{time}"),
                              array_agg(id ORDER BY "{time}") = array_agg(id ORDER BY id)
                       FROM "{table}""#
                );
                let (rows, times, in_order): (i64, i64, bool) =
                    sqlx::query_as(sqlx::AssertSqlSafe(rows))
                        .fetch_one(&mut db)
                        .await
                        .expect("the rows");
                assert!(rows > 1, "{table}: a list of one proves nothing");
                assert_eq!(rows, times, "{table}, {round} seed: rows of one moment");
                assert!(in_order, "{table}, {round} seed: another order");
            }
        }
    })
    .await;
}

#[tokio::test]
async fn a_second_seed_refreshes_what_node_refreshed_and_keeps_the_rest() {
    on_a_database(async |database| {
        migrated(&database).await;
        let from = now_ms();
        seeded_for_the_record(&database, Some("false")).await;
        database.run(CHANGED).await;
        seeded_for_the_record(&database, Some("false")).await;
        let once = rows(&database, from, Order::Sorted).await;
        golden(&file("changed.txt"), &once);
        // From here on nothing changes any more, except that each new hash ends its owner's sessions.
        let end = r#"UPDATE "User" SET "sessionVersion" = 0"#;
        database.run(end).await;
        let once = rows(&database, from, Order::Sorted).await;
        seeded_for_the_record(&database, Some("false")).await;
        database.run(end).await;
        let twice = rows(&database, from, Order::Sorted).await;
        assert_eq!(differences(&once, &twice), Vec::<String>::new());
    })
    .await;
}

#[tokio::test]
async fn a_classroom_that_was_there_before_is_taken_over_as_node_did() {
    on_a_database(async |database| {
        migrated(&database).await;
        let from = now_ms();
        database.run(CLASSROOM).await;
        seeded_for_the_record(&database, Some("false")).await;
        let found = rows(&database, from, Order::Sorted).await;
        golden(&file("classroom.txt"), &found);
    })
    .await;
}

/// Content for one part of a module that was moved or renamed by hand cannot be written twice.
/// Node failed half way through; here nothing is left behind.
#[tokio::test]
async fn a_seed_that_fails_changes_nothing() {
    on_a_database(async |database| {
        migrated(&database).await;
        let from = now_ms();
        seeded(&database, Some("false")).await.expect("seeded");
        database
            .run(r#"UPDATE "Lesson" SET title = 'Renamed' WHERE title = 'Lost Steps'"#)
            .await;
        let before = rows(&database, from, Order::Sorted).await;
        let refusal = seeded(&database, Some("false")).await.expect_err("refused");
        assert!(refusal.reason.contains("Activity_pkey"), "{refusal:?}");
        assert!(
            refusal.reason.ends_with("Nothing was changed."),
            "{refusal:?}"
        );
        let after = rows(&database, from, Order::Sorted).await;
        assert_eq!(differences(&before, &after), Vec::<String>::new());
    })
    .await;
}

/// #812: the wipe leaves classes alone, so a class that needs its teacher stops it.
#[tokio::test]
async fn a_wipe_empties_what_it_may_and_says_what_stops_it() {
    on_a_database(async |database| {
        migrated(&database).await;
        let from = now_ms();
        database
            .run(
                r#"INSERT INTO "User" (id, name, role, "updatedAt") VALUES ('gone', 'Gone', 'student', now());
                   INSERT INTO "Avatar" (id, "studentId") VALUES ('gone', 'gone');
                   INSERT INTO "Ability" (id, name, archetype, "reqLevel", config)
                     VALUES ('gone', 'Gone', 'AI', 1, '{}');
                   INSERT INTO "UnlockedAbility" (id, "avatarId", "abilityId") VALUES ('gone', 'gone', 'gone');
                   INSERT INTO "Progress" (id, "studentId", "activityId", "moduleSlug", status, "updatedAt")
                     VALUES ('gone', 'gone', 'x', 'x', 'COMPLETED', now());
                   INSERT INTO "Match" (id, "player1Id", band, "updatedAt")
                     VALUES ('gone', 'gone', 'x', now());
                   INSERT INTO "Module" (id, slug, title, description, level)
                     VALUES ('gone', 'gone', 'x', 'x', 'x');"#,
            )
            .await;
        let said = seeded(&database, None).await.expect("seeded");
        assert!(said.iter().any(|line| line.starts_with("emptied ")), "{said:?}");
        let found = stored(&database, from).await;
        is_the_order(&compared(&file("fresh.txt"), &found), &found);

        let refusal = seeded(&database, None).await.expect_err("stopped by a class");
        assert_eq!(refusal.code, 1);
        for part in ["the wipe failed at User", "SEED_RESET=false", "Nothing was changed."] {
            assert!(refusal.reason.contains(part), "{refusal:?}");
        }
        let found = stored(&database, from).await;
        is_the_order(&compared(&file("fresh.txt"), &found), &found);
    })
    .await;
}

/// Rows of somebody else with the titles and the address that the seed looks for.
#[tokio::test]
async fn what_only_looks_like_the_seeds_own_stays() {
    on_a_database(async |database| {
        migrated(&database).await;
        database
            .run(
                r#"INSERT INTO "User" (id, name, role, "updatedAt") VALUES ('own', 'Own', 'teacher', now());
                   INSERT INTO "Module" (id, slug, title, description, level) VALUES ('own', 'own', 'x', 'x', 'x');
                   INSERT INTO "Unit" (id, "moduleId", title, "order", "teacherId")
                     VALUES ('own', 'own', 'Unit 1: Step Power', 1, 'own');
                   INSERT INTO "Lesson" (id, "unitId", title, "order") VALUES ('own', 'own', 'Own', 1);
                   INSERT INTO "Activity" (id, "lessonId", title, kind, "order", content)
                     VALUES ('own', 'own', 'Build a Bot', 'INTERACT', 1, 'mine');"#,
            )
            .await;
        seeded(&database, Some("false")).await.expect("seeded");
        database
            .run(
                r#"UPDATE "User" SET email = 'moved@test.com', password = 'old' WHERE id = 'student-123';
                   UPDATE "User" SET email = 'student@test.com', password = 'own' WHERE id = 'own';
                   UPDATE "Activity" SET content = NULL WHERE id = 'gotcha-gears';"#,
            )
            .await;
        seeded(&database, Some("false")).await.expect("seeded");
        for (query, want) in [
            (r#"SELECT count(*) FROM "Activity" WHERE id = 'own' AND content = 'mine'"#, 1),
            (r#"SELECT count(*) FROM "Lesson" WHERE "unitId" = 'own'"#, 1),
            (r#"SELECT count(*) FROM "User" WHERE id = 'own' AND password = 'own'"#, 1),
            (r#"SELECT count(*) FROM "User" WHERE id = 'student-123' AND password = 'old'"#, 0),
            // A teacher writes rounds into this one. An empty one gets the first ones back.
            (r#"SELECT count(*) FROM "Activity" WHERE id = 'gotcha-gears' AND content IS NULL"#, 0),
        ] {
            assert_eq!(database.count(query).await, want, "{query}");
        }

        // Found by the address alone, so whoever has the id now stops the seed, as it stopped Node's.
        let moved = r#"UPDATE "User" SET email = 'elsewhere@test.com' WHERE id = 'explorer-set2'"#;
        database.run(moved).await;
        let refusal = seeded(&database, Some("false")).await.expect_err("refused");
        assert!(refusal.reason.contains("User_pkey"), "{refusal:?}");
    })
    .await;
}

#[tokio::test]
async fn a_seed_that_fails_after_its_wipe_gives_everything_back() {
    on_a_database(async |database| {
        migrated(&database).await;
        let from = now_ms();
        database
            .run(
                r#"INSERT INTO "User" (id, name, role, "updatedAt") VALUES ('mine', 'Mine', 'student', now());
                   ALTER TABLE "Module" ADD CONSTRAINT refused CHECK (slug <> 'k2-stem-tank-trek')"#,
            )
            .await;
        let before = rows(&database, from, Order::Sorted).await;
        let refusal = seeded(&database, None).await.expect_err("refused");
        assert!(refusal.reason.contains(r#"constraint "refused""#), "{refusal:?}");
        let after = rows(&database, from, Order::Sorted).await;
        assert_eq!(differences(&before, &after), Vec::<String>::new());
    })
    .await;
}

/// A deploy that starts two servers seeds twice.
#[tokio::test]
async fn two_seeds_at_once_take_turns() {
    on_a_database(async |database| {
        migrated(&database).await;
        let from = now_ms();
        let no = Some("false");
        let (one, other) = tokio::join!(seeded(&database, no), seeded(&database, no));
        one.expect("seeded");
        other.expect("seeded as well");
        let made_twice = r#"SELECT count(*) FROM (
            SELECT name FROM "Ability" GROUP BY name, archetype HAVING count(*) > 1
            UNION ALL SELECT title FROM "Unit" GROUP BY title, "moduleId" HAVING count(*) > 1) twice"#;
        assert_eq!(database.count(made_twice).await, 0);
        let end = r#"UPDATE "User" SET "sessionVersion" = 0"#;
        database.run(end).await;
        let both = rows(&database, from, Order::Sorted).await;
        seeded(&database, no).await.expect("seeded");
        database.run(end).await;
        let more = rows(&database, from, Order::Sorted).await;
        assert_eq!(differences(&both, &more), Vec::<String>::new());
    })
    .await;
}

/// The program itself: what a deploy and a developer run. Refusals come before any connection.
#[tokio::test]
async fn the_program_says_with_its_exit_code_how_it_went() {
    let run = |settings: &[(&str, &str)]| {
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_brightboost-server"));
        command
            .arg("seed")
            .env_clear()
            .envs(settings.iter().copied());
        let out = command.output().expect("it runs");
        let text = [out.stdout, out.stderr].concat();
        (out.status.code(), String::from_utf8(text).expect("text"))
    };
    let remote = (
        "DATABASE_URL",
        "postgresql://u:hidden@db.example.com/x_test",
    );
    let (code, said) = run(&[remote]);
    assert_eq!(code, Some(1), "{said}");
    assert!(said.contains("host=db.example.com database=x_test") && !said.contains("hidden"));
    assert_eq!(run(&[]).0, Some(2));
    let nobody = ("DATABASE_URL", "postgresql://u@127.0.0.1:1/x_test");
    assert_eq!(run(&[nobody, ("NODE_ENV", "production")]).0, Some(1));
    assert_eq!(run(&[nobody]).0, Some(2));
    // Asked for on purpose, it goes as far as the database, which is not there.
    let asked = ("SEED_ALLOW_PRODUCTION", "true");
    assert_eq!(run(&[nobody, ("NODE_ENV", "production"), asked]).0, Some(2));
    on_a_database(async move |database| {
        migrated(&database).await;
        let kept = r#"INSERT INTO "User" (id, name, role, "updatedAt") VALUES ('mine', 'Mine', 'student', now())"#;
        database.run(kept).await;
        let url = database.url();
        let (code, said) = run(&[("DATABASE_URL", &url), ("SEED_RESET", "false")]);
        assert_eq!(code, Some(0), "{said}");
        assert!(database.count(r#"SELECT count(*) FROM "Module""#).await > 0);
        let kept = r#"SELECT count(*) FROM "User" WHERE id = 'mine'"#;
        assert_eq!(database.count(kept).await, 1, "SEED_RESET=false");
    })
    .await;
}
