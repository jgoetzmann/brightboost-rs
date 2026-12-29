//! What every scenario starts from: the template database, the names, the clock, free ports.
use std::{
    collections::{BTreeMap, HashSet},
    ops::RangeInclusive,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use sqlx::{AssertSqlSafe, Connection as _, PgConnection};
use tokio::net::TcpListener;

use crate::{
    Result, auth,
    corpus::{self, GUEST, Lookup},
    ledger::node_binary,
    rows::Template,
};

pub const CRATE_DIR: &str = "crates/parity";
/// Signs the tokens of a run. Not a secret: it protects nothing but throwaway databases.
pub const SESSION_SECRET: &str = "parity-only-session-secret";

/// How to reach Postgres, without a database name.
#[derive(Debug, Clone)]
pub struct Postgres {
    credentials: String,
    address: String,
}

impl Postgres {
    /// From `postgresql://user[:password]@host:port[/ignored]`.
    pub fn parse(url: &str) -> Result<Self> {
        let rest = url
            .strip_prefix("postgresql://")
            .or_else(|| url.strip_prefix("postgres://"))
            .ok_or("the Postgres URL must start with postgresql://")?;
        let (credentials, rest) = rest.split_once('@').unwrap_or(("postgres", rest));
        let address = rest.split(['/', '?']).next().unwrap_or(rest);
        let address = if address.contains(':') {
            address.to_owned()
        } else {
            format!("{address}:5432")
        };
        Ok(Self {
            credentials: credentials.into(),
            address,
        })
    }

    pub fn address(&self) -> &str {
        &self.address
    }

    pub fn url(&self, database: &str) -> String {
        format!(
            "postgresql://{}@{}/{database}?sslmode=disable",
            self.credentials, self.address
        )
    }

    pub fn url_through(&self, port: u16, database: &str) -> String {
        format!(
            "postgresql://{}@127.0.0.1:{port}/{database}?sslmode=disable",
            self.credentials
        )
    }

    pub async fn admin(&self, statement: &str) -> Result<()> {
        let mut db = PgConnection::connect(&self.url("postgres")).await?;
        sqlx::raw_sql(AssertSqlSafe(statement.to_owned()))
            .execute(&mut db)
            .await?;
        db.close().await?;
        Ok(())
    }
}

/// Ports from 1024 up that `fetch` refuses to call ("bad port" in the Fetch standard). On one of
/// them, Node could not tell the recorder anything.
const NEVER_FETCHED: [u16; 19] = [
    1719, 1720, 1723, 2049, 3659, 4045, 4190, 5060, 5061, 6000, 6566, 6665, 6666, 6667, 6668, 6669,
    6679, 6697, 10080,
];

#[derive(Debug, Clone)]
pub struct Settings {
    /// This repository.
    pub root: PathBuf,
    /// Where `backend/dist` and its `node_modules` are; the same tree in CI.
    pub node_root: PathBuf,
    pub postgres: Postgres,
    /// A migrated and seeded database that is only ever cloned.
    pub base_template: String,
    /// Put before every database name, for machines shared by several runs.
    pub prefix: String,
    pub ports: RangeInclusive<u16>,
    /// Store the rows of the right database in another order. An answer that then differs has an
    /// order no query asks for.
    pub shuffle: bool,
    /// Put a strict [`Pooler`](crate::pooler::Pooler) before Postgres and tell the servers so.
    pub pooler: bool,
    /// SQL for people who are not in the fixtures.
    pub people: Option<String>,
}

pub struct World {
    pub settings: Settings,
    pub node: PathBuf,
    pub template: Template,
    pub known: Arc<HashSet<String>>,
    pub started_s: i64,
    pub logs: PathBuf,
    names: BTreeMap<String, String>,
    tokens: BTreeMap<String, String>,
    database: String,
    shuffled: Option<String>,
    counter: AtomicUsize,
    busy: Mutex<HashSet<u16>>,
}

/// A new key for signing sessions.
pub fn new_secret() -> Result<String> {
    let mut bytes = [0; 32];
    aws_lc_rs::rand::fill(&mut bytes).map_err(|_| "the system gave no random bytes")?;
    Ok(crate::ledger::hex(&bytes))
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or_default()
}

/// A run must not straddle a UTC midnight: "today" would differ between two servers.
const MIDNIGHT_MARGIN_S: i64 = 240;
const DAY_S: i64 = 86_400;

impl World {
    pub async fn build(settings: Settings) -> Result<Self> {
        let left = DAY_S - now_ms() / 1000 % DAY_S;
        if left < MIDNIGHT_MARGIN_S {
            eprintln!("waiting {left} s for UTC midnight to pass");
            tokio::time::sleep(Duration::from_secs(left.unsigned_abs() + 1)).await;
        }
        let node = node_binary()?;
        let pg = settings.postgres.clone();
        let pid = std::process::id();
        drop_leftovers(&settings).await?;
        let database = format!("{}parity_{pid}_template_test", settings.prefix);
        pg.admin(&format!(
            r#"CREATE DATABASE "{database}" TEMPLATE "{}""#,
            settings.base_template
        ))
        .await
        .map_err(|e| format!("cloning {}: {e}", settings.base_template))?;
        let url = pg.url(&database);
        load_fixtures(&url, &settings.root, settings.people.as_deref()).await?;
        settle(&url).await?;
        let shuffled = if settings.shuffle {
            let name = format!("{}parity_{pid}_shuffled_test", settings.prefix);
            pg.admin(&format!(
                r#"CREATE DATABASE "{name}" TEMPLATE "{database}""#
            ))
            .await?;
            shuffle(&pg.url(&name), 0).await?;
            Some(name)
        } else {
            None
        };
        let template = Template::read(&url).await?;
        let started_s = now_ms() / 1000;
        let (names, tokens) = read_names(
            &url,
            &settings.root.join(CRATE_DIR).join("corpus"),
            started_s,
        )
        .await?;
        let logs = settings.root.join("target/parity");
        std::fs::create_dir_all(&logs)?;
        Ok(Self {
            node,
            known: Arc::new(template.known_values()),
            template,
            started_s,
            logs,
            names,
            tokens,
            database,
            shuffled,
            counter: AtomicUsize::new(0),
            busy: Mutex::new(HashSet::new()),
            settings,
        })
    }

    pub async fn close(&self) -> Result<()> {
        if let Some(name) = &self.shuffled {
            self.drop_database(name).await?;
        }
        self.drop_database(&self.database).await
    }

    /// Stores the rows of a database in another order, a new one each round, while nobody uses it.
    pub async fn shuffle(&self, database: &str, round: usize) -> Result<()> {
        shuffle(&self.settings.postgres.url(database), round).await
    }

    /// A fresh copy of the template.
    pub async fn clone_database(&self, shuffled: bool) -> Result<String> {
        let template = self
            .shuffled
            .as_ref()
            .filter(|_| shuffled)
            .unwrap_or(&self.database);
        let name = format!(
            "{}parity_{}_{}_test",
            self.settings.prefix,
            std::process::id(),
            self.next()
        );
        self.settings
            .postgres
            .admin(&format!(
                r#"CREATE DATABASE "{name}" TEMPLATE "{template}""#
            ))
            .await?;
        Ok(name)
    }

    pub async fn drop_database(&self, name: &str) -> Result<()> {
        self.settings
            .postgres
            .admin(&format!(r#"DROP DATABASE IF EXISTS "{name}" WITH (FORCE)"#))
            .await
    }

    pub fn next(&self) -> usize {
        self.counter.fetch_add(1, Ordering::Relaxed)
    }

    /// A listener on a free port of our range.
    pub async fn listen(&self) -> Result<TcpListener> {
        for port in self.settings.ports.clone() {
            if NEVER_FETCHED.contains(&port) || !self.reserve(port) {
                continue;
            }
            if let Ok(listener) = TcpListener::bind(("127.0.0.1", port)).await {
                return Ok(listener);
            }
        }
        Err("no free port in the range; use fewer jobs or a wider --ports".into())
    }

    fn reserve(&self, port: u16) -> bool {
        self.busy
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(port)
    }

    pub fn release(&self, port: u16) {
        self.busy
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&port);
    }

    /// The `Authorization` header of a corpus user.
    pub fn authorization(&self, user: &str) -> Result<Option<String>> {
        if user == GUEST {
            return Ok(None);
        }
        self.tokens
            .get(user)
            .cloned()
            .map(Some)
            .ok_or_else(|| format!("no user is called {user}").into())
    }

    /// `{{name}}` from what the scenario saved, the names file, or a function.
    pub fn fill(&self, text: &str, saved: &BTreeMap<String, String>) -> Result<String> {
        let mut out = String::new();
        let mut rest = text;
        while let Some((before, after)) = rest.split_once("{{") {
            let (name, after) = after
                .split_once("}}")
                .ok_or_else(|| format!("unclosed {{{{ in {text}"))?;
            out.push_str(before);
            out.push_str(&self.value(name, saved)?);
            rest = after;
        }
        out.push_str(rest);
        Ok(out)
    }

    fn value(&self, name: &str, saved: &BTreeMap<String, String>) -> Result<String> {
        if let Some(v) = saved.get(name).or_else(|| self.names.get(name)) {
            return Ok(v.clone());
        }
        if let Some(user) = name.strip_prefix("token:") {
            return Ok(self
                .authorization(user)?
                .and_then(|h| h.strip_prefix("Bearer ").map(str::to_owned))
                .unwrap_or_default());
        }
        // `times:300:x` is a text of 300 x.
        if let Some((n, text)) = name.strip_prefix("times:").and_then(|r| r.split_once(':')) {
            return Ok(text.repeat(n.parse()?));
        }
        // `at:-3` is three hours before the run started.
        if let Some(hours) = name.strip_prefix("at:") {
            let at = time::OffsetDateTime::from_unix_timestamp(self.started_s)?
                + time::Duration::hours(hours.parse()?);
            return Ok(at.format(time::macros::format_description!(
                "[year]-[month]-[day]T[hour]:[minute]:[second].000Z"
            ))?);
        }
        Err(format!("nothing is called {{{{{name}}}}}").into())
    }
}

/// Databases of runs that were killed.
async fn drop_leftovers(settings: &Settings) -> Result<()> {
    let mut db = PgConnection::connect(&settings.postgres.url("postgres")).await?;
    let names: Vec<String> = sqlx::query_scalar("SELECT datname::text FROM pg_database")
        .fetch_all(&mut db)
        .await?;
    db.close().await?;
    let start = format!("{}parity_", settings.prefix);
    for name in names {
        let pid = name
            .strip_prefix(&start)
            .and_then(|r| r.split('_').next())
            .filter(|p| p.parse::<u32>().is_ok());
        if let Some(pid) = pid
            && Path::new("/proc/self").exists()
            && !Path::new("/proc").join(pid).exists()
        {
            settings
                .postgres
                .admin(&format!(r#"DROP DATABASE IF EXISTS "{name}" WITH (FORCE)"#))
                .await?;
        }
    }
    Ok(())
}

/// Runs every fixture, and then `people`, in one transaction, so `now()` is one moment for all of them.
pub async fn load_fixtures(url: &str, root: &Path, people: Option<&str>) -> Result<()> {
    let dir = root.join(CRATE_DIR).join("fixtures");
    let mut files: Vec<_> = std::fs::read_dir(dir)?
        .collect::<std::io::Result<Vec<_>>>()?
        .into_iter()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "sql"))
        .collect();
    files.sort();
    let mut db = PgConnection::connect(url).await?;
    let mut tx = db.begin().await?;
    for file in files {
        let text = std::fs::read_to_string(&file)?;
        sqlx::raw_sql(AssertSqlSafe(text))
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("{}: {e}", file.display()))?;
    }
    if let Some(people) = people {
        sqlx::raw_sql(AssertSqlSafe(people.to_owned()))
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("the people: {e}"))?;
    }
    tx.commit().await?;
    db.close().await?;
    Ok(())
}

/// Where no `ORDER BY` decides, the order of rows is the plan's. Statistics are taken once, here, and
/// never again, so that both servers get the same plans from the first request to the last.
async fn settle(url: &str) -> Result<()> {
    each_table(url, |table, _| {
        format!("ALTER TABLE {table} SET (autovacuum_enabled = false); VACUUM ANALYZE {table};")
    })
    .await
}

/// Rewrites every table in the order of a hash of its key and the round. Two rows that one round
/// leaves in their order change places in another.
async fn shuffle(url: &str, round: usize) -> Result<()> {
    each_table(url, |table, key| {
        format!(
            "CREATE INDEX px_shuffle ON {table} (md5({key} || ' {round}')); \
             CLUSTER {table} USING px_shuffle; DROP INDEX px_shuffle; ANALYZE {table};"
        )
    })
    .await
}

/// Runs a statement for each table, given its quoted name and its key as one text.
async fn each_table(url: &str, statement: impl Fn(&str, &str) -> String) -> Result<()> {
    let mut db = PgConnection::connect(url).await?;
    let tables: Vec<(String, String)> = sqlx::query_as(
        r#"SELECT c.oid::regclass::text, string_agg(format('%I::text', a.attname), ' || ')
           FROM pg_class c
           JOIN pg_index i ON i.indrelid = c.oid AND i.indisprimary
           JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum = ANY (i.indkey)
           WHERE c.relkind = 'r' AND c.relnamespace = 'public'::regnamespace
           GROUP BY c.oid"#,
    )
    .fetch_all(&mut db)
    .await?;
    for (table, key) in tables {
        // VACUUM refuses to share a statement with another one.
        for one in statement(&table, &key).split_inclusive(';') {
            sqlx::raw_sql(AssertSqlSafe(one.to_owned()))
                .execute(&mut db)
                .await
                .map_err(|e| format!("{one}: {e}"))?;
        }
    }
    db.close().await?;
    Ok(())
}

type Named = BTreeMap<String, String>;

async fn read_names(url: &str, corpus: &Path, now_s: i64) -> Result<(Named, Named)> {
    let raw = corpus::load_names(corpus)?;
    let mut db = PgConnection::connect(url).await?;
    let mut names = Named::new();
    let mut tokens = Named::new();
    for (name, lookup) in &raw.vars {
        names.insert(name.clone(), look_up(&mut db, name, lookup).await?);
    }
    for (name, user) in &raw.users {
        let id = look_up(&mut db, name, &user.id).await?;
        let token = auth::token(
            SESSION_SECRET,
            now_s,
            &id,
            &user.role,
            user.auth.as_deref(),
            (!user.no_sv).then_some(user.sv),
        );
        names.insert(format!("id:{name}"), id);
        tokens.insert(name.clone(), format!("Bearer {token}"));
    }
    for (name, header) in auth::bad_tokens(SESSION_SECRET, now_s) {
        tokens.insert(format!("bad:{name}"), header);
    }
    db.close().await?;
    Ok((names, tokens))
}

async fn look_up(db: &mut PgConnection, name: &str, lookup: &Lookup) -> Result<String> {
    match lookup {
        Lookup::Literal(v) => Ok(v.clone()),
        Lookup::Query { sql } => sqlx::query_scalar::<_, String>(AssertSqlSafe(sql.clone()))
            .fetch_one(db)
            .await
            .map_err(|e| format!("{name}: {sql}: {e}").into()),
    }
}
