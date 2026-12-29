//! What a deploy does before it serves: brings the database up to date, then proves that its
//! schema is the one every query was checked against. All of it happens, or nothing.

use std::fmt::Write as _;
use std::sync::LazyLock;

use aws_lc_rs::digest::{SHA256, digest};
use sqlx::migrate::{Migrate as _, Migration, Migrator};
use sqlx::{Connection as _, PgConnection};

use crate::db;
use crate::schema::Schema;

/// The released files never change: each database keeps their checksums.
static MIGRATIONS: LazyLock<Migrator> = LazyLock::new(|| {
    let mut migrations = sqlx::migrate!("../../migrations");
    // The lock below covers more than the migrations.
    migrations.set_locking(false);
    // An older release may run on a newer database: the schema only gains.
    migrations.set_ignore_missing(true);
    migrations
});
const LEDGER: &str = "_sqlx_migrations";
/// Any number no other program locks here. Two instances that start together take turns.
const LOCK: i64 = 0x6272_6967_6874;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Brings the database up to date.
    Apply,
    /// Does the same, says what came of it, and takes everything back.
    Check,
}

/// What it did, a line each. An error holds every reason and its fix, and has changed nothing.
pub async fn release(url: &str, mode: Mode) -> Result<Vec<String>, String> {
    let mut db = db::connect(url).await?;
    let mut tx = db.begin().await.map_err(failed)?;
    let said = up_to_date(&mut tx).await?;
    match mode {
        Mode::Apply => tx.commit().await.map_err(failed)?,
        Mode::Check => tx.rollback().await.map_err(failed)?,
    }
    Ok(said)
}

/// The listing in `migrations/schema.txt`, from the database at `url`.
pub async fn listing(url: &str) -> Result<String, String> {
    let mut db = db::connect(url).await?;
    let mut tx = db.begin().await.map_err(failed)?;
    settle(&mut tx).await?;
    let live = Schema::read(&mut tx).await.map_err(failed)?;
    Ok(live.render())
}

fn failed(e: impl std::fmt::Display) -> String {
    format!("the database failed: {e}")
}

/// Settings and the lock of this transaction.
async fn settle(tx: &mut PgConnection) -> Result<(), String> {
    sqlx::query!("SELECT pg_advisory_xact_lock($1)::text", LOCK)
        .fetch_one(&mut *tx)
        .await
        .map_err(failed)?;
    sqlx::query!("SET LOCAL search_path TO public")
        .execute(&mut *tx)
        .await
        .map_err(failed)?;
    // While a migration waits for a table, everyone else waits behind it. Better to give up, and
    // let the deploy be tried again, than to stand in the way of a class.
    sqlx::query!("SET LOCAL lock_timeout TO '10s'")
        .execute(&mut *tx)
        .await
        .map_err(failed)?;
    Ok(())
}

async fn up_to_date(tx: &mut PgConnection) -> Result<Vec<String>, String> {
    settle(tx).await?;
    let mut said = Vec::new();
    let found = adopt(tx, &mut said).await?;
    let before = applied(tx).await?;
    MIGRATIONS.run(&mut *tx).await.map_err(|e| {
        let mut why = e.to_string();
        // sqlx names the migration and leaves the reason to its source.
        let mut source = std::error::Error::source(&e);
        while let Some(e) = source {
            let _ = write!(why, ": {e}");
            source = e.source();
        }
        format!("a migration failed, and nothing was changed: {why}")
    })?;
    for migration in MIGRATIONS.iter().filter(|m| !before.contains(&m.version)) {
        if found.prisma {
            tell_prisma(tx, migration).await?;
        }
        said.push(format!("ran migration {}", name(migration)));
    }
    let newer = before.iter().filter(|v| !MIGRATIONS.version_exists(**v));
    let newer = newer.count() + found.unknown;
    if newer > 0 {
        said.push(format!("{newer} migrations are of a newer release"));
    }
    let live = Schema::read(tx).await.map_err(failed)?;
    let drift = Schema::expected().compare(&live, newer > 0);
    if !drift.problems.is_empty() {
        return Err(format!(
            "the schema is not the one this release needs, and nothing was changed:\n  {}",
            drift.problems.join("\n  ")
        ));
    }
    said.extend(drift.notes);
    said.push("the schema is the one this release needs".to_owned());
    Ok(said)
}

async fn applied(tx: &mut PgConnection) -> Result<Vec<i64>, String> {
    let applied = tx.list_applied_migrations(LEDGER).await.map_err(failed)?;
    Ok(applied.into_iter().map(|m| m.version).collect())
}

/// As Prisma names it, and the file in `migrations/`.
fn name(migration: &Migration) -> String {
    let words = migration.description.replace(' ', "_");
    format!("{}_{words}", migration.version)
}

/// Records what is already there: what Prisma's ledger says, on every start, because Node may have
/// been back in between; or everything, where the tables have no ledger at all.
async fn adopt(tx: &mut PgConnection, said: &mut Vec<String>) -> Result<Found, String> {
    let there = sqlx::query!(
        r#"SELECT to_regclass('_sqlx_migrations') IS NOT NULL AS "ours!",
                  to_regclass('_prisma_migrations') IS NOT NULL AS "prisma!",
                  to_regclass('"User"') IS NOT NULL AS "filled!""#
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(failed)?;
    tx.ensure_migrations_table(LEDGER).await.map_err(failed)?;
    let known = applied(tx).await?;
    let finished = if there.prisma {
        Some(prisma(tx, said).await?)
    } else {
        None
    };
    for migration in MIGRATIONS.iter().filter(|m| !known.contains(&m.version)) {
        let done = match &finished {
            Some(finished) => finished.iter().any(|done| *done == name(migration)),
            None => there.filled && !there.ours,
        };
        if done {
            tx.skip(LEDGER, migration).await.map_err(failed)?;
            said.push(format!("migration {} was already here", name(migration)));
        }
    }
    if finished.is_none() && there.filled && !there.ours {
        said.push(
            "there was no list of migrations: those that change rows, not tables, were not checked"
                .to_owned(),
        );
    }
    let ours: Vec<String> = MIGRATIONS.iter().map(name).collect();
    let unknown = finished
        .iter()
        .flatten()
        .filter(|done| !ours.contains(done));
    Ok(Found {
        prisma: there.prisma,
        unknown: unknown.count(),
    })
}

/// Prisma's ledger, before this release.
struct Found {
    prisma: bool,
    /// How many of its migrations this release does not have.
    unknown: usize,
}

/// Lets Node come back: it would run again what is not in its own ledger, and fail to start.
async fn tell_prisma(tx: &mut PgConnection, migration: &Migration) -> Result<(), String> {
    // Not `query!`, as below.
    sqlx::query(
        "INSERT INTO _prisma_migrations (id, checksum, finished_at, migration_name, applied_steps_count)
         VALUES (gen_random_uuid()::text, $1, now(), $2, 1)",
    )
    .bind(sha256(migration.sql.as_str()))
    .bind(name(migration))
    .execute(tx)
    .await
    .map_err(failed)?;
    Ok(())
}

/// The migrations Prisma finished.
async fn prisma(tx: &mut PgConnection, said: &mut Vec<String>) -> Result<Vec<String>, String> {
    // Not `query!`: a database that Prisma never saw has no such table to check it against.
    let rows: Vec<(String, String, bool)> = sqlx::query_as(
        "SELECT migration_name, checksum, finished_at IS NOT NULL
         FROM _prisma_migrations WHERE rolled_back_at IS NULL ORDER BY migration_name",
    )
    .fetch_all(tx)
    .await
    .map_err(failed)?;
    let mut finished = Vec::new();
    for (named, checksum, done) in rows {
        if !done {
            return Err(format!(
                "Prisma began migration {named} and never finished it. Fix: repair the schema, then \
                 `npx prisma migrate resolve --applied {named}`, or `--rolled-back {named}` to run it again."
            ));
        }
        let ours = MIGRATIONS.iter().find(|m| name(m) == named);
        if ours.is_some_and(|ours| sha256(ours.sql.as_str()) != checksum) {
            said.push(format!("Prisma ran another version of {named}"));
        }
        finished.push(named);
    }
    Ok(finished)
}

fn sha256(text: &str) -> String {
    let hash = digest(&SHA256, text.as_bytes());
    hash.as_ref().iter().fold(String::new(), |mut hex, byte| {
        let _ = write!(hex, "{byte:02x}");
        hex
    })
}
