//! The commands on a database as somebody types them: what each word does, and the exit code.

use std::process::Command;

use brightboost_parity::scratch::{Database, on_a_database};
use brightboost_server::release::{Mode, release};

/// The program's exit code. Only `--reset` may empty these databases, though their names allow it.
fn bright(database: &Database, args: &[&str]) -> Option<i32> {
    let mut program = Command::new(env!("CARGO_BIN_EXE_brightboost-tools"));
    program
        .args(args)
        .env("DATABASE_URL", database.url())
        .env("SEED_RESET", "false")
        .env("E2E_TEACHER_EMAIL", "teacher@e2e.invalid")
        .env("E2E_TEACHER_PASSWORD", "only-for-this-test")
        .env_remove("NODE_ENV")
        .env_remove("SEED_ALLOW_PRODUCTION");
    let out = program.output().expect("it runs");
    out.status.code()
}

async fn migrated(database: &Database) {
    let done = release(&database.url(), Mode::Apply).await;
    done.expect("an up-to-date database");
}

const SOMEBODY: &str =
    r#"INSERT INTO "User" (id, name, role, "updatedAt") VALUES ('mine', 'Mine', 'student', now())"#;
const THERE: &str = r#"SELECT count(*) FROM "User" WHERE id = 'mine'"#;

#[tokio::test]
async fn only_a_seed_with_reset_empties_the_tables() {
    on_a_database(async |database| {
        migrated(&database).await;
        database.run(SOMEBODY).await;
        assert_eq!(
            bright(&database, &["seed", "--forget"]),
            Some(1),
            "of --e2e alone"
        );
        let modules = r#"SELECT count(*) FROM "Module""#;
        assert_eq!(database.count(modules).await, 0);
        assert_eq!(bright(&database, &["seed", "--reset"]), Some(0));
        assert_eq!(database.count(THERE).await, 0);
        assert!(database.count(modules).await > 0);

        database.run(SOMEBODY).await;
        assert_eq!(bright(&database, &["seed"]), Some(0));
        assert_eq!(database.count(THERE).await, 1);
        // The seed made a class, and a class stops a wipe.
        assert_eq!(bright(&database, &["seed", "--reset"]), Some(1));
        assert_eq!(database.count(THERE).await, 1);
    })
    .await;
}

#[tokio::test]
async fn the_accounts_of_the_browser_tests_are_made_forgotten_and_made_again() {
    on_a_database(async |database| {
        migrated(&database).await;
        database.run(SOMEBODY).await;
        let teacher = r#"SELECT count(*) FROM "User" WHERE email = 'teacher@e2e.invalid'"#;
        assert_eq!(bright(&database, &["seed", "--e2e"]), Some(0));
        assert_eq!(bright(&database, &["seed", "--e2e"]), Some(1), "they are there");
        database
            .run(
                r#"INSERT INTO "Progress" (id, "studentId", "activityId", "moduleSlug", status, "updatedAt")
                   SELECT id, "studentId", 'x', 'x', 'COMPLETED', now() FROM "Enrollment";
                   CREATE TABLE before AS SELECT id FROM "User" WHERE email = 'teacher@e2e.invalid'"#,
            )
            .await;
        let done = r#"SELECT count(*) FROM "Progress""#;
        assert!(database.count(done).await > 0);
        assert_eq!(bright(&database, &["seed", "--e2e", "--forget"]), Some(0));
        assert_eq!(database.count(done).await, 0);
        let same = r#"SELECT count(*) FROM "User" JOIN before USING (id)"#;
        assert_eq!(database.count(same).await, 1, "the accounts stay");
        assert_eq!(bright(&database, &["seed", "--e2e", "--reset"]), Some(0));
        let (same, teachers) = (database.count(same).await, database.count(teacher).await);
        assert_eq!((same, teachers), (0, 1), "new accounts");
        assert_eq!(database.count(THERE).await, 1);
    })
    .await;
}

#[tokio::test]
async fn a_ledger_is_only_repaired_when_that_is_asked() {
    on_a_database(async |database| {
        migrated(&database).await;
        assert_eq!(bright(&database, &["seed"]), Some(0));
        database.run(SOMEBODY).await;
        database
            .run(
                r#"INSERT INTO "Progress" (id, "studentId", "activityId", "moduleSlug", status, "updatedAt")
                   VALUES ('mine', 'mine', 'tank-trek', 'k2-stem-tank-trek', 'COMPLETED', now())"#,
            )
            .await;
        let avatar = r#"SELECT count(*) FROM "Avatar" WHERE "studentId" = 'mine'"#;
        for (args, code, avatars) in [
            (&["ledger", "check"][..], 1, 0),
            (&["ledger", "check", "--repair"], 0, 1),
            (&["ledger", "check"], 0, 1),
        ] {
            assert_eq!(bright(&database, args), Some(code), "{args:?}");
            assert_eq!(database.count(avatar).await, avatars, "{args:?}");
        }
    })
    .await;
}
