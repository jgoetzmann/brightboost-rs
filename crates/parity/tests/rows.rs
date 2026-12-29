//! What the harness does to a scenario's database, on a real one. `BB_PG_URL` names a Postgres to
//! use; without it the test starts its own.
use brightboost_parity::{
    postgres::ensure,
    rows::{Template, Tracker},
};
use sqlx::{Connection as _, PgConnection};

/// Enough versions of one row to fill its page several times.
const CHANGES: usize = 500;

/// Postgres uses the room of old versions again once nobody can see them, and a new row in such a
/// place comes before older ones.
#[tokio::test]
async fn rows_stay_in_the_order_they_were_stored_in() {
    let given = std::env::var("BB_PG_URL").unwrap_or_default();
    let (postgres, _cluster) = ensure(&given).expect("a Postgres");
    let name = format!("rows_{}_test", std::process::id());
    let create = format!("CREATE DATABASE {name}");
    postgres.admin(&create).await.expect("a database");
    let url = postgres.url(&name);
    let mut db = PgConnection::connect(&url).await.expect("a connection");
    sqlx::raw_sql("CREATE TABLE kept (id int PRIMARY KEY, n int); INSERT INTO kept VALUES (0, 0)")
        .execute(&mut db)
        .await
        .expect("a table");

    let template = Template::read(&url).await.expect("the rows");
    let tracker = Tracker::open(&url, &template).await.expect("a tracker");
    for id in 1..=CHANGES {
        sqlx::query("UPDATE kept SET n = n + 1 WHERE id = 0")
            .execute(&mut db)
            .await
            .expect("a change");
        sqlx::query("INSERT INTO kept VALUES ($1, 0)")
            .bind(i32::try_from(id).expect("small"))
            .execute(&mut db)
            .await
            .expect("a row");
    }
    // Without a condition, which an index would answer in its own order.
    let mut stored: Vec<i32> = sqlx::query_scalar("SELECT id FROM kept")
        .fetch_all(&mut db)
        .await
        .expect("the rows");

    stored.retain(|id| *id > 0);

    tracker.close().await.expect("closed");
    db.close().await.expect("closed");
    let drop = format!("DROP DATABASE {name}");
    postgres.admin(&drop).await.expect("dropped");
    assert!(stored.is_sorted(), "{stored:?}");
}
