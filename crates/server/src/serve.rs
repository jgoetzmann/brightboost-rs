//! The listener, and a stop that lets requests in flight finish.

use std::convert::Infallible;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::server::graceful::GracefulShutdown;
use tokio::net::TcpListener;
use tokio::signal::unix::{SignalKind, signal};

use crate::app::{App, handle};

/// Node closes a connection that takes longer to send its headers.
const HEADER_TIMEOUT: Duration = Duration::from_secs(60);
/// Pause after a failed accept (out of file descriptors) before the next.
const ACCEPT_RETRY: Duration = Duration::from_millis(50);

/// Listens on IPv6 with IPv4 mapped into it, as Node does, or on IPv4 alone
/// where the host has no IPv6.
pub async fn bind(port: u16) -> std::io::Result<TcpListener> {
    match TcpListener::bind(SocketAddr::from((Ipv6Addr::UNSPECIFIED, port))).await {
        Ok(listener) => Ok(listener),
        Err(_) => TcpListener::bind(SocketAddr::from((Ipv4Addr::UNSPECIFIED, port))).await,
    }
}

/// Serves until SIGTERM or SIGINT. `true` when everything in flight finished
/// inside the grace period.
pub async fn run(app: Arc<App>, listener: TcpListener) -> std::io::Result<bool> {
    let mut terminate = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    let connections = GracefulShutdown::new();
    let mut server = http1::Builder::new();
    server
        .timer(TokioTimer::new())
        .header_read_timeout(HEADER_TIMEOUT)
        // A tab that is closed does not undo the save it asked for: what is begun comes to its end,
        // as on Node. Without this the request is dropped where it stands once its client is gone.
        .half_close(true);
    loop {
        let accepted = tokio::select! {
            accepted = listener.accept() => accepted,
            _ = terminate.recv() => break,
            _ = interrupt.recv() => break,
        };
        let Ok((stream, peer)) = accepted else {
            tokio::time::sleep(ACCEPT_RETRY).await;
            continue;
        };
        let _ = stream.set_nodelay(true);
        let app = app.clone();
        let service = service_fn(move |request: hyper::Request<hyper::body::Incoming>| {
            let app = app.clone();
            async move { Ok::<_, Infallible>(handle(app, peer.ip(), request.map(Body::new)).await) }
        });
        let connection = connections.watch(server.serve_connection(TokioIo::new(stream), service));
        tokio::spawn(async move {
            // A client that hangs up mid-request is not this server's error.
            let _ = connection.await;
        });
    }
    drop(listener);
    eprintln!("[server] draining active requests");
    let grace = Duration::from_millis(app.config.grace_ms);
    // Events are queued by requests, so they go out once the last one has finished.
    let stop = async {
        connections.shutdown().await;
        app.analytics.flush().await;
        app.db.close().await;
    };
    // At the deadline the process ends, which cuts what is still open. Postgres then undoes what was
    // not committed.
    Ok(tokio::time::timeout(grace, stop).await.is_ok())
}
