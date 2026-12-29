//! Against our own server on a seeded database, first as it is, then with a fault for each step.

use std::path::Path;

use brightboost_parity::scratch::{Database, on_a_database};
use brightboost_server::{
    app::App,
    config::Config,
    db::Db,
    jobs::{seed::seed, target::Settings},
    release::{Mode, release},
    serve,
    services::passwords,
};

use super::*;

const ADMIN: &str = "admin@verify.invalid";
const ADMIN_PASSWORD: &str = "only-for-this-test";

/// The demo accounts with the passwords of `seed/demo.json`, and an admin, whom the seed does not make.
async fn accounts(database: &Database) -> Accounts {
    let url = database.url();
    let done = release(&url, Mode::Apply).await;
    done.expect("an up-to-date database");
    let settings = Settings {
        database_url: Some(url),
        ..Settings::default()
    };
    seed(&settings, |_| ()).await.expect("seeded");
    let Ok(hash) = passwords::hash(ADMIN_PASSWORD).await else {
        panic!("no hash");
    };
    let admin = format!(
        r#"INSERT INTO "User" (id, name, email, role, password, "updatedAt")
           VALUES ('admin', 'Admin', '{ADMIN}', 'admin', '{hash}', now())"#
    );
    database.run(&admin).await;

    let demo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../seed/demo.json");
    let demo: Value = serde_json::from_slice(&std::fs::read(demo).unwrap()).unwrap();
    let of = |email: &str| {
        let user = inside(&demo, "users").find(|user| user["email"] == email);
        let password = user.and_then(|user| user["password"].as_str()).unwrap();
        format!("{email}:{password}")
    };
    let given = [
        ("admin", format!("{ADMIN}:{ADMIN_PASSWORD}")),
        ("teacher", of("teacher@school.com")),
        ("student", of("student@test.com")),
        ("learner", of("marcus@test.com")),
    ];
    let given = given.map(|(role, account)| format!("--{role}={account}"));
    Accounts::new(&Args::parse(given, OPTIONS).unwrap()).unwrap()
}

/// What it said about a new server on the database, and whether all was well.
async fn verified(database: &Database, accounts: &Accounts) -> (bool, Vec<String>) {
    let config = Config {
        database_url: database.url(),
        session_secret: "a-key-for-this-test-and-no-other-server".to_owned(),
        ..Config::default()
    };
    let db = Db::new(&config.database_url, PATIENCE).expect("a database");
    let app = App::new(config, db).expect("an app");
    let listener = serve::bind(0).await.expect("a port");
    let url = format!(
        "http://127.0.0.1:{}/",
        listener.local_addr().unwrap().port()
    );
    let server = tokio::spawn(serve::run(app, listener));
    let mut said = Vec::new();
    let is_good = verify(&url, accounts, |line| said.push(line.to_owned())).await;
    server.abort();
    (is_good.expect("it ran"), said)
}

#[tokio::test]
async fn a_good_server_passes_and_each_fault_fails_its_own_step() {
    on_a_database(async |database| {
        let accounts = accounts(&database).await;
        let (is_good, said) = verified(&database, &accounts).await;
        assert!(is_good, "{said:#?}");
        // The next activity, with a level this time.
        let (is_good, said) = verified(&database, &accounts).await;
        assert!(is_good, "{said:#?}");

        for (fault, repair, step, why) in [
            (
                r#"CREATE FUNCTION twice() RETURNS trigger LANGUAGE plpgsql AS $$
                     BEGIN UPDATE "Avatar" SET xp = xp + 50 WHERE "studentId" = NEW."studentId";
                     RETURN NEW; END $$;
                   CREATE TRIGGER twice AFTER INSERT ON "Progress"
                     FOR EACH ROW EXECUTE FUNCTION twice();"#
                    .to_owned(),
                r#"DROP TRIGGER twice ON "Progress""#,
                "student: finishes an activity",
                "is no reward for one activity",
            ),
            (
                r#"CREATE FUNCTION later() RETURNS trigger LANGUAGE plpgsql AS $$
                     BEGIN IF pg_trigger_depth() = 1 THEN
                       UPDATE "Avatar" SET xp = xp + 50 WHERE id = NEW.id;
                     END IF; RETURN NEW; END $$;
                   CREATE TRIGGER later AFTER UPDATE ON "Avatar"
                     FOR EACH ROW EXECUTE FUNCTION later();"#
                    .to_owned(),
                r#"DROP TRIGGER later ON "Avatar""#,
                "student: finishes an activity",
                "stored",
            ),
            (
                r#"CREATE FUNCTION again() RETURNS trigger LANGUAGE plpgsql AS $$
                     BEGIN IF EXISTS (SELECT FROM "ActivityFinishReceipt" r
                                      WHERE r."attemptId" = NEW."attemptId") THEN
                       UPDATE "Avatar" a SET xp = xp + 50 FROM "Progress" p
                       WHERE p.id = NEW."progressId" AND a."studentId" = p."studentId";
                     END IF; RETURN NEW; END $$;
                   CREATE TRIGGER again BEFORE INSERT ON "ActivityFinishReceipt"
                     FOR EACH ROW EXECUTE FUNCTION again();"#
                    .to_owned(),
                r#"DROP TRIGGER again ON "ActivityFinishReceipt""#,
                "student: finishes an activity",
                "paid twice",
            ),
            (
                r#"ALTER TABLE "User" DISABLE TRIGGER USER"#.to_owned(),
                r#"ALTER TABLE "User" ENABLE TRIGGER USER"#,
                "student: a new PIN",
                "the old token: status 200",
            ),
            (
                r#"ALTER TABLE "PDSession" RENAME TO "Away""#.to_owned(),
                r#"ALTER TABLE "Away" RENAME TO "PDSession""#,
                "teacher: reads",
                "status 500",
            ),
            (
                format!(r#"UPDATE "User" SET role = 'teacher' WHERE email = '{ADMIN}'"#),
                "SELECT 1",
                "admin: signs in",
                "must have \"admin\"",
            ),
        ] {
            database.run(&fault).await;
            let (is_good, said) = verified(&database, &accounts).await;
            database.run(repair).await;
            let failed: Vec<&String> = said.iter().filter(|l| l.starts_with("FAILED")).collect();
            assert!(!is_good && failed.len() == 1, "{fault}: {said:#?}");
            assert!(
                failed[0].contains(step) && failed[0].contains(why),
                "{failed:?}"
            );
        }
    })
    .await;
}

#[tokio::test]
async fn what_nobody_answers_is_a_failure_and_a_secret_is_never_told() {
    let parse = |given: &[&str]| {
        let given = given.iter().map(|text| (*text).to_owned());
        Args::parse(given, OPTIONS).unwrap()
    };
    let hidden = "someone@verify.invalid";
    let run = async |given: &[&str]| {
        let mut said = Vec::new();
        let refusal = run(&parse(given), |line| said.push(line.to_owned())).await;
        let refusal = refusal.expect_err("refused");
        let all = format!("{said:?} {refusal:?}");
        assert!(!all.contains(hidden), "{all}");
        (refusal.code, all)
    };
    let account = format!("{hidden}:x");
    let of = ["admin", "teacher", "student", "learner"].map(|role| format!("--{role}={account}"));
    let [admin, teacher, student, learner] = &of;
    // Nothing listens on port 1.
    let nobody = "http://127.0.0.1:1";
    let (code, said) = run(&[nobody, admin, teacher, student, learner]).await;
    assert_eq!(code, REFUSED, "{said}");
    assert!(said.contains("FAILED  the server is up"), "{said}");
    assert_eq!(
        run(&[admin, teacher, student, learner]).await.0,
        COULD_NOT_RUN
    );
    let no_password = format!("--learner={hidden}");
    let (code, said) = run(&[nobody, admin, teacher, student, &no_password]).await;
    assert_eq!(code, COULD_NOT_RUN);
    assert!(said.contains("BB_VERIFY_LEARNER"), "{said}");
}
