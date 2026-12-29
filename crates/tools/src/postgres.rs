//! The Postgres of a command, and the migrated, seeded database every other one is cloned from.
use std::path::Path;

use brightboost_parity::{
    Result,
    ledger::{blob_hash, blob_hash_of},
    postgres::Cluster,
    world::Postgres,
};
use brightboost_server::{
    jobs::{seed::seed, target},
    release::{Mode, release},
};
use sqlx::Connection as _;

use crate::{args::Args, root};

/// `--pg`, `BB_PG_URL`, or a Postgres started for this command.
pub fn ensure(args: &Args) -> Result<(Postgres, Option<Cluster>)> {
    brightboost_parity::postgres::ensure(&args.or_env("pg", "BB_PG_URL", ""))
}

/// `--template`, `BB_TEMPLATE`, or one built here from the migrations and the seed. Its name holds
/// their hash, so a change to either makes a new one.
pub async fn template(args: &Args, pg: &Postgres, prefix: &str) -> Result<String> {
    let given = args.or_env("template", "BB_TEMPLATE", "");
    if !given.is_empty() {
        return Ok(given);
    }
    let name = format!("{prefix}bb_template_{}_test", version(&root()?)?);
    let mut db = sqlx::PgConnection::connect(&pg.url("postgres")).await?;
    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM pg_database WHERE datname = $1)")
            .bind(&name)
            .fetch_one(&mut db)
            .await?;
    db.close().await?;
    if exists {
        return Ok(name);
    }
    eprintln!("building the database template {name} from the migrations and the seed");
    let building = format!("{prefix}bb_building_{}_test", std::process::id());
    pg.admin(&format!(r#"CREATE DATABASE "{building}""#))
        .await?;
    let filled = fill(&pg.url(&building)).await;
    if let Err(e) = filled {
        pg.admin(&format!(r#"DROP DATABASE "{building}" WITH (FORCE)"#))
            .await?;
        return Err(e);
    }
    pg.admin(&format!(
        r#"ALTER DATABASE "{building}" RENAME TO "{name}""#
    ))
    .await?;
    Ok(name)
}

/// What a deploy does to an empty database.
async fn fill(url: &str) -> Result<()> {
    release(url, Mode::Apply).await?;
    let settings = target::Settings {
        database_url: Some(url.to_owned()),
        ..target::Settings::default()
    };
    seed(&settings, |_| ()).await.map_err(|e| e.reason)?;
    Ok(())
}

/// Long enough that two versions do not meet, short enough for a database name.
const VERSION_LENGTH: usize = 12;
/// What decides the rows of the template.
const MADE_FROM: [&str; 3] = ["migrations", "seed", "crates/server/src/jobs/seed"];

fn version(root: &Path) -> Result<String> {
    let mut files = Vec::new();
    for folder in MADE_FROM {
        let folder = root.join(folder);
        for entry in std::fs::read_dir(&folder).map_err(|e| format!("{}: {e}", folder.display()))? {
            let path = entry?.path();
            let kind = path.extension().and_then(|e| e.to_str());
            if matches!(kind, Some("sql" | "json" | "rs")) {
                files.push(path);
            }
        }
    }
    files.sort();
    let listing: String = files
        .iter()
        .map(|f| {
            Ok(format!(
                "{} {}\n",
                f.strip_prefix(root)?.display(),
                blob_hash(f)?
            ))
        })
        .collect::<Result<_>>()?;
    Ok(blob_hash_of(listing.as_bytes())[..VERSION_LENGTH].to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_changed_seed_or_migration_makes_another_template() {
        let dir = std::env::temp_dir().join(format!("template-version-{}", std::process::id()));
        for folder in MADE_FROM {
            std::fs::create_dir_all(dir.join(folder)).unwrap();
        }
        let mut seen = std::collections::BTreeSet::from([version(&dir).unwrap()]);
        for file in [
            "migrations/1.sql",
            "seed/a.json",
            "crates/server/src/jobs/seed/mod.rs",
        ] {
            for text in ["one", "two"] {
                std::fs::write(dir.join(file), text).unwrap();
                assert!(seen.insert(version(&dir).unwrap()), "{file}: {text}");
            }
        }
        assert!(!seen.insert(version(&dir).unwrap()), "it is the same twice");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
