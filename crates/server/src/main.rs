//! The server's process. See `serve` for how it stops.

use std::process::ExitCode;

use brightboost_server::app::App;
use brightboost_server::config::Config;
use brightboost_server::db::{self, Db};
use brightboost_server::js::{STACK, slice_utf16};
use brightboost_server::serve;
use brightboost_server::services::slack;

const SHORT_SHA: usize = 7;

#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() -> ExitCode {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_stack_size(STACK)
        .build();
    let ended = runtime
        .map_err(|e| format!("no threads: {e}"))
        .and_then(|runtime| runtime.block_on(run()));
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

async fn run() -> Result<bool, String> {
    let config = Config::from_env()?;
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
