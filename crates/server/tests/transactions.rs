//! `db::transaction` on a real database. `BB_PG_URL` names a Postgres to use; without it the test
//! starts its own.

use brightboost_parity::postgres::ensure;
use brightboost_server::db::{WAIT, pool, transaction};
use brightboost_server::http::reply::{Stop, refuse};
use sqlx::{Connection as _, PgConnection, PgPool};

/// A transaction that is undone after the answer loses this race now and then only.
const REFUSALS: usize = 200;

async fn add_one<T>(db: &PgPool, answer: Result<T, Stop>) -> Result<T, Stop> {
    transaction(db, async |tx| {
        let add = sqlx::query("UPDATE counter SET n = n + 1");
        add.execute(&mut *tx).await?;
        answer
    })
    .await
}

#[tokio::test]
async fn a_refusal_is_answered_after_its_locks_are_gone() {
    let given = std::env::var("BB_PG_URL").unwrap_or_default();
    let (postgres, _cluster) = ensure(&given).expect("a Postgres");
    let name = format!("transactions_{}_test", std::process::id());
    let create = format!("CREATE DATABASE {name}");
    postgres.admin(&create).await.expect("a database");
    let url = postgres.url(&name);
    let db = pool(&url, WAIT).expect("a pool");
    sqlx::raw_sql("CREATE TABLE counter (n int); INSERT INTO counter VALUES (0)")
        .execute(&db)
        .await
        .expect("a table");
    let mut next = PgConnection::connect(&url).await.expect("a connection");

    let mut held = 0;
    for _ in 0..REFUSALS {
        let refused = add_one::<()>(&db, refuse(409, "not now")).await;
        assert!(refused.is_err());
        let look = sqlx::query_scalar::<_, i32>("SELECT n FROM counter FOR UPDATE NOWAIT");
        match look.fetch_one(&mut next).await {
            Ok(n) => assert_eq!(n, 0, "a refusal was stored"),
            Err(_) => held += 1,
        }
    }
    assert!(add_one(&db, Ok(())).await.is_ok());
    let stored = sqlx::query_scalar::<_, i32>("SELECT n FROM counter");
    let stored = stored.fetch_one(&mut next).await;

    next.close().await.expect("closed");
    db.close().await;
    let drop = format!("DROP DATABASE {name}");
    postgres.admin(&drop).await.expect("dropped");
    assert_eq!(held, 0, "the next request met the locks of a refusal");
    assert_eq!(stored.ok(), Some(1), "a success is stored");
}
