//! The pool, and the two values Prisma's client makes itself: ids and dates.

use std::str::FromStr;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Serialize, Serializer};
use sqlx::postgres::{PgConnectOptions, PgPool, PgPoolOptions};
use sqlx::{ConnectOptions, PgConnection};
use time::PrimitiveDateTime;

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

/// Splits what Prisma alone reads off a `DATABASE_URL`.
fn split_url(url: &str) -> (String, Option<u32>) {
    let Some((base, query)) = url.split_once('?') else {
        return (url.to_owned(), None);
    };
    let mut limit = None;
    let kept: Vec<&str> = query
        .split('&')
        .filter(|pair| {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            if name == "connection_limit" {
                limit = value.parse().ok().filter(|n| *n > 0);
            }
            !PRISMA_ONLY.contains(&name)
        })
        .collect();
    if kept.is_empty() {
        return (base.to_owned(), limit);
    }
    (format!("{base}?{}", kept.join("&")), limit)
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
pub async fn transaction<T, E: From<sqlx::Error>>(
    db: &PgPool,
    work: impl AsyncFnOnce(&mut PgConnection) -> Result<T, E>,
) -> Result<T, E> {
    let mut tx = db.begin().await?;
    let done = work(&mut tx).await;
    if done.is_ok() {
        tx.commit().await?;
    } else if let Err(error) = tx.rollback().await {
        // The connection is lost, and the transaction with it.
        eprintln!("A transaction could not be undone: {error}");
    }
    done
}

/// Connects lazily, so the server listens while the database is still away.
pub fn pool(url: &str, wait: Duration) -> Result<PgPool, sqlx::Error> {
    let (url, limit) = split_url(url);
    let options = PgConnectOptions::from_str(&url)?
        .application_name("brightboost")
        .disable_statement_logging();
    Ok(PgPoolOptions::new()
        .max_connections(limit.unwrap_or_else(default_connections))
        .acquire_timeout(wait)
        // A ping before every request would double its trips to the database.
        .test_before_acquire(false)
        .connect_lazy_with(options))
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
        self.value().serialize(s)
    }
}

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
    use super::{Date, cuid, split_url, uuid_v4, uuid_v7};

    #[test]
    fn prismas_url_parameters_are_taken_out() {
        let split = |url| split_url(url);
        assert_eq!(split("postgres://h/db"), ("postgres://h/db".into(), None));
        assert_eq!(
            split("postgres://h/db?schema=public&connection_limit=7&sslmode=require"),
            ("postgres://h/db?sslmode=require".into(), Some(7))
        );
        assert_eq!(
            split("postgres://h/db?pgbouncer=true"),
            ("postgres://h/db".into(), None)
        );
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
