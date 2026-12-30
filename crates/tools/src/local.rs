//! `cargo bright local`: the server on this machine, with nothing real behind it.
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use brightboost_parity::{
    Result,
    recorder::{Lose, Recorder, Sent},
    server::production,
    world::{self, new_secret},
};
use tokio::{
    net::{TcpListener, TcpStream},
    process::{Child, Command},
    signal::unix::{SignalKind, signal},
};

use crate::{args::Args, parity::runtime, postgres, root};

pub const OPTIONS: &[&str] = &[
    "port", "reset", "fixtures", "rust-bin", "pg", "template", "prefix",
];

/// Where the client's development server looks for the API.
const PORT: &str = "3000";
/// The client's own address.
const CLIENT: &str = "http://localhost:5173";
const START_LIMIT: Duration = Duration::from_secs(30);
const STOP_LIMIT: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(100);

struct Server(Child);

impl Server {
    async fn start(
        mut command: Command,
        settings: &BTreeMap<String, String>,
        logs: &Path,
    ) -> Result<Self> {
        let log = logs.join("server.log");
        let file = std::fs::File::create(&log)?;
        let mut child = command
            .envs(settings)
            .stdin(Stdio::null())
            .stdout(file.try_clone()?)
            .stderr(file)
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| format!("the server: {e}"))?;
        let port: u16 = settings["PORT"].parse()?;
        let started = tokio::time::Instant::now();
        while TcpStream::connect(("127.0.0.1", port)).await.is_err() {
            let over = child.try_wait()?.is_some() || started.elapsed() > START_LIMIT;
            if over {
                return Err(format!("the server did not start; see {}", log.display()).into());
            }
            tokio::time::sleep(POLL).await;
        }
        println!("server   http://localhost:{port}   log {}", log.display());
        Ok(Self(child))
    }

    async fn stop(mut self) -> Result<()> {
        if let Some(pid) = self.0.id() {
            Command::new("kill")
                .args(["-TERM", &pid.to_string()])
                .status()
                .await?;
        }
        if tokio::time::timeout(STOP_LIMIT, self.0.wait())
            .await
            .is_err()
        {
            println!("the server does not stop; killing it");
            self.0.kill().await?;
        }
        Ok(())
    }
}

/// The database to use: kept from the last time, unless `--reset` or `--fixtures` asks for a new one.
async fn database(
    pg: &world::Postgres,
    template: &str,
    prefix: &str,
    args: &Args,
) -> Result<String> {
    let fixtures = args.has("fixtures");
    let name = format!(
        "{prefix}bb_local{}_test",
        if fixtures { "_fixtures" } else { "" }
    );
    if fixtures || args.has("reset") {
        pg.admin(&format!(r#"DROP DATABASE IF EXISTS "{name}" WITH (FORCE)"#))
            .await?;
    }
    let made = pg
        .admin(&format!(
            r#"CREATE DATABASE "{name}" TEMPLATE "{template}""#
        ))
        .await;
    match made {
        Ok(()) => {
            println!("database {name}, new from {template}");
            if fixtures {
                world::load_fixtures(&pg.url(&name), &root()?, None).await?;
            }
        }
        Err(e) if e.to_string().contains("already exists") => {
            println!("database {name}, kept from the last time (--reset makes a new one)");
        }
        Err(e) => return Err(e),
    }
    Ok(name)
}

fn show(sent: &Sent) -> String {
    match sent {
        Sent::Slack { body, .. } => format!("slack {body}"),
        Sent::Event(event) => format!("posthog {event}"),
        Sent::Other { target, body } => format!("http {target} {body}"),
        Sent::Mail { .. } => sent.plain().unwrap_or_default(),
    }
}

async fn serve(args: &Args, pg: &world::Postgres, binary: &Path) -> Result<()> {
    let prefix = args.or_env("prefix", "BB_DB_PREFIX", "");
    let template = postgres::template(args, pg, &prefix).await?;
    let database = database(pg, &template, &prefix, args).await?;
    let any = || TcpListener::bind(("127.0.0.1", 0));
    let recorder = Recorder::start(any().await?, any().await?, Lose::Nothing)?;
    let port: u16 = args.get("port").unwrap_or(PORT).parse()?;
    let logs = root()?.join("target/local");
    std::fs::create_dir_all(&logs)?;

    let url = pg.url(&database);
    let mut settings = production((port, recorder.smtp_port, recorder.http_port), url.clone());
    // With the fixtures the corpus is the client: it signs tokens and knows the origins.
    if !args.has("fixtures") {
        settings.insert("FRONTEND_URL".into(), CLIENT.into());
        settings.insert("FRONTEND_ORIGINS".into(), CLIENT.into());
        settings.insert("SESSION_SECRET".into(), new_secret()?);
    }

    println!("postgres {url}");
    let mut server = Server::start(Command::new(binary), &settings, &logs).await?;
    println!("mail, Slack and analytics are shown here and go nowhere; Ctrl-C stops everything\n");

    let mut terminate = signal(SignalKind::terminate())?;
    let mut ended = None;
    while ended.is_none() {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => break,
            _ = terminate.recv() => break,
            () = tokio::time::sleep(POLL) => {}
        }
        for sent in recorder.take() {
            println!("{}\n", show(&sent));
        }
        if let Some(status) = server.0.try_wait()? {
            ended = Some(format!("the server ended by itself ({status})"));
        }
    }
    server.stop().await?;
    for sent in recorder.take() {
        println!("{}\n", show(&sent));
    }
    ended.map_or(Ok(()), |why| Err(why.into()))
}

/// `--rust-bin`, or what the sources are now: a development build, which the next edit rebuilds fast.
pub fn binary(args: &Args) -> Result<PathBuf> {
    let given = args.or_env("rust-bin", "BB_RUST_BIN", "");
    if !given.is_empty() {
        return Ok(given.into());
    }
    let out = std::process::Command::new("cargo")
        .args(["build", "--package", "brightboost-server"])
        .args(["--message-format", "json-render-diagnostics"])
        .current_dir(root()?)
        // Queries are checked against `.sqlx`, not against whatever `DATABASE_URL` names.
        .env("SQLX_OFFLINE", "true")
        .stderr(Stdio::inherit())
        .output()?;
    let built = String::from_utf8(out.stdout)?;
    let program = built
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .find_map(|said| Some(said["executable"].as_str()?.into()));
    program.ok_or_else(|| "the server does not compile".into())
}

pub fn local(args: &Args) -> Result<bool> {
    let binary = binary(args)?;
    let (pg, _cluster) = postgres::ensure(args)?;
    runtime()?.block_on(serve(args, &pg, &binary))?;
    Ok(true)
}
