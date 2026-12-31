//! What the harness does to a scenario's database, on a real one. `BB_PG_URL` names a Postgres to
//! use; without it the test starts its own.
use std::{collections::BTreeSet, time::Duration};

use brightboost_parity::{
    rows::{Template, Tracker},
    scratch::on_a_database,
};
use sqlx::Connection as _;

/// Enough versions of one row to fill its page several times.
const CHANGES: usize = 500;
/// How often two databases are put back. Without care they differed the third time.
const ROUNDS: i32 = 20;
/// Long enough for the first try to come too early.
const A_MOMENT: Duration = Duration::from_millis(30);
const LOOK: &str = "BEGIN ISOLATION LEVEL REPEATABLE READ; SELECT count(*) FROM kept";

/// Postgres uses the room of old versions again once nobody can see them, and a new row in such a
/// place comes before older ones.
#[tokio::test]
async fn rows_stay_in_the_order_they_were_stored_in() {
    on_a_database(async |database| {
        database
            .run("CREATE TABLE kept (id int PRIMARY KEY, n int); INSERT INTO kept VALUES (0, 0)")
            .await;
        let url = database.url();
        let template = Template::read(&url).await.expect("the rows");
        let tracker = Tracker::open(&url, &template).await.expect("a tracker");
        let mut db = database.connect().await;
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
        tracker.close().await.expect("closed");
        stored.retain(|id| *id > 0);
        assert!(stored.is_sorted(), "{stored:?}");
    })
    .await;
}

/// A server can write what changes nothing, or what is undone, and the other one not. A row that does
/// not fit on the last page goes to an earlier one with just enough room, so what was there before
/// would decide the order.
#[tokio::test]
async fn two_databases_are_put_back_alike() {
    on_a_database(async |left| {
        // Rows of 40 to 99 letters, on three pages.
        left.run(
            "CREATE TABLE kept (id int PRIMARY KEY, what text);
             INSERT INTO kept SELECT n, repeat('x', 40 + n * 7 % 60) FROM generate_series(1, 150) n",
        )
        .await;
        let right = left.copy().await;
        let mut sides = Vec::new();
        for database in [&left, &right] {
            let url = database.url();
            let template = Template::read(&url).await.expect("the rows");
            let tracker = Tracker::open(&url, &template).await.expect("a tracker");
            let mark = tracker.mark();
            sides.push((database.connect().await, tracker, mark));
        }

        let mut layouts = Vec::new();
        for round in 0..ROUNDS {
            let mut touched = BTreeSet::new();
            for (side, (db, tracker, mark)) in (0..).zip(&mut sides) {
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
            for (db, tracker, mark) in &mut sides {
                // Somebody else can be looking, and then the old rows stay until that is over.
                sqlx::raw_sql(LOOK).execute(&mut *db).await.expect("a look");
                let looked = async {
                    tokio::time::sleep(A_MOMENT).await;
                    sqlx::raw_sql("COMMIT").execute(&mut *db).await
                };
                let (back, looked) = tokio::join!(tracker.back(mark, &touched), looked);
                back.expect("put back");
                looked.expect("the end of the look");
                let layout: (i64, Vec<i32>) = sqlx::query_as(
                    "SELECT pg_relation_size('kept'), (SELECT array_agg(id ORDER BY ctid) FROM kept)",
                )
                .fetch_one(db)
                .await
                .expect("the size and the order");
                layouts.push(layout);
            }
        }

        for (db, tracker, _) in sides {
            tracker.close().await.expect("closed");
            db.close().await.expect("closed");
        }
        right.drop().await;
        assert_eq!(layouts[0].1.len(), 150);
        for (at, layout) in layouts.iter().enumerate() {
            assert_eq!(layout, &layouts[0], "put back {at}");
        }
    })
    .await;
}
