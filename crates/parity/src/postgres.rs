//! A Postgres of our own, for a command or a test that was given none.
use std::{
    path::{Path, PathBuf},
    process::Command,
};

use crate::{Result, world::Postgres};

/// Enough for a full run: each of the paired servers opens a pool.
const CONNECTIONS: u16 = 400;
/// Nothing here has to survive a power cut.
const FAST: &str = "-c fsync=off -c synchronous_commit=off -c full_page_writes=off";
/// Where distributions put the server programs when they are not on the PATH.
const DEBIAN_BINARIES: &str = "/usr/lib/postgresql";

/// A Postgres this process started. It stops when dropped.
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

/// The one at `given`, or one that runs until the cluster is dropped.
pub fn ensure(given: &str) -> Result<(Postgres, Option<Cluster>)> {
    if !given.is_empty() {
        return Ok((Postgres::parse(given)?, None));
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

/// Runs a program; what it printed is the error when it fails.
pub fn run(command: &mut Command) -> Result<()> {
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
