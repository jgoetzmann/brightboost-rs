//! `seeded.txt` and `reset.txt` are the rows `scripts/e2e-seed.mjs` left.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use brightboost_parity::{
    scratch::{Database, compared, golden, on_a_database, recorded_from, run_script},
    snapshot::{Order, Run, snapshot},
    world::now_ms,
};
use brightboost_server::release::{Mode, release};

use super::*;

const EMAIL: &str = "teacher@e2e.invalid";
const PASSWORD: &str = "only-for-this-test";
const LOCAL: &str = "postgresql://u:hidden@localhost:5432/brightboost_test";

fn settings(url: &str) -> Settings {
    Settings {
        database_url: Some(url.to_owned()),
        teacher_email: Some(EMAIL.to_owned()),
        teacher_password: Some(PASSWORD.to_owned()),
    }
}

#[test]
fn only_a_local_test_database_is_written_to() {
    let code = |url: &str| settings(url).database().err().map(|refusal| refusal.code);
    for (url, want) in [
        (LOCAL, None),
        ("postgresql://u@127.0.0.1/e2e_db", None),
        ("postgresql://u@localhost/brightboost", Some(REFUSED)),
        ("postgresql://u@localhost/contest", Some(REFUSED)),
        ("postgresql://u@localhost/latest", Some(REFUSED)),
        ("postgresql://u@test.example.com/brightboost", Some(REFUSED)),
        (
            "postgresql://u@db.example.supabase.co/brightboost_test",
            Some(REFUSED),
        ),
        ("postgresql://u@10.0.0.7/e2e", Some(REFUSED)),
        ("not-a-url", Some(COULD_NOT_RUN)),
        ("", Some(COULD_NOT_RUN)),
        ("   ", Some(COULD_NOT_RUN)),
    ] {
        assert_eq!(code(url), want, "{url}");
    }
    assert_eq!(
        Settings::default().database().unwrap_err().code,
        COULD_NOT_RUN
    );
    let remote = settings("postgresql://u:hidden@db.example.com/x_test");
    let reason = remote.database().unwrap_err().reason;
    assert!(reason.contains("No writes performed"), "{reason}");
    assert!(
        reason.contains("host=db.example.com") && !reason.contains("hidden"),
        "{reason}"
    );
}

#[test]
fn only_an_address_no_mail_can_reach_is_a_teacher() {
    let code = |email: Option<&str>, password: Option<&str>| {
        let settings = Settings {
            teacher_email: email.map(str::to_owned),
            teacher_password: password.map(str::to_owned),
            ..settings(LOCAL)
        };
        settings.teacher().err().map(|refusal| refusal.code)
    };
    assert_eq!(code(Some(EMAIL), Some("x")), None);
    assert_eq!(code(None, Some("x")), Some(COULD_NOT_RUN));
    assert_eq!(code(Some(""), Some("x")), Some(COULD_NOT_RUN));
    assert_eq!(code(Some(EMAIL), None), Some(COULD_NOT_RUN));
    assert_eq!(code(Some(EMAIL), Some("")), Some(COULD_NOT_RUN));
    for other in ["teacher@school.edu", "a@e2e.invalid.example.org"] {
        assert_eq!(code(Some(other), Some("x")), Some(REFUSED), "{other}");
    }
}

#[test]
fn the_contract_has_what_the_browser_tests_count_on() {
    let ours = contract(CONTRACT)
        .map_err(|e| e.reason)
        .expect("the contract");
    let of = &ours.pathways.learners;
    for email in [
        &ours.pathways.facilitator_email,
        &of.legacy,
        &of.trusted,
        &of.revoked,
    ] {
        assert!(email.ends_with(DOMAIN), "{email}");
    }
    let mut less: serde_json::Value = serde_json::from_str(CONTRACT).unwrap();
    less["activity"]["questions"].as_array_mut().unwrap().pop();
    let refusal = contract(&less.to_string())
        .err()
        .expect("two questions are refused");
    assert_eq!(refusal.code, COULD_NOT_RUN);
}

async fn migrated(database: &Database) {
    let done = release(&database.url(), Mode::Apply).await;
    done.expect("an up-to-date database");
}

/// What it said, with the refusal at the end.
async fn seeded(database: &Database, reset: bool) -> Result<Vec<String>, Refusal> {
    let mut said = Vec::new();
    let settings = settings(&database.url());
    let done = seed(&settings, reset, |line| said.push(line.to_owned())).await;
    match done {
        Ok(()) => Ok(said),
        Err(refusal) => Err(Refusal {
            reason: format!("{}\n{}", said.join("\n"), refusal.reason),
            ..refusal
        }),
    }
}

/// The same by the script while its rows are recorded.
async fn seeded_for_the_record(database: &Database, reset: bool) -> Vec<String> {
    let Some(root) = recorded_from() else {
        return seeded(database, reset).await.expect("seeded");
    };
    let script = if reset {
        &["scripts/e2e-seed.mjs", "--reset"][..]
    } else {
        &["scripts/e2e-seed.mjs"]
    };
    let account = [
        ("E2E_TEACHER_EMAIL", EMAIL),
        ("E2E_TEACHER_PASSWORD", PASSWORD),
    ];
    let said = run_script(&root, "", script, database, &account).expect("seeded");
    said.lines().map(str::to_owned).collect()
}

async fn rows(database: &Database, from_ms: i64, order: Order) -> Vec<String> {
    let own = ["facilitator", "legacy", "trusted", "revoked"];
    let own = own.map(|who| format!("pathways-{who}{DOMAIN}"));
    let passwords: HashMap<String, String> = own
        .into_iter()
        .chain([EMAIL.to_owned()])
        .map(|email| (email, PASSWORD.to_owned()))
        .collect();
    let run = Run {
        from_ms,
        to_ms: now_ms(),
        passwords: &passwords,
    };
    let rows = snapshot(&database.url(), &run, order).await;
    rows.expect("the rows")
}

fn folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src/e2e")
}

#[tokio::test]
async fn the_rows_and_the_lines_are_the_ones_node_wrote() {
    on_a_database(async |database| {
        migrated(&database).await;
        let from = now_ms();
        let said = seeded_for_the_record(&database, false).await;
        // A class lists its pupils without an `ORDER BY`, so the order they are stored in counts.
        let stored = rows(&database, from, Order::Stored).await;
        assert!(
            golden(&folder().join("seeded.txt"), &stored) == stored,
            "another order"
        );

        // The workflow reads these two out of the output.
        let value = |key: &str| {
            let line = said.iter().find_map(|line| line.trim().strip_prefix(key));
            line.expect(key).to_owned()
        };
        let student = value("CYPRESS_STUDENT_ID=");
        let lesson = value("CYPRESS_LESSON_ID=");
        let found = format!(
            r#"SELECT count(*) FROM "User" u, "Lesson" l
               WHERE u.id = '{student}' AND u.email = 'student1@e2e.invalid'
                 AND l.id = '{lesson}' AND l.title = 'E2E Lesson'"#
        );
        assert_eq!(database.count(&found).await, 1);

        let before = rows(&database, from, Order::Sorted).await;
        seeded(&database, false)
            .await
            .expect_err("they are there already");
        assert_eq!(rows(&database, from, Order::Sorted).await, before);
    })
    .await;
}

#[tokio::test]
async fn a_reset_takes_what_is_ours_and_nothing_else() {
    on_a_database(async |database| {
        migrated(&database).await;
        let from = now_ms();
        // With nothing to take it is the seed alone.
        seeded_for_the_record(&database, true).await;
        compared(
            &folder().join("seeded.txt"),
            &rows(&database, from, Order::Sorted).await,
        );
        database.run(include_str!("used.sql")).await;
        seeded_for_the_record(&database, true).await;
        golden(
            &folder().join("reset.txt"),
            &rows(&database, from, Order::Sorted).await,
        );
    })
    .await;
}

/// The class keeps its code, so the seed cannot have it, and says whose it is not.
#[tokio::test]
async fn somebody_elses_class_with_our_code_survives() {
    on_a_database(async |database| {
        migrated(&database).await;
        let foreign = r#"INSERT INTO "User" (id, name, email, role, "updatedAt")
                           VALUES ('t', 'T', 'real@school.example', 'teacher', now());
                         INSERT INTO "Course" (id, name, "joinCode", "teacherId", "updatedAt")
                           VALUES ('real-class', 'Real', 'E2E001', 't', now());"#;
        database.run(foreign).await;
        let refusal = seeded(&database, true)
            .await
            .expect_err("the code is taken");
        assert_eq!(refusal.code, REFUSED);
        assert!(
            refusal.reason.contains("SKIPPING E2E001 course real-class"),
            "{}",
            refusal.reason
        );
        assert!(
            !refusal.reason.contains("real@school.example"),
            "{}",
            refusal.reason
        );
        assert!(
            !refusal.reason.contains("Seed complete"),
            "{}",
            refusal.reason
        );
        let kept = r#"SELECT count(*) FROM "Course" WHERE id = 'real-class'"#;
        assert_eq!(database.count(kept).await, 1);
    })
    .await;
}

#[tokio::test]
async fn a_reset_that_cannot_seed_again_gives_everything_back() {
    on_a_database(async |database| {
        migrated(&database).await;
        let from = now_ms();
        seeded(&database, false).await.expect("seeded");
        let taken = r#"INSERT INTO "User" (id, name, email, role, "updatedAt")
                         VALUES ('t', 'T', 'real@school.example', 'teacher', now());
                       UPDATE "PathwayCohort" SET "facilitatorId" = 't' WHERE "joinCode" = 'E2EPW1'"#;
        database.run(taken).await;
        let before = rows(&database, from, Order::Sorted).await;
        let refusal = seeded(&database, true).await.expect_err("the code is taken");
        assert_eq!(refusal.code, REFUSED, "{}", refusal.reason);
        assert_eq!(rows(&database, from, Order::Sorted).await, before);
    })
    .await;
}

#[tokio::test]
async fn only_what_our_students_finished_is_forgotten() {
    on_a_database(async |database| {
        migrated(&database).await;
        seeded(&database, false).await.expect("seeded");
        database
            .run(
                r#"INSERT INTO "User" (id, name, role, "updatedAt") VALUES
                     ('other', 'Other', 'student', now()), ('coach', 'Coach', 'teacher', now());
                   INSERT INTO "Course" (id, name, "joinCode", "teacherId", "updatedAt")
                     VALUES ('theirs', 'Theirs', 'THEIRS', 'coach', now());
                   INSERT INTO "Enrollment" (id, "studentId", "courseId") VALUES ('other', 'other', 'theirs');
                   INSERT INTO "Progress" (id, "studentId", "activityId", "moduleSlug", status, "updatedAt")
                   SELECT id, id, 'x', 'x', 'COMPLETED', now() FROM "User"
                   WHERE name = 'E2E Student One' OR id = 'other'"#,
            )
            .await;
        let mut said = Vec::new();
        let done = forget(&settings(&database.url()), |line| said.push(line.to_owned())).await;
        done.expect("forgotten");
        assert_eq!(said, ["progressDeleted=1"]);
        let left = r#"SELECT count(*) FROM "Progress" WHERE "studentId" = 'other'"#;
        assert_eq!(database.count(left).await, 1);
        let kept = r#"SELECT count(*) FROM "Activity""#;
        assert_eq!(database.count(kept).await, 1);
        // The code alone does not make a class ours.
        let taken = r#"UPDATE "Course" SET "teacherId" = 'coach' WHERE "joinCode" = 'E2E001';
                       INSERT INTO "Progress" (id, "studentId", "activityId", "moduleSlug", status, "updatedAt")
                         SELECT id, id, 'x', 'x', 'COMPLETED', now() FROM "User" WHERE name = 'E2E Student One'"#;
        database.run(taken).await;
        let done = forget(&settings(&database.url()), |line| said.push(line.to_owned())).await;
        done.expect("nothing to forget");
        assert_eq!(said.last().map(String::as_str), Some("progressDeleted=0"));
        let refused = forget(&settings("postgresql://u@db.example.com/x_test"), |_| ()).await;
        assert_eq!(refused.expect_err("refused").code, REFUSED);
    })
    .await;
}
