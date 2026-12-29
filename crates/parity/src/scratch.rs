//! A database of its own for one test, on a Postgres that the tests of one program share. `BB_PG_URL`
//! names one to use; without it they start their own.
use std::{
    panic::resume_unwind,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicU32, Ordering},
    },
};

use sqlx::{AssertSqlSafe, Connection as _, PgConnection};
use tokio::task::LocalSet;

use crate::{
    postgres::{Cluster, ensure},
    world::Postgres,
};

struct Server {
    postgres: Postgres,
    /// Stops with the last test that uses it.
    _cluster: Option<Cluster>,
}

/// Held while the server starts and while it stops, so that no test meets one that is stopping.
static SHARED: Mutex<Weak<Server>> = Mutex::new(Weak::new());

fn server() -> Arc<Server> {
    let mut shared = SHARED.lock().expect("no test panics while it holds this");
    shared.upgrade().unwrap_or_else(|| {
        let given = std::env::var("BB_PG_URL").unwrap_or_default();
        let (postgres, cluster) = ensure(&given).expect("a Postgres");
        let server = Arc::new(Server {
            postgres,
            _cluster: cluster,
        });
        *shared = Arc::downgrade(&server);
        server
    })
}

/// Panics where anything fails: it is only for tests.
#[derive(Clone)]
pub struct Database {
    server: Arc<Server>,
    pub name: String,
}

impl Database {
    /// Another one with the same rows. Nobody may be connected to this one.
    pub async fn copy(&self) -> Self {
        Self::new(self.server.clone(), &self.name).await
    }

    async fn new(server: Arc<Server>, template: &str) -> Self {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let n = COUNT.fetch_add(1, Ordering::Relaxed);
        let name = format!("scratch_{}_{n}_test", std::process::id());
        let create = format!("CREATE DATABASE {name} TEMPLATE {template}");
        server.postgres.admin(&create).await.expect("a database");
        Self { server, name }
    }

    #[must_use]
    pub fn url(&self) -> String {
        self.server.postgres.url(&self.name)
    }

    pub async fn connect(&self) -> PgConnection {
        let connected = PgConnection::connect(&self.url()).await;
        connected.expect("a connection")
    }

    pub async fn run(&self, statements: &str) {
        let mut db = self.connect().await;
        let done = sqlx::raw_sql(AssertSqlSafe(statements.to_owned()));
        done.execute(&mut db).await.expect(statements);
        db.close().await.expect("closed");
    }

    pub async fn count(&self, query: &str) -> i64 {
        let mut db = self.connect().await;
        let count = sqlx::query_scalar(AssertSqlSafe(query.to_owned()));
        let count = count.fetch_one(&mut db).await.expect(query);
        db.close().await.expect("closed");
        count
    }

    pub async fn drop(self) {
        let drop = format!("DROP DATABASE {} WITH (FORCE)", self.name);
        self.server.postgres.admin(&drop).await.expect("dropped");
    }
}

/// Runs a test on an empty database, which goes whatever comes of it.
pub async fn on_a_database<F: Future<Output = ()> + 'static>(test: impl FnOnce(Database) -> F) {
    let server = server();
    let database = Database::new(server.clone(), "template0").await;
    let here = LocalSet::new();
    let done = here.spawn_local(test(database.clone()));
    let done = here.run_until(done).await;
    database.drop().await;
    drop(here);
    let turn = SHARED.lock();
    drop(server);
    drop(turn);
    if let Err(e) = done {
        resume_unwind(e.into_panic());
    }
}
