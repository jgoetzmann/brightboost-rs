//! A Postgres to work on: the one named by `--pg`, or one of our own that lives as long as the
//! command. And the migrated, seeded database every other one is cloned from.
use std::{
    path::{Path, PathBuf},
    process::Command,
};

use brightboost_parity::{
    Result,
    ledger::{blob_hash, node_binary},
    world::Postgres,
};
use sqlx::Connection as _;

use crate::args::Args;

/// Enough for a full run: each of the paired servers opens a pool.
const CONNECTIONS: u16 = 400;
/// Nothing here has to survive a power cut.
const FAST: &str = "-c fsync=off -c synchronous_commit=off -c full_page_writes=off";
/// Where distributions put the server programs when they are not on the PATH.
const DEBIAN_BINARIES: &str = "/usr/lib/postgresql";

/// A Postgres this command started. It stops when dropped.
pub struct Cluster {
    programs: PathBuf,
    data: PathBuf,
}

impl Drop for Cluster {
    fn drop(&mut self) {
        let stopped = self.pg_ctl(&["stop", "-m", "fast"]);
        if let Err(e) = stopped {
            eprintln!("stopping Postgres in {}: {e}", self.data.display());
        }
    }
}

/// `--pg`, `BB_PG_URL`, or a Postgres started for this command.
pub fn ensure(args: &Args) -> Result<(Postgres, Option<Cluster>)> {
    let given = args.or_env("pg", "BB_PG_URL", "");
    if !given.is_empty() {
        return Ok((Postgres::parse(&given)?, None));
    }
    let programs = find_programs()?;
    let data = std::env::temp_dir().join("brightboost-postgres");
    let cluster = Cluster { programs, data };
    if !cluster.data.join("PG_VERSION").exists() {
        run(as_server_user(&cluster.programs.join("initdb"))
            .args([
                "-U",
                "postgres",
                "-A",
                "trust",
                "-E",
                "UTF8",
                "--locale=C.UTF-8",
                "-D",
            ])
            .arg(&cluster.data))?;
    }
    if cluster.pg_ctl(&["status"]).is_ok() {
        let port = running_port(&cluster.data)?;
        // Another command started it and will stop it.
        std::mem::forget(cluster);
        return Ok((Postgres::parse(&url(port))?, None));
    }
    let port = std::net::TcpListener::bind(("127.0.0.1", 0))?
        .local_addr()?
        .port();
    let options = format!(
        "-p {port} -c listen_addresses=127.0.0.1 -c unix_socket_directories='' \
         -c max_connections={CONNECTIONS} {FAST}"
    );
    let log = cluster.data.join("server.log");
    cluster.pg_ctl(&[
        "start",
        "-w",
        "-o",
        &options,
        "-l",
        &log.display().to_string(),
    ])?;
    eprintln!("Postgres is on port {port} until this command ends");
    Ok((Postgres::parse(&url(port))?, Some(cluster)))
}

fn url(port: u16) -> String {
    format!("postgresql://postgres@127.0.0.1:{port}")
}

impl Cluster {
    fn pg_ctl(&self, args: &[&str]) -> Result<()> {
        run(as_server_user(&self.programs.join("pg_ctl"))
            .arg("-D")
            .arg(&self.data)
            .args(args))
    }
}

/// The server refuses to run as root, which is what a container often is.
fn as_server_user(program: &Path) -> Command {
    let root = std::fs::metadata("/proc/self").is_ok_and(|m| {
        use std::os::unix::fs::MetadataExt as _;
        m.uid() == 0
    });
    if root {
        let mut command = Command::new("runuser");
        command
            .args(["-u", "postgres", "--"])
            .arg(program)
            .current_dir("/");
        return command;
    }
    Command::new(program)
}

/// The fourth line of the file a running server keeps.
fn running_port(data: &Path) -> Result<u16> {
    let out = as_server_user(Path::new("cat"))
        .arg(data.join("postmaster.pid"))
        .output()?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    Ok(text
        .lines()
        .nth(3)
        .ok_or("Postgres does not say which port it uses")?
        .parse()?)
}

fn find_programs() -> Result<PathBuf> {
    let on_path = std::env::var_os("PATH")
        .iter()
        .flat_map(std::env::split_paths)
        .find(|d| d.join("initdb").exists());
    let newest = || {
        let mut all: Vec<PathBuf> = std::fs::read_dir(DEBIAN_BINARIES)
            .ok()?
            .filter_map(|e| Some(e.ok()?.path().join("bin")))
            .filter(|d| d.join("initdb").exists())
            .collect();
        all.sort();
        all.pop()
    };
    on_path.or_else(newest).ok_or_else(|| {
        "no Postgres programs found: install Postgres, or start one and pass --pg postgresql://user:password@host:port"
            .into()
    })
}

fn run(command: &mut Command) -> Result<()> {
    let out = command
        .output()
        .map_err(|e| format!("{:?}: {e}", command.get_program()))?;
    if out.status.success() {
        return Ok(());
    }
    Err(format!(
        "{command:?} failed ({}):\n{}{}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
    .into())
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
