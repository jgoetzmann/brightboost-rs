//! The database, and the two values Prisma's client makes itself: ids and dates.

use std::str::FromStr;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures_util::future::BoxFuture;
use futures_util::stream::{self, BoxStream};
use futures_util::{StreamExt, TryStreamExt};
use serde::{Serialize, Serializer};
use serde_json::value::RawValue;
use sqlx::pool::PoolConnection;
use sqlx::postgres::{
    PgConnectOptions, PgPool, PgPoolOptions, PgQueryResult, PgRow, PgStatement, PgTypeInfo,
};
use sqlx::{
    ConnectOptions, Connection as _, Describe, Either, Error, Execute, Executor, PgConnection,
    Postgres, SqlStr,
};
use time::PrimitiveDateTime;
use tokio::sync::{Semaphore, SemaphorePermit};

use crate::http::reply::Stop;
use crate::js::{self, Js};
use crate::zod::split_offset;

/// How long a request waits for a connection. The Node server measured this
/// for its transactions: with 2 s, a class finishing at once behind one locked
/// row lost seven of eight completions; with 5 s, none (#849).
pub const WAIT: Duration = Duration::from_secs(5);
/// Query parameters only Prisma understands.
const PRISMA_ONLY: [&str; 6] = [
    "schema",
    "connection_limit",
    "pool_timeout",
    "pgbouncer",
    "connect_timeout",
    "socket_timeout",
];

/// Prisma's default pool: two connections per core and one more.
fn default_connections() -> u32 {
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    u32::try_from(cores * 2 + 1).unwrap_or(1)
}

/// A `DATABASE_URL`, taken apart.
pub struct Address {
    pub connect: PgConnectOptions,
    /// How many connections it allows.
    limit: Option<u32>,
    /// `pgbouncer=true`: see [`Db`].
    pooler: bool,
}

impl FromStr for Address {
    type Err = Error;

    fn from_str(url: &str) -> Result<Self, Error> {
        let (base, query) = url.split_once('?').unwrap_or((url, ""));
        let (mut limit, mut pooler) = (None, false);
        let pairs = query.split('&').filter(|pair| {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            match name {
                "connection_limit" => limit = value.parse().ok().filter(|n| *n > 0),
                "pgbouncer" => pooler = value == "true",
                _ => {}
            }
            !pair.is_empty() && !PRISMA_ONLY.contains(&name)
        });
        let kept: Vec<&str> = pairs.collect();
        let connect = PgConnectOptions::from_str(&format!("{base}?{}", kept.join("&")))?
            .application_name("brightboost")
            .disable_statement_logging();
        Ok(Self {
            // Without a cache, statements have no names that could clash.
            connect: if pooler {
                connect.statement_cache_capacity(0)
            } else {
                connect
            },
            limit,
            pooler,
        })
    }
}

/// A connection of its own for work that is no request, or in words why there is none.
pub async fn connect(url: &str) -> Result<PgConnection, String> {
    let address: Address = url
        .parse()
        .map_err(|e| format!("the database address: {e}"))?;
    let connected = PgConnection::connect_with(&address.connect);
    let connected = tokio::time::timeout(WAIT, connected).await;
    connected
        .map_err(|_| "the database does not answer".to_owned())?
        .map_err(|e| format!("the database cannot be reached: {e}"))
}

/// The database. A statement given to it runs by itself, on any connection.
///
/// `sqlx` asks a connection whether it still works after every piece of work. That
/// is a second trip to the database, during which the next request waits. Work that
/// came to its end has shown it, so its connection is kept here, ready for the next.
/// Any other goes back to `sqlx`, which asks.
///
/// Behind a pooler in transaction mode a connection is ours for one transaction
/// at a time, and `sqlx` sends a statement in two steps, first its text and then
/// its values. Between them the pooler may give the connection to someone else,
/// whose values would then meet our statement. So there each statement gets a
/// transaction of its own, as with Prisma. That takes four trips to the database
/// instead of one, which is why a pooler in session mode is the better choice.
#[derive(Clone, Debug)]
pub struct Db(Arc<Connections>);

#[derive(Debug)]
struct Connections {
    pool: PgPool,
    pooler: bool,
    wait: Duration,
    /// One for each connection the pool may open.
    turns: Semaphore,
    ready: Mutex<Vec<Kept>>,
}

#[derive(Debug)]
struct Kept {
    connection: PoolConnection<Postgres>,
    /// When `sqlx` handed it out.
    since: Instant,
    used: Instant,
}

/// How often `sqlx` gets kept connections back: it tests them, and closes the old and the idle.
const SWEEP: Duration = Duration::from_secs(60);
/// A connection in constant use goes back too, or it would never reach its age.
const LONGEST_KEPT: Duration = Duration::from_secs(10 * 60);

/// A connection for one piece of work. Dropped, it goes back to `sqlx`.
struct Lease<'a> {
    kept: Kept,
    db: &'a Connections,
    _turn: SemaphorePermit<'a>,
}

impl Lease<'_> {
    /// Its work came to its end and left nothing behind.
    fn keep(mut self) {
        self.kept.used = Instant::now();
        let mut ready = self.db.ready();
        if !self.db.pool.is_closed() {
            ready.push(self.kept);
        }
    }
}

impl Connections {
    fn ready(&self) -> MutexGuard<'_, Vec<Kept>> {
        self.ready.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn lease(&self) -> Result<Lease<'_>, Error> {
        // A timer and a box only for those who have to wait.
        if let Ok(turn) = self.turns.try_acquire()
            && let Some(kept) = self.ready().pop()
        {
            return Ok(self.hand_out(kept, turn));
        }
        let waited = tokio::time::timeout(self.wait, Box::pin(self.next()));
        waited.await.unwrap_or(Err(Error::PoolTimedOut))
    }

    async fn next(&self) -> Result<Lease<'_>, Error> {
        let turn = self.turns.acquire().await.map_err(|_| Error::PoolClosed)?;
        let kept = self.ready().pop();
        if let Some(kept) = kept {
            return Ok(self.hand_out(kept, turn));
        }
        let connection = self.pool.acquire().await?;
        let now = Instant::now();
        let kept = Kept {
            connection,
            since: now,
            used: now,
        };
        Ok(self.hand_out(kept, turn))
    }

    fn hand_out<'a>(&'a self, kept: Kept, turn: SemaphorePermit<'a>) -> Lease<'a> {
        Lease {
            kept,
            db: self,
            _turn: turn,
        }
    }

    fn sweep(&self) {
        let stale =
            |kept: &mut Kept| kept.used.elapsed() >= SWEEP || kept.since.elapsed() >= LONGEST_KEPT;
        self.ready().extract_if(.., stale).for_each(drop);
    }
}

type Step = Either<PgQueryResult, PgRow>;

impl Db {
    /// Connects lazily, so the server listens while the database is still away.
    pub fn new(url: &str, wait: Duration) -> Result<Self, Error> {
        let address: Address = url.parse()?;
        let limit = address.limit.unwrap_or_else(default_connections);
        let pool = PgPoolOptions::new()
            .max_connections(limit)
            .acquire_timeout(wait)
            // A ping before every request would double its trips to the database.
            .test_before_acquire(false)
            .connect_lazy_with(address.connect);
        let connections = Arc::new(Connections {
            pool,
            pooler: address.pooler,
            wait,
            turns: Semaphore::new(limit as usize),
            ready: Mutex::default(),
        });
        let swept = Arc::downgrade(&connections);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(SWEEP).await;
                let Some(connections) = swept.upgrade() else {
                    return;
                };
                connections.sweep();
            }
        });
        Ok(Self(connections))
    }

    pub async fn close(&self) {
        // Closed from here on, though not before the last connection is back.
        let closed = self.0.pool.close();
        self.0.ready().clear();
        closed.await;
    }

    async fn steps<'q>(self, query: impl Execute<'q, Postgres> + 'q) -> Result<Vec<Step>, Error> {
        let mut lease = self.0.lease().await?;
        let connection = &mut lease.kept.connection;
        let steps = if self.0.pooler {
            // In a box, or every statement would carry the room for it.
            let alone = async {
                let mut tx = connection.begin().await?;
                let steps = tx.fetch_many(query).try_collect().await?;
                tx.commit().await.map(|()| steps)
            };
            Box::pin(alone).await?
        } else {
            connection.fetch_many(query).try_collect().await?
        };
        lease.keep();
        Ok(steps)
    }

    async fn row<'q>(self, query: impl Execute<'q, Postgres> + 'q) -> Result<Option<PgRow>, Error> {
        let mut lease = self.0.lease().await?;
        let connection = &mut lease.kept.connection;
        let row = if self.0.pooler {
            let alone = async {
                let mut tx = connection.begin().await?;
                let row = tx.fetch_optional(query).await?;
                tx.commit().await.map(|()| row)
            };
            Box::pin(alone).await?
        } else {
            connection.fetch_optional(query).await?
        };
        lease.keep();
        Ok(row)
    }
}

impl<'c> Executor<'c> for &Db {
    type Database = Postgres;

    fn fetch_many<'e, 'q: 'e, E>(self, query: E) -> BoxStream<'e, Result<Step, Error>>
    where
        'c: 'e,
        E: 'q + Execute<'q, Postgres>,
    {
        let steps = self.clone().steps(query);
        stream::once(steps)
            .map_ok(|steps| stream::iter(steps.into_iter().map(Ok)))
            .try_flatten()
            .boxed()
    }

    fn fetch_optional<'e, 'q: 'e, E>(self, query: E) -> BoxFuture<'e, Result<Option<PgRow>, Error>>
    where
        'c: 'e,
        E: 'q + Execute<'q, Postgres>,
    {
        Box::pin(self.clone().row(query))
    }

    fn prepare_with<'e>(
        self,
        sql: SqlStr,
        parameters: &'e [PgTypeInfo],
    ) -> BoxFuture<'e, Result<PgStatement, Error>>
    where
        'c: 'e,
    {
        self.0.pool.prepare_with(sql, parameters)
    }

    fn describe<'e>(self, sql: SqlStr) -> BoxFuture<'e, Result<Describe<Postgres>, Error>>
    where
        'c: 'e,
    {
        self.0.pool.describe(sql)
    }
}

/// How long a transaction may take. One that waits longer for a lock is undone
/// and answered with an error, and the client tries again.
const LONGEST_TRANSACTION: Duration = Duration::from_secs(5);

/// Runs a transaction, which is undone when its time is up.
pub async fn in_time<T>(work: impl Future<Output = Result<T, Stop>>) -> Result<T, Stop> {
    within(LONGEST_TRANSACTION, work).await
}

/// [`in_time`], for a transaction with a limit of its own.
pub async fn within<T>(
    limit: Duration,
    work: impl Future<Output = Result<T, Stop>>,
) -> Result<T, Stop> {
    let done = tokio::time::timeout(limit, work).await;
    done.unwrap_or_else(|_| Err(Stop::Unexpected("a transaction took too long".to_owned())))
}

/// Does its work in one transaction, which counts only if the work succeeds. A
/// refusal is answered after its locks are gone, as Node does: a transaction that
/// is merely dropped is undone some time after the answer, and the caller's next
/// request could wait for it.
pub async fn transaction<T, E: From<Error>>(
    db: &Db,
    work: impl AsyncFnOnce(&mut PgConnection) -> Result<T, E>,
) -> Result<T, E> {
    let mut lease = db.0.lease().await?;
    let mut tx = lease.kept.connection.begin().await?;
    let done = work(&mut tx).await;
    if done.is_ok() {
        tx.commit().await?;
    } else if let Err(error) = tx.rollback().await {
        // The connection is lost, and the transaction with it.
        eprintln!("A transaction could not be undone: {error}");
        return done;
    }
    lease.keep();
    done
}

/// `Date.now()`.
pub fn now_ms() -> i64 {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
}

/// A `timestamp(3)`, printed as `Date.prototype.toISOString` prints it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, sqlx::Type)]
#[sqlx(transparent)]
pub struct Date(pub PrimitiveDateTime);

const NANOS_PER_MS: i128 = 1_000_000;
const ISO: &[u8; 24] = b"0000-00-00T00:00:00.000Z";

impl Date {
    pub fn now() -> Self {
        Self::from_ms(now_ms())
    }

    pub fn from_ms(ms: i64) -> Self {
        let at = time::OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * NANOS_PER_MS)
            .unwrap_or(time::OffsetDateTime::UNIX_EPOCH);
        Self(PrimitiveDateTime::new(at.date(), at.time()))
    }

    /// `new Date(text)` for text `z.string().datetime({ offset: true })` accepts.
    /// Digits after the third of a fraction are dropped.
    pub fn parse(text: &str) -> Option<Self> {
        let (local, offset_minutes) = split_offset(text)?;
        let part = |from: usize, to: usize| local.get(from..to)?.parse::<u16>().ok();
        let small = |from, to| u8::try_from(part(from, to)?).ok();
        let month = time::Month::try_from(small(5, 7)?).ok()?;
        let date = time::Date::from_calendar_date(part(0, 4)?.into(), month, small(8, 10)?);
        let second = if local.len() > 16 { small(17, 19)? } else { 0 };
        let fraction = local.get(20..).unwrap_or_default();
        let millis: String = fraction.chars().chain("000".chars()).take(3).collect();
        let at = time::Time::from_hms_milli(
            small(11, 13)?,
            small(14, 16)?,
            second,
            millis.parse().ok()?,
        );
        let local = PrimitiveDateTime::new(date.ok()?, at.ok()?);
        local
            .checked_sub(time::Duration::minutes(offset_minutes))
            .map(Self)
    }

    /// For a `timestamptz` column.
    pub fn utc(self) -> time::OffsetDateTime {
        self.0.assume_utc()
    }

    /// `date.getTime()`.
    pub fn ms(self) -> i64 {
        let nanos = self.0.assume_utc().unix_timestamp_nanos();
        i64::try_from(nanos.div_euclid(NANOS_PER_MS)).unwrap_or(i64::MAX)
    }

    pub fn iso(self) -> String {
        let mut out = *ISO;
        String::from_utf8_lossy(self.write_iso(&mut out)).into_owned()
    }

    /// Fills the digits in. Lists of a learner's work are mostly dates, and
    /// `format!` took a tenth of the time such a list needs.
    fn write_iso(self, out: &mut [u8; 24]) -> &[u8] {
        let (date, at) = (self.0.date(), self.0.time());
        let mut put = |to: std::ops::Range<usize>, mut n: u16| {
            for digit in out[to].iter_mut().rev() {
                *digit = b'0' + u8::try_from(n % 10).unwrap_or_default();
                n /= 10;
            }
        };
        put(0..4, u16::try_from(date.year()).unwrap_or_default());
        put(5..7, u8::from(date.month()).into());
        put(8..10, date.day().into());
        put(11..13, at.hour().into());
        put(14..16, at.minute().into());
        put(17..19, at.second().into());
        put(20..23, at.millisecond());
        out
    }
}

impl Serialize for Date {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut out = *ISO;
        let text = std::str::from_utf8(self.write_iso(&mut out));
        s.serialize_str(text.unwrap_or_default())
    }
}

/// A `jsonb` column selected as text, printed as JavaScript prints it back.
#[derive(Clone, Debug, PartialEq, Eq, sqlx::Type)]
#[sqlx(transparent)]
pub struct Json(pub String);

impl Json {
    pub fn value(&self) -> Js {
        js::from_pg_json(&self.0)
    }
}

impl Serialize for Json {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        // Most are only passed on, so they are not taken apart.
        match js::respell_pg_json(&self.0).map(RawValue::from_string) {
            Some(Ok(text)) => text.serialize(s),
            _ => self.value().serialize(s),
        }
    }
}

/// The rows of a statement that brings one array for each column, which decodes in
/// half the time of row after row: `rows!(found => Row { id, name })`. What is
/// the same in every row follows a semicolon.
macro_rules! rows {
    ($found:ident => $row:ident { $($column:ident),* $(; $($field:ident: $value:expr),*)? }) => {{
        $(let mut $column = $found.$column.unwrap_or_default().into_iter();)*
        std::iter::from_fn(move || {
            Some($row { $($column: $column.next()?,)* $($($field: $value,)*)? })
        })
    }};
}
pub(crate) use rows;

/// Prisma's `cuid()`: `c`, the time, a counter, a fingerprint and randomness.
pub fn cuid() -> String {
    const BASE: u32 = 36;
    const BLOCK: usize = 4;
    const BLOCK_VALUES: u32 = BASE.pow(4);
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    static FINGERPRINT: std::sync::LazyLock<String> =
        std::sync::LazyLock::new(|| base36(u64::from(std::process::id() % BLOCK_VALUES), BLOCK));
    let count = COUNTER.fetch_add(1, Ordering::Relaxed) % BLOCK_VALUES;
    let random = u64::from_le_bytes(random()) % u64::from(BLOCK_VALUES).pow(2);
    format!(
        "c{}{}{}{}",
        base36(now_ms().unsigned_abs(), 8),
        base36(u64::from(count), BLOCK),
        *FINGERPRINT,
        base36(random, BLOCK * 2)
    )
}

/// `crypto.randomUUID()`: version 4.
pub fn uuid_v4() -> String {
    uuid(4, random())
}

/// Version 7: the time in milliseconds, then randomness.
pub fn uuid_v7() -> String {
    let mut bytes = random();
    let ms = now_ms().to_be_bytes();
    bytes[..6].copy_from_slice(&ms[2..]);
    uuid(7, bytes)
}

fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    // The operating system's source does not fail once the process has started.
    getrandom::fill(&mut bytes).unwrap_or_default();
    bytes
}

fn uuid(version: u8, mut bytes: [u8; 16]) -> String {
    bytes[6] = version << 4 | bytes[6] & 0x0f;
    bytes[8] = 0x80 | bytes[8] & 0x3f;
    let mut out = String::with_capacity(36);
    for (i, byte) in bytes.iter().enumerate() {
        if matches!(i, 4 | 6 | 8 | 10) {
            out.push('-');
        }
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn base36(mut n: u64, width: usize) -> String {
    const DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut out = Vec::new();
    while n > 0 || out.len() < width {
        out.push(DIGITS[usize::try_from(n % 36).unwrap_or(0)]);
        n /= 36;
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use brightboost_parity::scratch::on_a_database;
    use sqlx::postgres::PgSslMode;

    use super::{Address, Date, Db, Kept, LONGEST_KEPT, SWEEP, WAIT, cuid, uuid_v4, uuid_v7};

    fn ago(past: Duration) -> Instant {
        Instant::now().checked_sub(past).expect("a past")
    }

    #[tokio::test]
    async fn an_idle_or_an_old_connection_goes_back_to_sqlx() {
        on_a_database(async |database| {
            let db = Db::new(&database.url(), WAIT).expect("an address");
            let kept_after = async |age: fn(&mut Kept)| {
                let one = sqlx::query("SELECT 1").execute(&db).await;
                assert_eq!(one.ok().map(|done| done.rows_affected()), Some(1));
                db.0.ready().iter_mut().for_each(age);
                db.0.sweep();
                db.0.ready().len()
            };
            assert_eq!(kept_after(|_| ()).await, 1, "in use");
            assert_eq!(kept_after(|kept| kept.used = ago(SWEEP)).await, 0, "idle");
            let old = |kept: &mut Kept| kept.since = ago(LONGEST_KEPT);
            assert_eq!(kept_after(old).await, 0, "old");
            db.close().await;
        })
        .await;
    }

    #[test]
    fn prismas_url_parameters_are_understood() {
        let read = |query| {
            let url = format!("postgres://h/db{query}");
            let address: Address = url.parse().expect("an address");
            let database = address.connect.get_database().map(str::to_owned);
            assert_eq!(database.as_deref(), Some("db"), "{query}");
            let tls = matches!(address.connect.get_ssl_mode(), PgSslMode::Require);
            (address.limit, address.pooler, tls)
        };
        assert_eq!(read(""), (None, false, false));
        let all = "?schema=public&connection_limit=7&sslmode=require&pool_timeout=3";
        assert_eq!(read(all), (Some(7), false, true));
        assert_eq!(read("?connection_limit=0"), (None, false, false));
        assert_eq!(read("?pgbouncer=true"), (None, true, false));
        assert_eq!(read("?pgbouncer=false"), (None, false, false));
        assert_eq!(read("?sslmode=require&pgbouncer=true"), (None, true, true));
    }

    #[test]
    fn dates_print_as_javascripts() {
        assert_eq!(Date::from_ms(0).iso(), "1970-01-01T00:00:00.000Z");
        let date = Date::from_ms(1_798_508_011_007);
        assert_eq!(date.iso(), "2026-12-29T01:33:31.007Z");
        assert_eq!(date.ms(), 1_798_508_011_007);
    }

    #[test]
    fn uuids_carry_their_version() {
        let (four, seven) = (uuid_v4(), uuid_v7());
        for (id, version) in [(&four, '4'), (&seven, '7')] {
            assert!(crate::zod::string().uuid(None).accepts(id), "{id}");
            assert_eq!(id.chars().nth(14), Some(version));
        }
        assert!(uuid_v7() > seven || uuid_v7()[..13] == seven[..13]);
        assert_ne!(four, uuid_v4());
    }

    #[test]
    fn ids_look_like_prismas_and_differ() {
        let (a, b) = (cuid(), cuid());
        assert_ne!(a, b);
        assert_eq!(a.len(), 25);
        assert!(a.starts_with('c'));
        assert!(
            a.bytes()
                .all(|b| b.is_ascii_digit() || b.is_ascii_lowercase())
        );
    }
}
