//! Sits between a server and Postgres. It counts the statements a request takes, which needs no
//! server configuration and works for any client, and it can stall or refuse the database.
use std::sync::{
    Arc, Mutex, PoisonError,
    atomic::{AtomicU8, Ordering},
};

use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::Notify,
    task::JoinHandle,
};

use crate::Result;

const FORWARD: u8 = 0;
const STALL: u8 = 1;
const REFUSE: u8 = 2;

#[derive(Default)]
struct Shared {
    mode: AtomicU8,
    changed: Notify,
    statements: Mutex<Vec<String>>,
    rewrite: Option<Rewrite>,
}

/// What a piece of SQL becomes on its way. Both have the same length, so the frame around them stays
/// right.
pub type Rewrite = (&'static str, &'static str);

pub struct PgProxy {
    pub port: u16,
    shared: Arc<Shared>,
    task: JoinHandle<()>,
}

impl PgProxy {
    pub fn start(
        listener: TcpListener,
        upstream: String,
        rewrite: Option<Rewrite>,
    ) -> Result<Self> {
        if rewrite.is_some_and(|(from, to)| from.len() != to.len()) {
            return Err("a rewritten statement must keep its length".into());
        }
        let port = listener.local_addr()?.port();
        let shared = Arc::new(Shared {
            rewrite,
            ..Shared::default()
        });
        let state = shared.clone();
        let task = tokio::spawn(async move {
            while let Ok((client, _)) = listener.accept().await {
                let (state, upstream) = (state.clone(), upstream.clone());
                tokio::spawn(async move {
                    // A connection that ends is not an error of the proxy.
                    let _ = serve(client, &upstream, &state).await;
                });
            }
        });
        Ok(Self { port, shared, task })
    }

    /// `ok`, `stall` (bytes wait) or `refuse` (connections drop).
    pub fn set(&self, mode: &str) -> Result<()> {
        let mode = match mode {
            "ok" => FORWARD,
            "stall" => STALL,
            "refuse" => REFUSE,
            other => return Err(format!("unknown database mode {other:?}").into()),
        };
        self.shared.mode.store(mode, Ordering::SeqCst);
        self.shared.changed.notify_waiters();
        Ok(())
    }

    /// The statements executed since the last call.
    pub fn take(&self) -> Vec<String> {
        std::mem::take(
            &mut *self
                .shared
                .statements
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        )
    }
}

impl Drop for PgProxy {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn serve(client: TcpStream, upstream: &str, state: &Shared) -> Result<()> {
    if state.mode.load(Ordering::SeqCst) == REFUSE {
        return Ok(());
    }
    client.set_nodelay(true)?;
    let server = TcpStream::connect(upstream).await?;
    server.set_nodelay(true)?;
    let (mut from_client, mut to_client) = client.into_split();
    let (mut from_server, mut to_server) = server.into_split();
    let up = async {
        let mut frames = Frames::default();
        let mut buffer = vec![0; 16 * 1024];
        loop {
            let n = from_client.read(&mut buffer).await?;
            if n == 0 {
                return to_server.shutdown().await;
            }
            if let Some((from, to)) = state.rewrite {
                // Prisma prepares a statement in one packet, so none is cut in half here.
                let (from, to) = (from.as_bytes(), to.as_bytes());
                for at in 0..(n + 1).saturating_sub(from.len()) {
                    if buffer[at..n].starts_with(from) {
                        buffer[at..at + from.len()].copy_from_slice(to);
                    }
                }
            }
            let executed = frames.feed(&buffer[..n]);
            if !executed.is_empty() {
                state
                    .statements
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .extend(executed);
            }
            while state.mode.load(Ordering::SeqCst) == STALL {
                let wake = state.changed.notified();
                if state.mode.load(Ordering::SeqCst) == STALL {
                    wake.await;
                }
            }
            to_server.write_all(&buffer[..n]).await?;
        }
    };
    let down = async {
        tokio::io::copy(&mut from_server, &mut to_client)
            .await
            .map(|_| ())
    };
    let refused = async {
        loop {
            let wake = state.changed.notified();
            if state.mode.load(Ordering::SeqCst) == REFUSE {
                break;
            }
            wake.await;
        }
    };
    tokio::select! {
        r = up => r?,
        r = down => r?,
        () = refused => {}
    }
    Ok(())
}

/// Reads the client half of the Postgres protocol far enough to see what is executed.
///
/// A statement counts from its first preparation. One that cannot be prepared, because its table is
/// gone, is never executed on a connection that has not run it before, but it is on one that has. So
/// a count of executions would depend on the connection the pool happened to give.
#[derive(Default)]
struct Frames {
    started: bool,
    pending: Vec<u8>,
    /// Prepared and counted, and not executed yet.
    fresh: std::collections::HashSet<Vec<u8>>,
    prepared: std::collections::HashMap<Vec<u8>, String>,
    /// The prepared statement behind each portal.
    bound: std::collections::HashMap<Vec<u8>, Vec<u8>>,
}

impl Frames {
    fn feed(&mut self, bytes: &[u8]) -> Vec<String> {
        self.pending.extend_from_slice(bytes);
        let mut executed = Vec::new();
        loop {
            // The first message has no type byte.
            let skip = usize::from(self.started);
            let Some(length) = self.pending.get(skip..skip + 4) else {
                break;
            };
            let length = length.iter().fold(0, |n, b| n << 8 | usize::from(*b));
            if self.pending.len() < skip + length {
                break;
            }
            let message: Vec<u8> = self.pending.drain(..skip + length).collect();
            if !self.started {
                self.started = true;
                continue;
            }
            let body = &message[5..];
            let mut strings = body.split(|b| *b == 0);
            let first = strings.next().unwrap_or_default().to_vec();
            let second = strings.next().unwrap_or_default().to_vec();
            match message[0] {
                b'P' => {
                    let text = String::from_utf8_lossy(&second).into_owned();
                    executed.push(text.clone());
                    self.fresh.insert(first.clone());
                    self.prepared.insert(first, text);
                }
                b'B' => {
                    self.bound.insert(first, second);
                }
                b'E' => {
                    let name = self.bound.get(&first).cloned().unwrap_or_default();
                    if !self.fresh.remove(&name) {
                        executed.push(self.prepared.get(&name).cloned().unwrap_or_default());
                    }
                }
                b'Q' => executed.push(String::from_utf8_lossy(&first).into_owned()),
                _ => {}
            }
        }
        executed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(kind: u8, body: &[u8]) -> Vec<u8> {
        let mut m = vec![kind];
        m.extend(u32::try_from(body.len() + 4).unwrap().to_be_bytes());
        m.extend(body);
        m
    }

    /// What a client sent, seen one byte at a time.
    fn seen(messages: &[Vec<u8>]) -> Vec<String> {
        let mut frames = Frames::default();
        [0, 0, 0, 8, 0, 3, 0, 0]
            .iter()
            .chain(messages.iter().flatten())
            .flat_map(|byte| frames.feed(&[*byte]))
            .collect()
    }

    #[test]
    fn every_execution_counts_once() {
        let (bind, execute) = (
            message(b'B', b"\0s1\0\0\0\0\0\0\0"),
            message(b'E', b"\0\0\0\0\0"),
        );
        let sent = [
            message(b'P', b"s1\0SELECT 1\0\0\0"),
            bind.clone(),
            execute.clone(),
            bind,
            execute,
            message(b'S', b""),
            message(b'Q', b"COMMIT\0"),
        ];
        assert_eq!(seen(&sent), ["SELECT 1", "SELECT 1", "COMMIT"]);
    }

    #[test]
    fn a_statement_that_cannot_be_prepared_counts_like_one_that_fails_later() {
        let prepare = message(b'P', b"s1\0INSERT\0\0\0");
        let sync = message(b'S', b"");
        // The table is gone before the connection knows the statement: there is nothing to execute.
        assert_eq!(seen(&[prepare.clone(), sync.clone()]), ["INSERT"]);
        // It was there the first time.
        let run = [
            message(b'B', b"\0s1\0\0\0\0\0\0\0"),
            message(b'E', b"\0\0\0\0\0"),
            sync,
        ]
        .concat();
        assert_eq!(seen(&[prepare, run.clone(), run]), ["INSERT", "INSERT"]);
    }
}
