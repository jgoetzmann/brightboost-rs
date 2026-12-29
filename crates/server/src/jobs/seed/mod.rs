//! The seed: the curriculum, and the demo accounts with their classes. `seed/` holds what is
//! written, and its README what each word there means; here is how.
//!
//! Everything is one transaction. A seed that fails has changed nothing.

use sqlx::{Connection as _, PgConnection};

use super::ids;
use super::target::{COULD_NOT_RUN, REFUSED, Refusal, Settings, describe};
use crate::db::{Date, connect};
use crate::http::reply::Stop;

mod curriculum;
mod demo;

/// Any number no other program locks here. Two seeds that start together take turns.
const LOCK: i64 = 0x7365_6564;

/// The tables a wipe empties, those that refer to others first. `Course`, `Enrollment` and all of
/// Pathways are left out on purpose (#797): a class keeps its rows, and stops the wipe.
const WIPED: [&str; 13] = [
    "MatchTurn",
    "Match",
    "Progress",
    "Avatar",
    "UnlockedAbility",
    "Ability",
    "Activity",
    "Lesson",
    "Unit",
    "UserBadge",
    "Badge",
    "Module",
    "User",
];

/// What makes a seed end early.
#[derive(Debug)]
enum Broken {
    Said(String),
    Database(sqlx::Error),
}

impl From<sqlx::Error> for Broken {
    fn from(error: sqlx::Error) -> Self {
        Self::Database(error)
    }
}

impl From<Stop> for Broken {
    fn from(stop: Stop) -> Self {
        Self::Said(format!("{stop:?}"))
    }
}

/// Seeds the database the settings name, if they allow it, and tells `say` what it does.
pub async fn seed(settings: &Settings, mut say: impl FnMut(&str)) -> Result<(), Refusal> {
    let (url, why) = settings.gate().inspect_err(|_| {
        if let Some((host, name)) = settings.database_url.as_deref().and_then(describe) {
            say(&format!("target host={host} database={name}"));
        }
    })?;
    say(&format!("may write: {why}"));
    let (wipe, why) = settings.wipe();
    let does = if wipe { "yes" } else { "no" };
    say(&format!("empties its tables first: {does}, {why}"));
    let failed = |reason| Refusal {
        code: REFUSED,
        reason,
    };
    let mut db = connect(url).await.map_err(|reason| Refusal {
        code: COULD_NOT_RUN,
        reason,
    })?;
    let hashes = demo::Hashes::start();
    let written = write(&mut db, wipe, hashes).await;
    for line in written.map_err(|broken| match broken {
        Broken::Said(reason) => failed(format!("{reason}. Nothing was changed.")),
        Broken::Database(e) => failed(format!("the seed failed: {e}. Nothing was changed.")),
    })? {
        say(&line);
    }
    Ok(())
}

async fn write(
    db: &mut PgConnection,
    wipe: bool,
    hashes: demo::Hashes,
) -> Result<Vec<String>, Broken> {
    let now = Date::now();
    let mut said = Vec::new();
    let mut tx = db.begin().await?;
    sqlx::query!("SELECT pg_advisory_xact_lock($1)::text", LOCK)
        .fetch_one(&mut *tx)
        .await?;
    if wipe {
        empty(&mut tx).await?;
        said.push(format!("emptied {}", WIPED.join(", ")));
    }
    said.push(curriculum::abilities(&mut tx).await?);
    let people = demo::people(&mut tx, now, hashes).await?;
    let courses = demo::courses(&mut tx, now, &people).await?;
    said.push(curriculum::modules(&mut tx, demo::teacher(&people)?).await?);
    curriculum::retire(&mut tx).await?;
    said.push(curriculum::families(&mut tx).await?);
    said.push(demo::classwork(&mut tx, now, &people, &courses).await?);
    said.push(demo::pathways(&mut tx, now, &people).await?);
    curriculum::catalog(&mut tx).await?;
    tx.commit().await?;
    Ok(said)
}

async fn empty(tx: &mut PgConnection) -> Result<(), Broken> {
    for table in WIPED {
        let emptied = sqlx::raw_sql(sqlx::AssertSqlSafe(format!(r#"DELETE FROM "{table}""#)))
            .execute(&mut *tx)
            .await;
        if let Err(e) = emptied {
            let referred = e
                .as_database_error()
                .is_some_and(|e| e.is_foreign_key_violation());
            let fix = if referred {
                ". A row the wipe never touches needs one of its rows, most often a class its teacher. Seed \
                 without a wipe (SEED_RESET=false), or make a new database"
            } else {
                ""
            };
            return Err(Broken::Said(format!(
                "the wipe failed at {table}: {e}{fix}"
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wipe_leaves_classes_and_pathways_alone() {
        for kept in ["Course", "Enrollment", "PathwayCohort", "Creation"] {
            assert!(!WIPED.contains(&kept), "{kept}");
        }
        let place = |name| WIPED.iter().position(|t| *t == name).unwrap();
        // The lock order of every finish, so that a wipe and a finish cannot wait for each other.
        assert!(place("Progress") < place("Avatar") && place("Avatar") < place("UnlockedAbility"));
        assert_eq!(place("User"), WIPED.len() - 1);
    }
}
