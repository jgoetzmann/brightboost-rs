//! `release` on real databases: one that Prisma built, one without a ledger, one that drifted.
//! `BB_PG_URL` names a Postgres to use; without it the tests start their own.

use std::path::{Path, PathBuf};

use aws_lc_rs::digest::{SHA256, digest};
use brightboost_parity::scratch::{Database, on_a_database};
use brightboost_server::release::{Mode, listing, release};

const PROVED: &str = "the schema is the one this release needs";

async fn has_ledger(database: &Database) -> bool {
    let query = "SELECT count(*) FROM pg_class WHERE relname = '_sqlx_migrations'";
    database.count(query).await == 1
}

async fn apply(database: &Database) -> Result<Vec<String>, String> {
    release(&database.url(), Mode::Apply).await
}

fn ran(said: &[String]) -> usize {
    said.iter().filter(|l| l.starts_with("ran ")).count()
}

fn adopted(said: &[String]) -> usize {
    said.iter()
        .filter(|l| l.ends_with("was already here"))
        .count()
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Name and text of every migration, oldest first.
fn migrations() -> Vec<(String, String)> {
    let entries = std::fs::read_dir(root().join("migrations")).expect("migrations/");
    let paths = entries.map(|entry| entry.expect("an entry").path());
    let mut all: Vec<(String, String)> = paths
        .filter(|path| path.extension().is_some_and(|e| e == "sql"))
        .map(|path| {
            let name = path.file_stem().expect("a name").to_string_lossy();
            let text = std::fs::read_to_string(&path).expect("a migration");
            (name.into_owned(), text)
        })
        .collect();
    let version = |name: &str| name.split('_').next().and_then(|v| v.parse::<u64>().ok());
    all.sort_by_key(|(name, _)| version(name));
    all
}

fn sha256(text: &str) -> String {
    let hash = digest(&SHA256, text.as_bytes());
    hash.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

/// The first `count` migrations as `prisma migrate deploy` leaves them, its ledger included.
async fn as_prisma(database: &Database, count: usize) {
    database
        .run(
            "CREATE TABLE _prisma_migrations (
               id VARCHAR(36) PRIMARY KEY NOT NULL, checksum VARCHAR(64) NOT NULL,
               finished_at TIMESTAMPTZ, migration_name VARCHAR(255) NOT NULL, logs TEXT,
               rolled_back_at TIMESTAMPTZ, started_at TIMESTAMPTZ NOT NULL DEFAULT now(),
               applied_steps_count INTEGER NOT NULL DEFAULT 0)",
        )
        .await;
    for (name, text) in migrations().iter().take(count) {
        database.run(text).await;
        let hash = sha256(text);
        let row = format!(
            "INSERT INTO _prisma_migrations (id, checksum, finished_at, migration_name, applied_steps_count)
             VALUES (gen_random_uuid()::text, '{hash}', now(), '{name}', 1)"
        );
        database.run(&row).await;
    }
}

#[tokio::test]
async fn an_empty_database_gets_every_migration_and_then_none() {
    on_a_database(async |database| {
        let all = migrations().len();
        let said = apply(&database).await.expect("a release");
        assert_eq!((ran(&said), adopted(&said)), (all, 0), "{said:?}");
        let said = apply(&database).await.expect("a second release");
        assert_eq!(said, [PROVED]);
    })
    .await;
}

/// `BB_WRITE_SCHEMA=1 cargo test -p brightboost-server --test release` writes the page anew.
#[tokio::test]
async fn schema_txt_is_what_the_migrations_make() {
    on_a_database(async |database| {
        for (_, text) in migrations() {
            database.run(&text).await;
        }
        let made = listing(&database.url()).await.expect("a listing");
        let file = root().join("migrations/schema.txt");
        if std::env::var_os("BB_WRITE_SCHEMA").is_some() {
            std::fs::write(&file, &made).expect("written");
        }
        let recorded = std::fs::read_to_string(&file).expect("schema.txt");
        for (made, recorded) in made.lines().zip(recorded.lines()) {
            assert_eq!(made, recorded, "write the page anew, see above");
        }
        assert_eq!(made.len(), recorded.len());
    })
    .await;
}

#[tokio::test]
async fn a_database_prisma_built_is_taken_over() {
    on_a_database(async |database| {
        let all = migrations().len();
        as_prisma(&database, all).await;
        let said = apply(&database).await.expect("a release");
        assert_eq!((ran(&said), adopted(&said)), (0, all), "{said:?}");
        // Node can still start: its ledger is as it was.
        let kept = "SELECT count(*) FROM _prisma_migrations WHERE finished_at IS NOT NULL";
        assert_eq!(database.count(kept).await, all as i64);
        let ours = "SELECT count(*) FROM _sqlx_migrations WHERE success";
        assert_eq!(database.count(ours).await, all as i64);
    })
    .await;
}

#[tokio::test]
async fn what_prisma_had_not_run_yet_is_run() {
    on_a_database(async |database| {
        let all = migrations().len();
        as_prisma(&database, all - 5).await;
        // One of them was tried, and rolled back.
        let tried = format!(
            "INSERT INTO _prisma_migrations (id, checksum, migration_name, rolled_back_at)
             VALUES ('given-up', 'x', '{}', now())",
            migrations()[all - 1].0
        );
        database.run(&tried).await;
        let said = apply(&database).await.expect("a release");
        assert_eq!((ran(&said), adopted(&said)), (5, all - 5), "{said:?}");
        // Node comes back and has nothing left to run.
        for (name, text) in migrations() {
            let hash = sha256(&text);
            let known = format!(
                "SELECT count(*) FROM _prisma_migrations WHERE finished_at IS NOT NULL
                 AND migration_name = '{name}' AND checksum = '{hash}'"
            );
            assert_eq!(database.count(&known).await, 1, "{name}");
        }
    })
    .await;
}

/// Rust took over, the group moved back to Node, and Node deployed a migration of its own.
#[tokio::test]
async fn what_prisma_ran_after_us_is_not_run_again() {
    on_a_database(async |database| {
        let all = migrations().len();
        as_prisma(&database, all).await;
        apply(&database).await.expect("a release");
        let last = "DELETE FROM _sqlx_migrations WHERE version = (SELECT max(version) FROM _sqlx_migrations)";
        database.run(last).await;
        let said = apply(&database).await.expect("a release");
        assert_eq!((ran(&said), adopted(&said)), (0, 1), "{said:?}");
    })
    .await;
}

#[tokio::test]
async fn tables_without_a_ledger_are_adopted() {
    on_a_database(async |database| {
        let all = migrations();
        for (_, text) in &all {
            database.run(text).await;
        }
        let said = apply(&database).await.expect("a release");
        assert_eq!((ran(&said), adopted(&said)), (0, all.len()), "{said:?}");
        let warned = said.iter().any(|l| l.contains("were not checked"));
        assert!(warned, "{said:?}");
    })
    .await;
}

/// Tables that are there prove nothing once there is a list: this one changes rows only, and nobody would
/// miss it.
#[tokio::test]
async fn a_new_migration_runs_where_prisma_never_was() {
    on_a_database(async |database| {
        apply(&database).await.expect("a release");
        let forget = "DELETE FROM _sqlx_migrations WHERE description = 'grade35 core game catalog'";
        database.run(forget).await;
        let said = apply(&database).await.expect("a release");
        assert_eq!((ran(&said), adopted(&said)), (1, 0), "{said:?}");
    })
    .await;
}

#[tokio::test]
async fn a_migration_prisma_never_finished_stops_the_deploy() {
    on_a_database(async |database| {
        as_prisma(&database, migrations().len()).await;
        let stuck =
            "UPDATE _prisma_migrations SET finished_at = NULL WHERE migration_name = '0_init'";
        database.run(stuck).await;
        let refused = apply(&database).await.expect_err("a refusal");
        assert!(refused.contains("never finished"), "{refused}");
        let undone = "UPDATE _prisma_migrations SET finished_at = now()";
        database.run(undone).await;
        // An attempt that was rolled back keeps its row beside that of the one that worked.
        let first = "INSERT INTO _prisma_migrations (id, checksum, migration_name, rolled_back_at)
                     SELECT 'first', checksum, migration_name, now() FROM _prisma_migrations
                     WHERE migration_name = '0_init'";
        database.run(first).await;
        apply(&database).await.expect("a release");
    })
    .await;
}

/// Every kind of drift is refused by name, changes nothing, and is gone after its own fix.
#[tokio::test]
async fn a_drifted_database_is_refused_and_told_how_to_recover() {
    const DRIFTS: [(&str, &str); 20] = [
        (r#"ALTER TABLE "User" DROP COLUMN "avatarUrl""#, "column User.avatarUrl is missing"),
        (r#"ALTER TABLE "User" ALTER COLUMN "xp" TYPE bigint"#, "column User.xp is `bigint"),
        (r#"ALTER TABLE "User" ALTER COLUMN "xp" DROP NOT NULL"#, "column User.xp is"),
        (r#"ALTER TABLE "User" ALTER COLUMN "xp" DROP DEFAULT"#, "column User.xp is"),
        (r#"ALTER TABLE "User" ALTER COLUMN "xp" SET DEFAULT 5"#, "column User.xp is"),
        (r#"ALTER TABLE "User" ALTER COLUMN "avatarUrl" SET NOT NULL"#, "column User.avatarUrl is"),
        (r#"ALTER TABLE "User" ADD COLUMN "nickname" TEXT NOT NULL"#, "column User.nickname is unknown"),
        (r#"DROP INDEX "User_email_key""#, "index User.User_email_key is missing"),
        (
            r#"DROP INDEX "User_email_key"; CREATE INDEX "User_email_key" ON "User"(email)"#,
            "index User.User_email_key is `CREATE INDEX",
        ),
        (r#"CREATE UNIQUE INDEX "one_name" ON "User"(name)"#, "index User.one_name is unknown"),
        (
            r#"ALTER TABLE "DonationReceipt" DROP CONSTRAINT "DonationReceipt_paidCents_check""#,
            "constraint DonationReceipt.DonationReceipt_paidCents_check is missing",
        ),
        (
            r#"ALTER TABLE "Creation" DROP CONSTRAINT "Creation_courseId_fkey",
               ADD CONSTRAINT "Creation_courseId_fkey" FOREIGN KEY ("courseId") REFERENCES "Course"(id) ON DELETE CASCADE"#,
            "constraint Creation.Creation_courseId_fkey is `FOREIGN KEY",
        ),
        (
            r#"DROP TRIGGER user_session_version_before_update ON "User""#,
            "trigger User.user_session_version_before_update is missing",
        ),
        (
            r#"ALTER TABLE "User" DISABLE TRIGGER user_session_version_before_update"#,
            "trigger User.user_session_version_before_update is `CREATE TRIGGER",
        ),
        (
            "CREATE OR REPLACE FUNCTION bump_user_session_version() RETURNS trigger LANGUAGE plpgsql
             AS $$ BEGIN RETURN NEW; END $$",
            "function bump_user_session_version() is another",
        ),
        (
            r#"ALTER TABLE "User" ADD CONSTRAINT "adults" CHECK ("xp" >= 0)"#,
            "constraint User.adults is unknown",
        ),
        (
            r#"CREATE TRIGGER stray BEFORE INSERT ON "User" FOR EACH ROW EXECUTE FUNCTION bump_user_session_version()"#,
            "trigger User.stray is unknown",
        ),
        // What a build that failed leaves. No query reads by it.
        (
            r#"UPDATE pg_index SET indisvalid = false WHERE indexrelid = '"User_email_key"'::regclass"#,
            "index User.User_email_key is `CREATE UNIQUE INDEX",
        ),
        (
            r#"ALTER TABLE "DonationReceipt" DROP CONSTRAINT "DonationReceipt_paidCents_check",
               ADD CONSTRAINT "DonationReceipt_paidCents_check" CHECK ("paidCents" > 0) NOT VALID"#,
            "constraint DonationReceipt.DonationReceipt_paidCents_check is `CHECK",
        ),
        (
            r#"ALTER TABLE "User" ADD CONSTRAINT "one_name" EXCLUDE (name WITH =)"#,
            "constraint User.one_name is unknown",
        ),
    ];
    on_a_database(async |database| {
        for (_, text) in migrations() {
            database.run(&text).await;
        }
        for (drift, says) in DRIFTS {
            let drifted = database.copy().await;
            drifted.run(drift).await;
            let refused = apply(&drifted).await.expect_err(drift);
            assert!(refused.contains(says), "{drift}:\n{refused}");
            assert_eq!(refused.matches("Fix").count(), 1, "one problem:\n{refused}");
            assert!(!has_ledger(&drifted).await, "{drift} left a ledger");
            // A definition can span lines, which `Fix: ` starts and the error's end closes.
            let (_, fix) = refused.split_once("Fix").expect("a fix");
            let (_, fix) = fix.split_once(": ").expect("a statement");
            drifted.run(fix).await;
            let said = apply(&drifted).await.expect(fix);
            assert_eq!(said.last().map(String::as_str), Some(PROVED));
            drifted.drop().await;
        }
    })
    .await;
}

#[tokio::test]
async fn a_lost_table_and_a_lost_enum_value_are_named() {
    on_a_database(async |database| {
        for (_, text) in migrations() {
            database.run(&text).await;
        }
        database
            .run(r#"DROP TABLE "ReedlightFinding"; ALTER TYPE "Archetype" RENAME VALUE 'AI' TO 'ROBOTS'"#)
            .await;
        let refused = apply(&database).await.expect_err("a refusal");
        assert!(refused.contains("table ReedlightFinding is missing"), "{refused}");
        assert!(refused.contains("ADD VALUE 'AI'"), "{refused}");
    })
    .await;
}

/// A host adds its own. They cannot refuse what we write.
#[tokio::test]
async fn somebody_elses_tables_and_functions_are_only_mentioned() {
    on_a_database(async |database| {
        database
            .run(
                r#"CREATE TABLE "Theirs" (id TEXT PRIMARY KEY, name TEXT NOT NULL);
                   CREATE FUNCTION theirs() RETURNS int LANGUAGE sql AS 'SELECT 1';
                   CREATE FUNCTION extended() RETURNS int LANGUAGE sql AS 'SELECT 1';
                   ALTER EXTENSION plpgsql ADD FUNCTION extended()"#,
            )
            .await;
        apply(&database).await.expect("a release");
        let said = apply(&database).await.expect("a second release");
        let theirs = [
            "table Theirs is not this release's",
            "function theirs() is not this release's",
            PROVED,
        ];
        assert_eq!(said, theirs);
    })
    .await;
}

/// Undoing a deploy puts an older release on a newer database.
#[tokio::test]
async fn an_older_release_accepts_what_a_newer_one_added() {
    on_a_database(async |database| {
        apply(&database).await.expect("a release");
        database
            .run(
                r#"ALTER TABLE "User" ADD COLUMN "nickname" TEXT;
                   CREATE TABLE "Later" (id TEXT PRIMARY KEY);
                   INSERT INTO _sqlx_migrations VALUES (99990101000000, 'later', now(), true, '\x00', 1)"#,
            )
            .await;
        let said = apply(&database).await.expect("a release");
        assert!(said.iter().any(|l| l.contains("of a newer release")), "{said:?}");
        database.run(r#"ALTER TABLE "User" DROP COLUMN "avatarUrl""#).await;
        let refused = apply(&database).await.expect_err("what is lost is still missed");
        assert!(refused.contains("User.avatarUrl is missing"), "{refused}");
    })
    .await;
}

#[tokio::test]
async fn a_released_migration_that_was_edited_stops_the_deploy() {
    on_a_database(async |database| {
        apply(&database).await.expect("a release");
        database
            .run(r"UPDATE _sqlx_migrations SET checksum = '\x00' WHERE version = 0")
            .await;
        let refused = apply(&database).await.expect_err("a refusal");
        assert!(refused.contains("migration 0"), "{refused}");
    })
    .await;
}

#[tokio::test]
async fn a_check_changes_nothing() {
    on_a_database(async |database| {
        let said = release(&database.url(), Mode::Check)
            .await
            .expect("a check");
        assert_eq!(ran(&said), migrations().len());
        let tables = "SELECT count(*) FROM pg_tables WHERE schemaname = 'public'";
        assert_eq!(database.count(tables).await, 0);
    })
    .await;
}

#[tokio::test]
async fn two_releases_at_once_take_turns() {
    on_a_database(async |database| {
        let (one, other) = tokio::join!(apply(&database), apply(&database));
        let (one, other) = (one.expect("a release"), other.expect("another"));
        assert_eq!(ran(&one) + ran(&other), migrations().len());
    })
    .await;
}

/// Each file that differs from its line in `list`, has none, or is gone.
fn changed(list: &str, files: &[(String, String)]) -> Vec<String> {
    let line = |(name, text): &(String, String)| format!("{}  {name}.sql", sha256(text));
    let found: Vec<String> = files.iter().map(line).collect();
    let released: Vec<&str> = list.lines().collect();
    let unlike = |all: &[&str], one: &str| !all.contains(&one);
    let ours: Vec<&str> = found.iter().map(String::as_str).collect();
    let missing = released.iter().filter(|line| unlike(&ours, line));
    let extra = ours.iter().filter(|line| unlike(&released, line));
    missing
        .map(|line| format!("released as {line}"))
        .chain(extra.map(|line| format!("found as {line}")))
        .collect()
}

/// A database that ran a migration keeps what it did, so its file never changes. A new one adds its
/// line: `cd migrations && sha256sum NAME.sql >> released.txt`.
#[test]
fn a_released_migration_never_changes() {
    let files = migrations();
    let list = std::fs::read_to_string(root().join("migrations/released.txt")).expect("the list");
    assert_eq!(changed(&list, &files), Vec::<String>::new());

    let mut edited = files.clone();
    edited[1].1.push(' ');
    let report = changed(&list, &edited);
    assert_eq!(report.len(), 2, "{report:?}");
    assert!(report.iter().all(|line| line.contains(&files[1].0)));
    assert_eq!(changed(&list, &files[1..]).len(), 1, "a file that is gone");
    let mut added = files;
    added.push(("99990101000000_new".to_owned(), String::new()));
    assert_eq!(changed(&list, &added).len(), 1, "a file without a line");
}

/// The one before it has run by then, and is taken back.
#[tokio::test]
async fn a_migration_that_fails_changes_nothing_and_says_why() {
    on_a_database(async |database| {
        let all = migrations();
        let names = |(name, _): &(String, String)| name.ends_with("_add_reedlight_expedition");
        let place = all.iter().position(names).expect("the migration");
        as_prisma(&database, place - 1).await;
        database
            .run(r#"CREATE TABLE "ReedlightFinding" (id TEXT)"#)
            .await;
        let refused = apply(&database).await.expect_err("a refusal");
        for part in [
            &all[place].0[..14],
            "nothing was changed",
            r#""ReedlightFinding" already exists"#,
        ] {
            assert_eq!(refused.matches(part).count(), 1, "{part}: {refused}");
        }
        assert!(!has_ledger(&database).await);
        let kept = "SELECT count(*) FROM _prisma_migrations";
        assert_eq!(database.count(kept).await, place as i64 - 1);
        database.run(r#"DROP TABLE "ReedlightFinding""#).await;
        let said = apply(&database).await.expect("a release");
        assert_eq!(ran(&said), all.len() - place + 1, "{said:?}");
    })
    .await;
}

/// Some hosts give a role a search path of its own.
#[tokio::test]
async fn the_tables_go_to_public_whatever_the_search_path_is() {
    on_a_database(async |database| {
        let path = format!(
            "CREATE SCHEMA elsewhere; ALTER DATABASE {} SET search_path TO elsewhere, public",
            database.name
        );
        database.run(&path).await;
        apply(&database).await.expect("a release");
        let tables = "SELECT count(*) FROM pg_tables WHERE schemaname = 'elsewhere'";
        assert_eq!(database.count(tables).await, 0);
    })
    .await;
}

#[tokio::test]
async fn what_differs_from_prisma_is_told() {
    on_a_database(async |database| {
        as_prisma(&database, migrations().len()).await;
        database
            .run(
                "UPDATE _prisma_migrations SET checksum = 'other' WHERE migration_name = '0_init';
                 INSERT INTO _prisma_migrations (id, checksum, finished_at, migration_name)
                 VALUES ('later', 'x', now(), '99990101000000_later')",
            )
            .await;
        let said = apply(&database).await.expect("a release");
        for line in [
            "Prisma ran another version of 0_init",
            "1 migrations are of a newer release",
        ] {
            assert!(said.iter().any(|l| l == line), "{line}: {said:?}");
        }
    })
    .await;
}
