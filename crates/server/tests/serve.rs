//! The program as a host runs it: how it stops while a child's work is being saved, what it does for a
//! client that has said all it will say, and how a class shares very few connections.

use std::net::Ipv4Addr;
use std::process::Stdio;
use std::time::Duration;

use brightboost_parity::auth::token;
use brightboost_parity::scratch::{Database, on_a_database};
use brightboost_parity::world::now_ms;
use brightboost_server::jobs::{seed::seed, target::Settings};
use brightboost_server::release::{Mode, release};
use sqlx::Connection as _;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::process::{Child, Command};
use tokio::time::{sleep, timeout};

const SECRET: &str = "a secret of these tests alone";
/// More than anything here takes that does not hang. The server's own limit to stop is 8 seconds.
const LATE: Duration = Duration::from_secs(20);
const POLL: Duration = Duration::from_millis(10);
/// Long enough for a save to be refused by it, short enough to wait for.
const SHORT_GRACE_MS: &str = "400";
const LONG_GRACE_MS: &str = "5000";

/// Two learners at the start, so that each test has one whose finish is the first.
const LEARNERS: &str = r#"
INSERT INTO "User" (id, name, email, role, "updatedAt")
SELECT id, 'Somebody', id || '@example.org', 'student', now() FROM unnest(ARRAY['drained', 'stalled']) id;
INSERT INTO "Avatar" (id, "studentId", level, xp, stage) SELECT id, id, 1, 0, 'GENERAL' FROM unnest(ARRAY['drained', 'stalled']) id;
"#;

/// How many statements wait for a lock.
const WAITS: &str = "SELECT count(*) FROM pg_stat_activity WHERE datname = current_database() AND wait_event_type = 'Lock'";

struct Running {
    child: Child,
    port: u16,
}

async fn start(database: &Database, grace_ms: &str) -> Running {
    start_on(&database.url(), grace_ms).await
}

async fn start_on(url: &str, grace_ms: &str) -> Running {
    let mut program = program(url);
    program.env("SHUTDOWN_GRACE_MS", grace_ms);
    up(program).await
}

/// The program with the settings that it cannot do without.
fn program(url: &str) -> Command {
    let mut program = Command::new(env!("CARGO_BIN_EXE_brightboost-server"));
    program
        .env_clear()
        .env("DATABASE_URL", url)
        .env("SESSION_SECRET", SECRET)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    program
}

async fn up(mut program: Command) -> Running {
    let free = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .expect("a port");
    let port = free.local_addr().expect("an address").port();
    drop(free);
    let child = program.env("PORT", port.to_string()).spawn();
    let child = child.expect("the server");
    let up = async {
        while TcpStream::connect((Ipv4Addr::LOCALHOST, port))
            .await
            .is_err()
        {
            sleep(POLL).await;
        }
    };
    timeout(LATE, up).await.expect("it listens");
    Running { child, port }
}

impl Running {
    async fn connect(&self) -> std::io::Result<TcpStream> {
        TcpStream::connect((Ipv4Addr::LOCALHOST, self.port)).await
    }

    fn signal(&self, name: &str) {
        let pid = self.child.id().expect("it runs").to_string();
        let sent = std::process::Command::new("kill")
            .args(["-s", name, &pid])
            .status();
        assert!(sent.expect("kill").success());
    }

    async fn code(mut self) -> Option<i32> {
        let ended = timeout(LATE, self.child.wait()).await.expect("it stops");
        ended.expect("a status").code()
    }
}

/// Everything until the server closes the connection.
async fn rest(mut from: TcpStream) -> String {
    let mut text = Vec::new();
    // A connection that is cut has said what it had to say.
    let _ = timeout(LATE, from.read_to_end(&mut text))
        .await
        .expect("an end");
    String::from_utf8_lossy(&text).into_owned()
}

fn finish(learner: &str) -> String {
    let auth = token(SECRET, now_ms() / 1000, learner, "student", None, Some(0));
    let body = r#"{"moduleSlug":"k2-stem-tank-trek","activityId":"tank-trek"}"#;
    format!(
        "POST /api/progress/complete-activity HTTP/1.1\r\nHost: test\r\nAuthorization: Bearer {auth}\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

async fn ready(database: &Database) {
    release(&database.url(), Mode::Apply)
        .await
        .expect("migrated");
    let settings = Settings {
        database_url: Some(database.url()),
        ..Settings::default()
    };
    seed(&settings, |_| {}).await.expect("seeded");
    database.run(LEARNERS).await;
}

/// The work a learner has been paid for: finished activities and points.
async fn paid(database: &Database, learner: &str) -> (i64, i64) {
    let done = format!(r#"SELECT count(*) FROM "Progress" WHERE "studentId" = '{learner}'"#);
    let xp = format!(r#"SELECT xp::int8 FROM "Avatar" WHERE "studentId" = '{learner}'"#);
    (database.count(&done).await, database.count(&xp).await)
}

/// Stops a server while a finish waits for a row that somebody else holds. Returns what the client got
/// and the server's exit code.
async fn stopped_in_a_save(
    database: &Database,
    learner: &str,
    let_go: bool,
) -> (String, Option<i32>) {
    let server = start(
        database,
        if let_go {
            LONG_GRACE_MS
        } else {
            SHORT_GRACE_MS
        },
    )
    .await;
    let mut other = database.connect().await;
    let mut held = other.begin().await.expect("begun");
    let hold = r#"SELECT id FROM "Avatar" WHERE "studentId" = $1 FOR UPDATE"#;
    sqlx::query(hold)
        .bind(learner)
        .execute(&mut *held)
        .await
        .expect("held");

    let mut client = server.connect().await.expect("connected");
    client
        .write_all(finish(learner).as_bytes())
        .await
        .expect("sent");
    let waiting = async {
        while database.count(WAITS).await == 0 {
            sleep(POLL).await;
        }
    };
    timeout(LATE, waiting).await.expect("the finish waits");

    server.signal("TERM");
    let closed = async {
        while server.connect().await.is_ok() {
            sleep(POLL).await;
        }
    };
    timeout(LATE, closed).await.expect("nobody new is let in");
    if let_go {
        // Somebody loses patience, and the save must survive that too.
        server.signal("INT");
        held.rollback().await.expect("released");
        (rest(client).await, server.code().await)
    } else {
        let ended = (rest(client).await, server.code().await);
        held.rollback().await.expect("released");
        ended
    }
}

#[tokio::test]
async fn a_stop_waits_for_a_save_or_leaves_none_of_it() {
    on_a_database(async |database| {
        ready(&database).await;
        let (answer, code) = stopped_in_a_save(&database, "drained", true).await;
        assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
        assert_eq!(code, Some(0));
        assert_eq!(paid(&database, "drained").await, (1, 50));

        let (answer, code) = stopped_in_a_save(&database, "stalled", false).await;
        assert_eq!(answer, "", "no answer to what was not saved");
        assert_eq!(code, Some(1));
        assert_eq!(paid(&database, "stalled").await, (0, 0));
    })
    .await;
}

/// `shutdown` says that no more will come. Node answers such a client, and then closes as well.
#[tokio::test]
async fn a_client_that_says_no_more_is_answered_and_let_go() {
    on_a_database(async |database| {
        ready(&database).await;
        let server = start(&database, LONG_GRACE_MS).await;

        let mut half = server.connect().await.expect("connected");
        half.write_all(finish("drained").as_bytes())
            .await
            .expect("sent");
        half.shutdown().await.expect("no more");
        let answer = rest(half).await;
        assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");

        let mut idle = server.connect().await.expect("connected");
        idle.shutdown().await.expect("no more");
        assert_eq!(rest(idle).await, "", "a connection nobody uses is not kept");

        server.signal("TERM");
        assert_eq!(server.code().await, Some(0));
    })
    .await;
}

/// A save whose body is still on its way when the server is told to stop holds no lock and no
/// connection to the database.
#[tokio::test]
async fn a_stop_waits_for_the_rest_of_a_request() {
    on_a_database(async |database| {
        ready(&database).await;
        let server = start(&database, LONG_GRACE_MS).await;
        let request = finish("drained").replace("Host:", "Expect: 100-continue\r\nHost:");
        let (head, body) = request.split_at(request.find('{').expect("a body"));
        let mut client = server.connect().await.expect("connected");
        client.write_all(head.as_bytes()).await.expect("sent");
        let mut go_on = [0; b"HTTP/1.1 100 Continue\r\n\r\n".len()];
        client.read_exact(&mut go_on).await.expect("an answer");
        assert_eq!(&go_on, b"HTTP/1.1 100 Continue\r\n\r\n");

        server.signal("INT");
        let closed = async {
            while server.connect().await.is_ok() {
                sleep(POLL).await;
            }
        };
        timeout(LATE, closed).await.expect("nobody new is let in");
        client.write_all(body.as_bytes()).await.expect("sent");
        let answer = rest(client).await;
        assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
        // So the client asks for the next thing on another connection, which finds the new server.
        assert!(answer.contains("\r\nconnection: close\r\n"), "{answer}");
        assert_eq!(server.code().await, Some(0));
        assert_eq!(paid(&database, "drained").await, (1, 50));
    })
    .await;
}

/// Nobody listens there. A server starts without its database, and says so when it is asked.
const NO_DATABASE: &str = "postgresql://nobody@127.0.0.1:1/nothing";

#[tokio::test]
async fn production_does_not_start_with_the_secret_that_everybody_knows() {
    for secret in ["", "default_dev_secret"] {
        let mut program = program(NO_DATABASE);
        program
            .env("NODE_ENV", "production")
            .env("PORT", "0")
            .env("SESSION_SECRET", secret);
        let ended = timeout(LATE, program.status()).await.expect("it stops");
        assert_eq!(ended.expect("a status").code(), Some(1), "{secret:?}");
    }
}

#[tokio::test]
async fn the_client_is_served_in_production_and_only_if_that_is_asked_for() {
    let folder = std::env::temp_dir().join(format!("serve-{}", std::process::id()));
    std::fs::create_dir_all(folder.join("dist")).expect("a folder");
    for page in ["index.html", "app-shell.html", "404.html"] {
        std::fs::write(folder.join("dist").join(page), "<p>the client</p>").expect("a page");
    }
    for (mode, asked, is_client) in [
        ("production", "true", true),
        ("production", "1", false),
        ("development", "true", false),
    ] {
        let mut program = program(NO_DATABASE);
        program
            .env("NODE_ENV", mode)
            .env("SERVE_FRONTEND", asked)
            .current_dir(&folder);
        let server = up(program).await;
        let mut client = server.connect().await.expect("connected");
        let request = b"GET / HTTP/1.1\r\nHost: test\r\nConnection: close\r\n\r\n";
        client.write_all(request).await.expect("sent");
        let answer = rest(client).await;
        assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
        assert_eq!(answer.contains("the client"), is_client, "{mode} {asked}");
    }
    std::fs::remove_dir_all(folder).expect("removed");
}

/// A pooler cannot take the locks of a release.
#[tokio::test]
async fn a_release_goes_past_the_pooler() {
    on_a_database(async |database| {
        ready(&database).await;
        let mut program = program(NO_DATABASE);
        program
            .args(["release", "--check"])
            .env("DIRECT_URL", database.url());
        let ended = timeout(LATE, program.status()).await.expect("it stops");
        assert_eq!(ended.expect("a status").code(), Some(0));
    })
    .await;
}

/// A class, and two connections for all of it: what a small database plan leaves to one server.
const CLASS: usize = 30;
/// Longer than Prisma waits for a transaction to begin unless it is told otherwise. Node is.
const HELD: Duration = Duration::from_secs(3);

#[tokio::test]
async fn a_class_shares_two_connections_and_everybody_is_paid_once() {
    on_a_database(async |database| {
        ready(&database).await;
        let class = format!(
            r#"INSERT INTO "User" (id, name, email, role, "updatedAt")
               SELECT 'class-' || n, 'Somebody', 'class-' || n || '@example.org', 'student', now() FROM generate_series(1, {CLASS}) n;
               INSERT INTO "Avatar" (id, "studentId", level, xp, stage)
               SELECT 'class-' || n, 'class-' || n, 1, 0, 'GENERAL' FROM generate_series(1, {CLASS}) n;"#
        );
        database.run(&class).await;
        let server = start_on(&format!("{}&connection_limit=2", database.url()), LONG_GRACE_MS).await;

        // Two finishes wait for these rows, on the only two connections. The others wait for those.
        let mut other = database.connect().await;
        let mut held = other.begin().await.expect("begun");
        let hold = r#"SELECT id FROM "Avatar" WHERE id IN ('class-1', 'class-2') FOR UPDATE"#;
        sqlx::query(hold).execute(&mut *held).await.expect("held");
        let mut answers = Vec::new();
        for n in 1..=CLASS {
            let mut client = server.connect().await.expect("connected");
            // Each from its own address, because one address may finish only so many activities.
            let from = format!("Host: test\r\nConnection: close\r\nX-Forwarded-For: 10.0.0.{n}");
            let request = finish(&format!("class-{n}")).replace("Host: test", &from);
            client.write_all(request.as_bytes()).await.expect("sent");
            answers.push(tokio::spawn(rest(client)));
            while n == 2 && database.count(WAITS).await < 2 {
                sleep(POLL).await;
            }
        }
        sleep(HELD).await;
        assert!(answers.iter().all(|answer| !answer.is_finished()), "somebody did not wait");
        held.rollback().await.expect("released");

        for answer in answers {
            let answer = answer.await.expect("no panic");
            assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
        }
        let paid = r#"SELECT count(*) FROM "Avatar" a JOIN "Progress" p ON p."studentId" = a."studentId"
                      WHERE a.id LIKE 'class-%' AND a.xp = 50 AND p.status = 'COMPLETED'"#;
        assert_eq!(database.count(paid).await, CLASS as i64);
        let rows = r#"SELECT count(*) FROM "Progress" WHERE "studentId" LIKE 'class-%'"#;
        assert_eq!(database.count(rows).await, CLASS as i64);
    })
    .await;
}

/// The exit code of a job, which needs no setting but the database.
async fn job(database: &Database, args: &[&str]) -> Option<i32> {
    let mut program = program(&database.url());
    let ended = program.env_remove("SESSION_SECRET").args(args).status();
    let ended = timeout(LATE, ended).await.expect("it ends");
    ended.expect("a status").code()
}

#[tokio::test]
async fn a_ledger_is_only_repaired_when_that_is_asked() {
    on_a_database(async |database| {
        ready(&database).await;
        let short = r#"INSERT INTO "Progress" (id, "studentId", "activityId", "moduleSlug", status, "updatedAt")
                       VALUES ('late', 'drained', 'tank-trek', 'k2-stem-tank-trek', 'COMPLETED', now());
                       UPDATE "Avatar" SET xp = 1 WHERE id = 'drained'"#;
        database.run(short).await;
        assert_eq!(job(&database, &["ledger", "check"]).await, Some(1));
        assert_eq!(paid(&database, "drained").await, (1, 1));
        assert_eq!(job(&database, &["ledger", "check", "--repair"]).await, Some(0));
        assert_eq!(paid(&database, "drained").await, (1, 50));
        assert_eq!(job(&database, &["ledger", "check"]).await, Some(0));
    })
    .await;
}

/// Points that `backfill` paid. The demo learners have work from before there were any.
const BACKFILLED: &str = r#"SELECT count(*) FROM "PathwayXpEvent" WHERE metadata ? 'backfilled'"#;

#[tokio::test]
async fn the_jobs_of_a_deploy_run_by_their_own_settings() {
    on_a_database(async |database| {
        let deploy = async |setting: &str| {
            let mut program = program(&database.url());
            program.arg("release").env(setting, "true");
            let running = up(program).await;
            running.signal("TERM");
            assert_eq!(running.code().await, Some(0));
        };
        let modules = r#"SELECT count(*) FROM "Module""#;
        deploy("RUN_SEED").await;
        assert!(database.count(modules).await > 0);
        assert_eq!(database.count(BACKFILLED).await, 0);
        let titled = r#"SELECT count(*) FROM "Module" WHERE title = 'Ours'"#;
        database.run(r#"UPDATE "Module" SET title = 'Ours'"#).await;
        deploy("RUN_GAMIFICATION_BACKFILL").await;
        assert!(database.count(BACKFILLED).await > 0);
        let kept = database.count(titled).await;
        assert_eq!(kept, database.count(modules).await, "no second seed");
    })
    .await;
}

#[tokio::test]
async fn a_backfill_by_hand_pays_and_serves_nobody() {
    on_a_database(async |database| {
        ready(&database).await;
        assert_eq!(job(&database, &["backfill"]).await, Some(0));
        assert!(database.count(BACKFILLED).await > 0);
    })
    .await;
}

/// The host keeps the server from before when the new one ends.
#[tokio::test]
async fn a_refused_release_serves_nobody() {
    on_a_database(async |database| {
        ready(&database).await;
        let ended = async |args: &[&str]| {
            let mut program = program(&database.url());
            let ended = program.args(args).env("PORT", "0").status();
            let ended = timeout(LATE, ended).await.expect("it ends");
            ended.expect("a status").code()
        };
        assert_eq!(ended(&["release", "--check"]).await, Some(0));
        database
            .run(r#"ALTER TABLE "User" DROP COLUMN "avatarUrl""#)
            .await;
        assert_eq!(ended(&["release", "--check"]).await, Some(1));
        assert_eq!(ended(&["release"]).await, Some(1));
    })
    .await;
}
