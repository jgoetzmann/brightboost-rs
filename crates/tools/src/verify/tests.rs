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
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::TcpListener;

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
    verified_with(database, accounts, None).await
}

async fn verified_with(
    database: &Database,
    accounts: &Accounts,
    fault: Option<&'static Fault>,
) -> (bool, Vec<String>) {
    let config = Config {
        database_url: database.url(),
        session_secret: "a-key-for-this-test-and-no-other-server".to_owned(),
        ..Config::default()
    };
    let db = Db::new(&config.database_url, PATIENCE).expect("a database");
    let app = App::new(config, db).expect("an app");
    let listener = serve::bind(0).await.expect("a port");
    let of = |listener: &TcpListener| {
        let port = listener.local_addr().unwrap().port();
        format!("http://127.0.0.1:{port}")
    };
    let mut url = of(&listener);
    let server = tokio::spawn(serve::run(app, listener));
    let mut between = None;
    if let Some(fault) = fault {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
        let to = std::mem::replace(&mut url, of(&listener));
        between = Some(tokio::spawn(broken(listener, to, fault)));
    }
    url.push('/');
    let mut said = Vec::new();
    let is_good = verify(&url, accounts, |line| said.push(line.to_owned())).await;
    server.abort();
    if let Some(between) = between {
        between.abort();
    }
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

#[tokio::test(start_paused = true)]
async fn a_server_that_hangs_is_a_failed_step() {
    // It takes the connection and never answers.
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
    let port = listener.local_addr().expect("an address").port();
    let server = Server {
        url: format!("http://127.0.0.1:{port}"),
        http: Outbound::new().expect("a client"),
    };
    let start = tokio::time::Instant::now();
    let why = server.is_up().await.expect_err("no answer");
    assert_eq!(why, "GET /health: no answer in 30 s");
    assert!(start.elapsed() < 2 * PATIENCE);
}

/// One answer of a server that is broken. The others are those of a good one.
struct Fault {
    /// What the request line begins with.
    request: &'static str,
    /// How many of them are answered well before.
    after: usize,
    /// What the answer is instead.
    status: u16,
    body: fn(Value) -> Value,
    /// Where it must show.
    step: &'static str,
    why: &'static str,
}

/// Stands before the server at `to` and plays the fault.
async fn broken(listener: TcpListener, to: String, fault: &'static Fault) {
    let http = Outbound::new().expect("a client");
    let mut seen = 0;
    loop {
        let (client, _) = listener.accept().await.expect("a client");
        let mut client = BufReader::new(client);
        let mut head = String::new();
        while client.read_line(&mut head).await.expect("a line") > 2 {}
        let mut lines = head.lines();
        let line = lines.next().unwrap_or_default().to_owned();
        let headers: Vec<_> = lines.filter_map(|line| line.split_once(": ")).collect();
        let of = |name: &str| headers.iter().find(|(key, _)| *key == name).map(|h| h.1);
        let length = of("content-length").and_then(|n| n.parse().ok());
        let mut body = vec![0; length.unwrap_or(0)];
        client.read_exact(&mut body).await.expect("a body");

        let mut words = line.split(' ');
        let (method, path) = (
            words.next().expect("a method"),
            words.next().expect("a path"),
        );
        let mut request = Request::builder().method(method).uri(format!("{to}{path}"));
        for name in ["authorization", "content-type"] {
            if let Some(value) = of(name) {
                request = request.header(name, value);
            }
        }
        let request = request.body(Full::from(body)).expect("a request");
        let (status, answer) = http.send(request).await.expect("an answer");
        let (mut status, mut answer) = (status.as_u16(), answer.to_vec());
        if line.starts_with(fault.request) {
            if seen == fault.after {
                let good = serde_json::from_slice(&answer).unwrap_or_default();
                (status, answer) = (fault.status, (fault.body)(good).to_string().into_bytes());
            }
            seen += 1;
        }
        let head = format!(
            "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            answer.len()
        );
        client
            .write_all(&[head.into_bytes(), answer].concat())
            .await
            .expect("sent");
    }
}

/// The good answer with something else at one place.
fn with(mut good: Value, at: &str, is: Value) -> Value {
    *good.pointer_mut(at).expect(at) = is;
    good
}

const FORBIDDEN: fn(Value) -> Value = |_| json!({ "error": "forbidden" });
const SAME: fn(Value) -> Value = |good| good;

/// The requests of a run are always the same ones, so each can be named by its number.
const FAULTS: &[Fault] = &[
    Fault {
        request: "GET /health",
        after: 0,
        status: 503,
        body: SAME,
        step: "the server is up",
        why: "GET /health: status 503",
    },
    Fault {
        request: "GET /api/ready",
        after: 0,
        status: 503,
        body: SAME,
        step: "the server is up",
        why: "GET /api/ready: status 503",
    },
    Fault {
        request: "GET /api/get-progress",
        after: 0,
        status: 200,
        body: SAME,
        step: "a stranger is refused",
        why: "status 200, must be 401",
    },
    Fault {
        request: "POST /api/login",
        after: 0,
        status: 500,
        body: SAME,
        step: "a wrong password is refused",
        why: "status 500, must be 401",
    },
    Fault {
        request: "POST /api/login",
        after: 1,
        status: 200,
        body: |good| with(good, "/token", json!("")),
        step: "admin: signs in",
        why: "no token",
    },
    Fault {
        request: "POST /api/login",
        after: 4,
        status: 200,
        body: |good| with(good, "/user/userType", json!("k8")),
        step: "learner: signs in",
        why: "userType",
    },
    Fault {
        request: "GET /api/experiments",
        after: 0,
        status: 500,
        body: SAME,
        step: "admin: reads",
        why: "status 500",
    },
    Fault {
        request: "GET /api/profile",
        after: 0,
        status: 200,
        body: |_| Value::Null,
        step: "teacher: reads",
        why: "200 without JSON",
    },
    Fault {
        request: "GET /api/game/personal-bests",
        after: 0,
        status: 500,
        body: SAME,
        step: "student: reads",
        why: "status 500",
    },
    Fault {
        request: "GET /api/pathways/glossary/me/stats",
        after: 0,
        status: 500,
        body: SAME,
        step: "learner: reads",
        why: "status 500",
    },
    Fault {
        request: "GET /api/admin/metrics",
        after: 1,
        status: 200,
        body: SAME,
        step: "teacher: reads",
        why: "status 200, must be 403",
    },
    Fault {
        request: "GET /api/admin/metrics",
        after: 2,
        status: 404,
        body: SAME,
        step: "student: reads",
        why: "status 404, must be 403",
    },
    Fault {
        request: "GET /api/teacher/courses ",
        after: 2,
        status: 200,
        body: SAME,
        step: "learner: reads",
        why: "status 200, must be 403",
    },
    Fault {
        request: "POST /api/progress/complete-activity",
        after: 0,
        status: 200,
        body: |good| with(good, "/reward/levelDelta", json!(9)),
        step: "student: finishes",
        why: "and 9 levels, stored",
    },
    Fault {
        request: "POST /api/progress/complete-activity",
        after: 0,
        status: 200,
        body: |good| with(good, "/avatar/xp", json!(1)),
        step: "student: finishes",
        why: ", stored",
    },
    Fault {
        request: "POST /api/progress/complete-activity",
        after: 1,
        status: 200,
        body: |good| with(good, "/reward/xpDelta", json!(50)),
        step: "student: finishes",
        why: "paid twice",
    },
    Fault {
        request: "GET /api/get-progress",
        after: 3,
        status: 200,
        body: |good| with(good, "/progress", json!([])),
        step: "student: finishes",
        why: "not in the learner's progress",
    },
    Fault {
        request: "GET /api/get-progress",
        after: 4,
        status: 403,
        body: FORBIDDEN,
        step: "student: a new PIN",
        why: "the old token: status 403",
    },
    Fault {
        request: "POST /api/login",
        after: 5,
        status: 500,
        body: SAME,
        step: "student: a new PIN",
        why: "POST /api/login: status 500",
    },
];

#[tokio::test]
async fn an_answer_that_is_not_the_right_one_fails_its_own_step() {
    on_a_database(async |database| {
        let accounts = accounts(&database).await;
        let icon = r#"UPDATE "User" SET "loginIcon" = '🦊' WHERE email = 'student@test.com'"#;
        database.run(icon).await;
        for fault in FAULTS {
            let (is_good, said) = verified_with(&database, &accounts, Some(fault)).await;
            let what = format!("{} {}", fault.request, fault.after);
            let failed: Vec<&String> = said.iter().filter(|l| l.starts_with("FAILED")).collect();
            assert!(!is_good && failed.len() == 1, "{what}: {said:#?}");
            let is_named = failed[0].contains(fault.step) && failed[0].contains(fault.why);
            assert!(is_named, "{what}: {failed:?}");
        }
        // The child finds their picture where it was.
        let kept =
            r#"SELECT count(*) FROM "User" WHERE "loginIcon" = '🦊' AND "loginPin" IS NOT NULL"#;
        assert_eq!(database.count(kept).await, 1);
    })
    .await;
}
