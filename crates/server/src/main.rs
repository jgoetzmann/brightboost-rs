//! The server's process. See `release` for what a deploy does first, and `serve` for how it stops.

use std::path::Path;
use std::process::ExitCode;

use brightboost_server::app::App;
use brightboost_server::config::Config;
use brightboost_server::db::{self, Db};
use brightboost_server::http::files;
use brightboost_server::js::{STACK, slice_utf16};
use brightboost_server::release::{Mode, release};
use brightboost_server::serve;
use brightboost_server::services::slack;

const USAGE: &str = "\
brightboost-server                   serve
brightboost-server release           bring the database up to date, then serve
brightboost-server release --check   say what that would do, and change nothing
brightboost-server pack              compress the built client in dist/, once, for every player";
const SHORT_SHA: usize = 7;

#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() -> ExitCode {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_stack_size(STACK)
        .build();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let ended = runtime
        .map_err(|e| format!("no threads: {e}"))
        .and_then(|runtime| runtime.block_on(run(&args)));
    match ended {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => {
            eprintln!("[server] shutdown deadline exceeded");
            ExitCode::FAILURE
        }
        Err(message) => {
            eprintln!("[server] {message}");
            ExitCode::FAILURE
        }
    }
}

async fn run(args: &[&str]) -> Result<bool, String> {
    if args == ["pack"] {
        println!("[pack] {}", files::pack(Path::new(files::FOLDER))?);
        return Ok(true);
    }
    let config = Config::from_env()?;
    let first = match args {
        [] => None,
        ["release"] => Some(Mode::Apply),
        ["release", "--check"] => Some(Mode::Check),
        _ => return Err(format!("unknown arguments\n{USAGE}")),
    };
    if let Some(mode) = first {
        for line in release(&config.direct_url, mode).await? {
            println!("[release] {line}");
        }
        if mode == Mode::Check {
            return Ok(true);
        }
    }
    let port = config.port;
    let pool = Db::new(&config.database_url, db::WAIT).map_err(|e| format!("DATABASE_URL: {e}"))?;
    let app = App::new(config, pool)?;
    let listener = serve::bind(port)
        .await
        .map_err(|e| format!("port {port}: {e}"))?;
    println!("Server running on port {port}");
    let commit = app.config.commit.as_deref();
    let commit = commit.map_or("unknown".into(), |sha| slice_utf16(sha, SHORT_SHA));
    slack::notify(
        &app,
        "#deployments",
        format!("🚀 Bright Boost deployed successfully — commit {commit}"),
    );
    serve::run(app, listener).await.map_err(|e| e.to_string())
}
