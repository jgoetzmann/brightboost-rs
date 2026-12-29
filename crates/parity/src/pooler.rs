//! A connection pooler in transaction mode, as strict as one can be: when a transaction ends, the
//! connection forgets everything its client left there, as if the next statement went to another
//! one. A real pooler does that now and then only; this one does it every time.
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{
        TcpListener, TcpStream,
        tcp::{OwnedReadHalf, OwnedWriteHalf},
    },
    task::JoinHandle,
};

use crate::Result;

/// The first message of a client that would like TLS, and the answer that there is none.
const WANTS_TLS: [u8; 8] = [0, 0, 0, 8, 4, 210, 22, 47];
const NO_TLS: &[u8] = b"N";
/// Drops named statements, settings, temporary tables and session locks. Coming as a simple
/// query, it drops the statement without a name too.
const FORGET: &[u8] = b"Q\0\0\0\x10DISCARD ALL\0";

pub struct Pooler {
    pub port: u16,
    task: JoinHandle<()>,
}

impl Pooler {
    pub fn start(listener: TcpListener, upstream: String) -> Result<Self> {
        let port = listener.local_addr()?.port();
        let task = tokio::spawn(async move {
            while let Ok((client, _)) = listener.accept().await {
                let upstream = upstream.clone();
                tokio::spawn(async move {
                    // A connection that ends is not an error of the pooler.
                    let _ = serve(client, &upstream).await;
                });
            }
        });
        Ok(Self { port, task })
    }
}

impl Drop for Pooler {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// What one side sends, cut into messages.
struct Messages {
    from: OwnedReadHalf,
    held: Vec<u8>,
    /// Every message but a client's first has a byte for its kind before its length.
    kinds: bool,
}

impl Messages {
    /// The next messages, all that are there. None are left when the side has hung up. Giving up
    /// waiting loses nothing.
    async fn next(&mut self) -> Result<Vec<Vec<u8>>> {
        loop {
            let mut whole = Vec::new();
            while let Some(message) = self.cut() {
                whole.push(message);
            }
            if !whole.is_empty() || self.from.read_buf(&mut self.held).await? == 0 {
                return Ok(whole);
            }
        }
    }

    fn cut(&mut self) -> Option<Vec<u8>> {
        let skip = usize::from(self.kinds);
        let length = self.held.get(skip..skip + 4)?;
        let length = length.iter().fold(0, |n, b| n << 8 | usize::from(*b));
        if self.held.len() < skip + length {
            return None;
        }
        let message: Vec<u8> = self.held.drain(..skip + length).collect();
        self.kinds |= message != WANTS_TLS;
        Some(message)
    }
}

async fn serve(client: TcpStream, upstream: &str) -> Result<()> {
    let server = TcpStream::connect(upstream).await?;
    client.set_nodelay(true)?;
    server.set_nodelay(true)?;
    let ((from_client, mut to_client), (from_server, mut to_server)) =
        (client.into_split(), server.into_split());
    let side = |from, kinds| Messages {
        from,
        held: Vec::new(),
        kinds,
    };
    let (mut client, mut server) = (side(from_client, false), side(from_server, true));
    // How many more times the server will say that it is ready.
    let mut busy = 0_usize;
    loop {
        tokio::select! {
            sent = client.next() => {
                let sent = sent?;
                if sent.is_empty() {
                    return Ok(());
                }
                let mut out = Vec::new();
                for message in sent {
                    if message == WANTS_TLS {
                        to_client.write_all(NO_TLS).await?;
                        continue;
                    }
                    busy += usize::from(matches!(message[0], b'S' | b'Q'));
                    out.extend(message);
                }
                to_server.write_all(&out).await?;
            }
            said = server.next() => {
                let said = said?;
                if said.is_empty() {
                    return Ok(());
                }
                let mut out = Vec::new();
                for message in said {
                    if message[0] == b'Z' {
                        busy = busy.saturating_sub(1);
                        if busy == 0 && message.last() == Some(&b'I') {
                            forget(&mut server, &mut to_server).await?;
                        }
                    }
                    out.extend(message);
                }
                to_client.write_all(&out).await?;
            }
        }
    }
}

async fn forget(server: &mut Messages, to_server: &mut OwnedWriteHalf) -> Result<()> {
    to_server.write_all(FORGET).await?;
    loop {
        let said = server.next().await?;
        if said.is_empty() || said.iter().any(|m| m[0] == b'E') {
            return Err("the connection could not be reset".into());
        }
        if said.iter().any(|m| m[0] == b'Z') {
            return Ok(());
        }
    }
}
