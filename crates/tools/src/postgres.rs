//! The Postgres of a command, and the migrated, seeded database every other one is cloned from.
use std::{path::Path, process::Command};

use brightboost_parity::{
    Result,
    ledger::{blob_hash, node_binary},
    postgres::{Cluster, run},
    world::Postgres,
};
use sqlx::Connection as _;

use crate::args::Args;

/// `--pg`, `BB_PG_URL`, or a Postgres started for this command.
pub fn ensure(args: &Args) -> Result<(Postgres, Option<Cluster>)> {
    brightboost_parity::postgres::ensure(&args.or_env("pg", "BB_PG_URL", ""))
}

/// `--template`, `BB_TEMPLATE`, or one built here from the migrations and the seed. Its name holds
/// their hash, so a change to either makes a new one.
pub async fn template(
    args: &Args,
    pg: &Postgres,
    prefix: &str,
    node_root: &Path,
) -> Result<String> {
    let given = args.or_env("template", "BB_TEMPLATE", "");
    if !given.is_empty() {
        return Ok(given);
    }
    let name = format!(
        "{prefix}bb_template_{}_test",
        seed_version(&node_root.join("prisma"))?
    );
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
    let filled = fill(&pg.url(&building), node_root);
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

fn fill(url: &str, node_root: &Path) -> Result<()> {
    let node = node_binary()?;
    let scripts: [&[&str]; 2] = [
        &[
            "node_modules/prisma/build/index.js",
            "migrate",
            "deploy",
            "--schema",
            "prisma/schema.prisma",
        ],
        &["prisma/seed.cjs"],
    ];
    for script in scripts {
        run(Command::new(&node)
            .args(script)
            .current_dir(node_root)
            .envs([
                ("DATABASE_URL", url),
                ("DIRECT_URL", url),
                ("CHECKPOINT_DISABLE", "1"),
            ]))?;
    }
    Ok(())
}

/// Long enough that two versions do not meet, short enough for a database name.
const VERSION_LENGTH: usize = 12;

fn seed_version(prisma: &Path) -> Result<String> {
    let mut files = Vec::new();
    let mut folders = vec![prisma.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).map_err(|e| format!("{}: {e}", folder.display()))? {
            let path = entry?.path();
            let kind = path.extension().and_then(|e| e.to_str());
            if path.is_dir() && !path.ends_with("__tests__") {
                folders.push(path);
            } else if matches!(kind, Some("sql" | "cjs" | "prisma")) {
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
                f.strip_prefix(prisma)?.display(),
                blob_hash(f)?
            ))
        })
        .collect::<Result<_>>()?;
    Ok(brightboost_parity::ledger::blob_hash_of(listing.as_bytes())[..VERSION_LENGTH].to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_changed_seed_or_migration_makes_another_template() {
        let dir = std::env::temp_dir().join(format!("seed-version-{}", std::process::id()));
        let migration = dir.join("migrations/1/migration.sql");
        std::fs::create_dir_all(migration.parent().unwrap()).unwrap();
        std::fs::write(&migration, "SELECT 1;").unwrap();
        std::fs::write(dir.join("seed.cjs"), "seed()").unwrap();
        let first = seed_version(&dir).unwrap();
        assert_eq!(seed_version(&dir).unwrap(), first);
        std::fs::write(&migration, "SELECT 2;").unwrap();
        let second = seed_version(&dir).unwrap();
        std::fs::write(dir.join("seed.cjs"), "seed(2)").unwrap();
        let third = seed_version(&dir).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(first != second && second != third);
    }
}
