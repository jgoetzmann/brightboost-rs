//! `Db` behind a pooler in transaction mode. `BB_PG_URL` names a Postgres to use; without it the
//! test starts its own.

use brightboost_parity::pooler::Pooler;
use brightboost_parity::postgres::ensure;
use brightboost_server::db::{Db, WAIT, transaction};
use tokio::net::TcpListener;
use tokio::task::JoinSet;

/// More than the pool has connections, so that they are shared and used again.
const AT_ONCE: i32 = 60;

/// Adds `n` by itself and in a transaction, reads it back, and returns whether all of it was right.
async fn round(db: Db, n: i32) -> Result<bool, sqlx::Error> {
    let alone = sqlx::query("INSERT INTO kept VALUES ($1, 'alone')").bind(n);
    let added = alone.execute(&db).await?.rows_affected();
    transaction(&db, async |tx| {
        let inside = sqlx::query("INSERT INTO kept VALUES ($1, 'inside')").bind(n);
        inside.execute(&mut *tx).await?;
        let inside = sqlx::query("UPDATE kept SET how = how || '!' WHERE n = $1").bind(n);
        inside.execute(&mut *tx).await.map(|_| ())
    })
    .await?;
    let how = sqlx::query_scalar::<_, String>("SELECT how FROM kept WHERE n = $1 ORDER BY how");
    let how = how.bind(n).fetch_all(&db).await?;
    let one = sqlx::query_scalar::<_, i32>("SELECT max(n) FROM kept WHERE n = $1");
    let one = one.bind(n).fetch_one(&db).await?;
    let none = sqlx::query_scalar::<_, i32>("SELECT n FROM kept WHERE n = -$1");
    let none = none.bind(n).fetch_optional(&db).await?;
    Ok(added == 1 && how == ["alone!", "inside!"] && one == n && none.is_none())
}

/// How many of the rounds came out wrong or failed.
async fn wrong(url: &str) -> usize {
    let db = Db::new(url, WAIT).expect("an address");
    let mut rounds = JoinSet::new();
    for n in 1..=AT_ONCE {
        rounds.spawn(round(db.clone(), n));
    }
    let done = rounds.join_all().await;
    db.close().await;
    done.iter()
        .filter(|right| !matches!(right, Ok(true)))
        .count()
}

#[tokio::test]
async fn a_pooler_may_change_the_connection_after_every_transaction() {
    let given = std::env::var("BB_PG_URL").unwrap_or_default();
    let (postgres, _cluster) = ensure(&given).expect("a Postgres");
    let name = format!("pooler_{}_test", std::process::id());
    let create = format!("CREATE DATABASE {name}");
    postgres.admin(&create).await.expect("a database");
    let direct = Db::new(&postgres.url(&name), WAIT).expect("an address");
    let table = sqlx::raw_sql("CREATE TABLE kept (n int, how text)");
    table.execute(&direct).await.expect("a table");

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
    let pooler = Pooler::start(listener, postgres.address().to_owned()).expect("a pooler");
    let url = postgres.url_through(pooler.port, &name);
    // Without its settings, so that the client asks for TLS first, as it does in production.
    let url = url.split('?').next().expect("an address").to_owned();

    let flagged = wrong(&format!("{url}?pgbouncer=true")).await;
    let stored = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM kept WHERE how LIKE '%!'");
    let stored = stored.fetch_one(&direct).await;
    let unflagged = wrong(&url).await;

    direct.close().await;
    let drop = format!("DROP DATABASE {name} WITH (FORCE)");
    postgres.admin(&drop).await.expect("dropped");
    assert_eq!(flagged, 0, "wrong or failed rounds");
    assert_eq!(stored.ok(), Some(i64::from(2 * AT_ONCE)));
    assert!(
        unflagged > 0,
        "this pooler is too kind to prove anything: named statements survived it"
    );
}
