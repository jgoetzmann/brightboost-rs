//! What the harness does to a scenario's database, on a real one. `BB_PG_URL` names a Postgres to
//! use; without it the test starts its own.
use std::collections::BTreeSet;

use brightboost_parity::{
    postgres::ensure,
    rows::{Template, Tracker},
};
use sqlx::{Connection as _, PgConnection};

/// Enough versions of one row to fill its page several times.
const CHANGES: usize = 500;
/// How often two databases are put back. Without care they differed the third time.
const ROUNDS: i32 = 20;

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

/// A server can write what changes nothing, or what is undone, and the other one not. A row that does
/// not fit on the last page goes to an earlier one with just enough room, so what was there before
/// would decide the order.
#[tokio::test]
async fn two_databases_are_put_back_alike() {
    let given = std::env::var("BB_PG_URL").unwrap_or_default();
    let (postgres, _cluster) = ensure(&given).expect("a Postgres");
    let mut sides = Vec::new();
    for side in ["left", "right"] {
        let name = format!("rows_{side}_{}_test", std::process::id());
        let create = format!("CREATE DATABASE {name}");
        postgres.admin(&create).await.expect("a database");
        let url = postgres.url(&name);
        let mut db = PgConnection::connect(&url).await.expect("a connection");
        // Rows of 40 to 99 letters, on three pages.
        sqlx::raw_sql(
            "CREATE TABLE kept (id int PRIMARY KEY, what text);
             INSERT INTO kept SELECT n, repeat('x', 40 + n * 7 % 60) FROM generate_series(1, 150) n",
        )
        .execute(&mut db)
        .await
        .expect("a table");
        let template = Template::read(&url).await.expect("the rows");
        let tracker = Tracker::open(&url, &template).await.expect("a tracker");
        let mark = tracker.mark();
        sides.push((name, db, tracker, mark));
    }

    let mut layouts = Vec::new();
    for round in 0..ROUNDS {
        let mut touched = BTreeSet::new();
        for (side, (_, db, tracker, mark)) in (0..).zip(&mut sides) {
            // The second one writes more, and every other time it alone writes.
            if side == 1 || round % 2 == 0 {
                sqlx::query("INSERT INTO kept VALUES (1000, repeat('y', $1))")
                    .bind(round * 13 + side * 50)
                    .execute(db)
                    .await
                    .expect("a row");
            }
            touched.extend(tracker.touched(mark).await.expect("what was written to"));
        }
        assert_eq!(touched.len(), 1);
        for (_, db, tracker, mark) in &mut sides {
            tracker.back(mark, &touched).await.expect("put back");
            let layout: (i64, Vec<i32>) = sqlx::query_as(
                "SELECT pg_relation_size('kept'), (SELECT array_agg(id ORDER BY ctid) FROM kept)",
            )
            .fetch_one(db)
            .await
            .expect("the size and the order");
            layouts.push(layout);
        }
    }

    for (name, db, tracker, _) in sides {
        tracker.close().await.expect("closed");
        db.close().await.expect("closed");
        let drop = format!("DROP DATABASE {name}");
        postgres.admin(&drop).await.expect("dropped");
    }
    assert_eq!(layouts[0].1.len(), 150);
    for (at, layout) in layouts.iter().enumerate() {
        assert_eq!(layout, &layouts[0], "put back {at}");
    }
}
