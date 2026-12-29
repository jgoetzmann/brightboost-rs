//! What `Db` does with a connection after a piece of work. `BB_PG_URL` names a Postgres to use;
//! without it the test starts its own.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use brightboost_parity::pooler::Pooler;
use brightboost_parity::postgres::ensure;
use brightboost_server::db::{Db, WAIT, transaction};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;

const STATEMENTS: usize = 20;
/// What a statement takes behind a pooler: a transaction of its own.
const TRIPS_BY_POOLER: usize = 4;
/// Less than the statement it interrupts takes.
const SOON: Duration = Duration::from_millis(50);
/// More than anything here takes that does not hang.
const LATE: Duration = Duration::from_secs(3);

/// Passes connections on, and counts how often the client sends something.
async fn counted(listener: TcpListener, upstream: String, sent: Arc<AtomicUsize>) {
    while let Ok((client, _)) = listener.accept().await {
        let server = TcpStream::connect(&upstream).await.expect("a Postgres");
        client.set_nodelay(true).expect("set");
        server.set_nodelay(true).expect("set");
        let (mut from_client, mut to_client) = client.into_split();
        let (mut from_server, mut to_server) = server.into_split();
        tokio::spawn(async move { tokio::io::copy(&mut from_server, &mut to_client).await });
        let sent = sent.clone();
        tokio::spawn(async move {
            let mut bytes = vec![0; 1 << 16];
            while let Ok(n @ 1..) = from_client.read(&mut bytes).await {
                sent.fetch_add(1, Ordering::SeqCst);
                if to_server.write_all(&bytes[..n]).await.is_err() {
                    return;
                }
            }
        });
    }
}

/// All of it on one connection, so that whatever one piece of work leaves behind meets the next.
async fn one_connection(url: &str, others: &Db, sent: &AtomicUsize, trips: usize) {
    let db = Db::new(url, WAIT).expect("an address");
    let count = || sqlx::query_scalar::<_, i64>("SELECT count(*) FROM kept").fetch_one(&db);
    assert_eq!(count().await.ok(), Some(0));
    let before = sent.load(Ordering::SeqCst);
    for _ in 0..STATEMENTS {
        assert_eq!(count().await.ok(), Some(0));
    }
    let taken = sent.load(Ordering::SeqCst) - before;
    assert_eq!(taken, STATEMENTS * trips, "trips to the database");

    // Each row is larger than what Postgres holds back, so some have come and some have not.
    let slow = "SELECT 7::int8, repeat('x', 9000), pg_sleep(0.02) FROM generate_series(1, 10)";
    let slow = sqlx::query(slow).fetch_all(&db);
    assert!(timeout(SOON, slow).await.is_err(), "interrupted");
    assert_eq!(
        count().await.ok(),
        Some(0),
        "the answer to another question"
    );

    let unfinished = transaction(&db, async |tx| {
        let add = sqlx::query("INSERT INTO kept VALUES (1)");
        add.execute(&mut *tx).await?;
        std::future::pending::<Result<(), sqlx::Error>>().await
    });
    assert!(timeout(SOON, unfinished).await.is_err(), "interrupted");
    // Before this connection has anything else to do.
    let lock = transaction(others, async |tx| {
        sqlx::query("LOCK TABLE kept").execute(&mut *tx).await
    });
    let locked = timeout(LATE, lock).await;
    assert!(matches!(locked, Ok(Ok(_))), "its locks outlived it");
    assert_eq!(count().await.ok(), Some(0), "stored by halves");
    let within = transaction(&db, async |tx| {
        let slow = sqlx::query("INSERT INTO kept SELECT 1 FROM pg_sleep(0.2)");
        slow.execute(&mut *tx).await
    });
    assert!(timeout(SOON, within).await.is_err(), "interrupted");
    assert_eq!(count().await.ok(), Some(0), "stored by halves");

    assert!(sqlx::query("SELECT 1/0").execute(&db).await.is_err());
    assert_eq!(count().await.ok(), Some(0), "after an error");

    let closed = timeout(LATE, db.close()).await;
    assert!(closed.is_ok(), "a kept connection held up the end");
    assert!(count().await.is_err(), "closed");
}

#[tokio::test]
async fn a_connection_is_kept_only_after_work_that_came_to_its_end() {
    let given = std::env::var("BB_PG_URL").unwrap_or_default();
    let (postgres, _cluster) = ensure(&given).expect("a Postgres");
    let name = format!("connections_{}_test", std::process::id());
    let create = format!("CREATE DATABASE {name}");
    postgres.admin(&create).await.expect("a database");
    let direct = Db::new(&postgres.url(&name), WAIT).expect("an address");
    let table = sqlx::raw_sql("CREATE TABLE kept (n int)");
    table.execute(&direct).await.expect("a table");

    let listen = async || TcpListener::bind("127.0.0.1:0").await.expect("a port");
    let pooler = Pooler::start(listen().await, postgres.address().to_owned()).expect("a pooler");
    for (upstream, flag, trips) in [
        (postgres.address().to_owned(), "", 1),
        (
            format!("127.0.0.1:{}", pooler.port),
            "&pgbouncer=true",
            TRIPS_BY_POOLER,
        ),
    ] {
        let listener = listen().await;
        let port = listener.local_addr().expect("an address").port();
        let sent = Arc::new(AtomicUsize::new(0));
        tokio::spawn(counted(listener, upstream, sent.clone()));
        let url = postgres.url_through(port, &name);
        let url = url.split('?').next().expect("an address");
        let url = format!("{url}?sslmode=disable&connection_limit=1{flag}");
        one_connection(&url, &direct, &sent, trips).await;
    }

    direct.close().await;
    let drop = format!("DROP DATABASE {name} WITH (FORCE)");
    postgres.admin(&drop).await.expect("dropped");
}
