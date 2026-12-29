//! The program as a host runs it: how it stops while a child's work is being saved, and what it does
//! for a client that has said all it will say.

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

struct Running {
    child: Child,
    port: u16,
}

async fn start(database: &Database, grace_ms: &str) -> Running {
    let free = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .expect("a port");
    let port = free.local_addr().expect("an address").port();
    drop(free);
    let child = Command::new(env!("CARGO_BIN_EXE_brightboost-server"))
        .env_clear()
        .env("DATABASE_URL", database.url())
        .env("SESSION_SECRET", SECRET)
        .env("PORT", port.to_string())
        .env("SHUTDOWN_GRACE_MS", grace_ms)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .expect("the server");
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

    fn terminate(&self) {
        let pid = self.child.id().expect("it runs").to_string();
        let sent = std::process::Command::new("kill")
            .args(["-TERM", &pid])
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
    let waits = "SELECT count(*) FROM pg_stat_activity WHERE datname = current_database() AND wait_event_type = 'Lock'";
    let waiting = async {
        while database.count(waits).await == 0 {
            sleep(POLL).await;
        }
    };
    timeout(LATE, waiting).await.expect("the finish waits");

    server.terminate();
    let closed = async {
        while server.connect().await.is_ok() {
            sleep(POLL).await;
        }
    };
    timeout(LATE, closed).await.expect("nobody new is let in");
    if let_go {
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

        server.terminate();
        assert_eq!(server.code().await, Some(0));
    })
    .await;
}
