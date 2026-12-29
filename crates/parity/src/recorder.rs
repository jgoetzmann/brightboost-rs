//! The outside world of one server: a mail server and an HTTP endpoint for Slack and PostHog that
//! keep what they receive instead of passing it on.
use std::sync::{
    Arc, LazyLock, Mutex, PoisonError,
    atomic::{AtomicU8, AtomicUsize, Ordering},
};

use base64::{Engine as _, prelude::BASE64_STANDARD};
use regex::{Captures, Regex};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    task::JoinHandle,
};

use crate::{
    Result,
    canon::Canon,
    http::{header, read_framed, read_head},
};

pub const SLACK_PATH: &str = "/slack";

#[derive(Debug, Clone)]
pub enum Sent {
    Mail {
        envelope: Vec<String>,
        data: String,
    },
    Slack {
        content_type: String,
        body: String,
    },
    /// One analytics event, already taken out of its batch.
    Event(serde_json::Value),
    Other {
        target: String,
        body: String,
    },
}

/// What a planted-difference run makes the recorder lose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lose {
    Nothing,
    Mail,
    Slack,
    Events,
}

/// How a service outside the server behaves. The text is what a scenario calls it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Trouble {
    No,
    /// Closes every connection at once.
    Refuse,
    /// Answers that it will not: 550 to a mail, 500 to a request.
    Reject,
    /// Takes the connection and says nothing.
    Stall,
}

const TROUBLES: [(&str, Trouble); 4] = [
    ("ok", Trouble::No),
    ("refuse", Trouble::Refuse),
    ("reject", Trouble::Reject),
    ("stall", Trouble::Stall),
];
/// What a recorder stands for, in the order of its `troubles`.
const SERVICES: [&str; 3] = ["mail", "slack", "analytics"];
const MAIL: usize = 0;
const SLACK: usize = 1;
const ANALYTICS: usize = 2;

/// The trouble of each service, by its place in `TROUBLES`, and how often it was called.
type Troubles = Arc<[(AtomicU8, AtomicUsize); SERVICES.len()]>;

/// What meets one call.
fn trouble(all: &Troubles, service: usize) -> Trouble {
    let (how, calls) = &all[service];
    let how = how.load(Ordering::SeqCst);
    calls.fetch_add(1, Ordering::SeqCst);
    TROUBLES[usize::from(how)].1
}

fn place(all: &[&str], what: &str) -> Result<usize> {
    let found = all.iter().position(|name| *name == what);
    Ok(found.ok_or_else(|| format!("{what} is none of {all:?}"))?)
}

pub struct Recorder {
    pub smtp_port: u16,
    pub http_port: u16,
    troubles: Troubles,
    log: Arc<Mutex<Vec<Sent>>>,
    tasks: [JoinHandle<()>; 2],
}

impl Recorder {
    pub fn start(smtp: TcpListener, http: TcpListener, lose: Lose) -> Result<Self> {
        let log = Arc::new(Mutex::new(Vec::new()));
        let ports = (smtp.local_addr()?.port(), http.local_addr()?.port());
        let troubles = Troubles::default();
        let push = {
            let log = log.clone();
            move |sent: Sent| {
                let lost = match sent {
                    Sent::Mail { .. } => lose == Lose::Mail,
                    Sent::Slack { .. } => lose == Lose::Slack,
                    Sent::Event(_) => lose == Lose::Events,
                    Sent::Other { .. } => false,
                };
                if !lost {
                    log.lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push(sent);
                }
            }
        };
        let mail = push.clone();
        let (for_mail, for_http) = (troubles.clone(), troubles.clone());
        let tasks = [
            tokio::spawn(async move {
                while let Ok((stream, _)) = smtp.accept().await {
                    let (push, troubles) = (mail.clone(), for_mail.clone());
                    tokio::spawn(async move {
                        let _ = smtp_session(stream, &troubles, &push).await;
                    });
                }
            }),
            tokio::spawn(async move {
                while let Ok((stream, _)) = http.accept().await {
                    let (push, troubles) = (push.clone(), for_http.clone());
                    tokio::spawn(async move {
                        let _ = http_session(stream, &troubles, &push).await;
                    });
                }
            }),
        ];
        Ok(Self {
            smtp_port: ports.0,
            http_port: ports.1,
            troubles,
            log,
            tasks,
        })
    }

    /// Makes `mail`, `slack` or `analytics` behave as `ok`, `refuse`, `reject` or `stall`.
    pub fn set(&self, service: &str, how: &str) -> Result<()> {
        let how = place(&TROUBLES.map(|(name, _)| name), how)?;
        let (now, _) = &self.troubles[place(&SERVICES, service)?];
        now.store(u8::try_from(how)?, Ordering::SeqCst);
        Ok(())
    }

    /// How often a service was called, whatever came of it.
    pub fn calls(&self, service: &str) -> Result<usize> {
        let (_, calls) = &self.troubles[place(&SERVICES, service)?];
        Ok(calls.load(Ordering::SeqCst))
    }

    pub fn len(&self) -> usize {
        self.log
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn take(&self) -> Vec<Sent> {
        std::mem::take(&mut *self.log.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        for t in &self.tasks {
            t.abort();
        }
    }
}

async fn smtp_session(
    stream: TcpStream,
    troubles: &Troubles,
    push: &(impl Fn(Sent) + Sync),
) -> Result<()> {
    let mut stream = BufReader::new(stream);
    let reject = match trouble(troubles, MAIL) {
        Trouble::Refuse => return Ok(()),
        // Until the server hangs up.
        Trouble::Stall => return Ok(stream.read_line(&mut String::new()).await.map(|_| ())?),
        Trouble::Reject => true,
        Trouble::No => false,
    };
    let mut envelope = Vec::new();
    stream.write_all(b"220 recorder\r\n").await?;
    loop {
        let mut line = String::new();
        if stream.read_line(&mut line).await? == 0 {
            return Ok(());
        }
        let line = line.trim_end();
        let verb = line.split([' ', ':']).next().unwrap_or("").to_uppercase();
        let answer: &[u8] = match verb.as_str() {
            "EHLO" => b"250-recorder\r\n250-8BITMIME\r\n250-SMTPUTF8\r\n250 AUTH PLAIN LOGIN\r\n",
            "AUTH" if line.to_uppercase().starts_with("AUTH LOGIN") => {
                for prompt in ["VXNlcm5hbWU6", "UGFzc3dvcmQ6"] {
                    stream
                        .write_all(format!("334 {prompt}\r\n").as_bytes())
                        .await?;
                    stream.read_line(&mut String::new()).await?;
                }
                b"235 ok\r\n"
            }
            "AUTH" => b"235 ok\r\n",
            "RCPT" if reject => b"550 no such mailbox\r\n",
            "MAIL" | "RCPT" => {
                envelope.push(line.to_owned());
                b"250 ok\r\n"
            }
            "DATA" => {
                stream.write_all(b"354 go\r\n").await?;
                let mut data = String::new();
                loop {
                    let mut part = String::new();
                    if stream.read_line(&mut part).await? == 0 || part == ".\r\n" {
                        break;
                    }
                    data.push_str(part.strip_prefix('.').unwrap_or(&part));
                }
                push(Sent::Mail {
                    envelope: std::mem::take(&mut envelope),
                    data,
                });
                b"250 ok\r\n"
            }
            "QUIT" => {
                stream.write_all(b"221 bye\r\n").await?;
                return Ok(());
            }
            _ => b"250 ok\r\n",
        };
        stream.write_all(answer).await?;
    }
}

async fn http_session(
    stream: TcpStream,
    troubles: &Troubles,
    push: &(impl Fn(Sent) + Sync),
) -> Result<()> {
    use std::io::Read as _;
    let mut stream = BufReader::new(stream);
    loop {
        if stream.fill_buf().await?.is_empty() {
            return Ok(());
        }
        let (start, headers) = read_head(&mut stream).await?;
        let mut body = read_framed(&mut stream, &headers)
            .await?
            .unwrap_or_default();
        if body.starts_with(&[0x1f, 0x8b]) {
            let mut plain = Vec::new();
            flate2::read::GzDecoder::new(&body[..]).read_to_end(&mut plain)?;
            body = plain;
        }
        let body = String::from_utf8_lossy(&body).into_owned();
        let target = start.split(' ').nth(1).unwrap_or("").to_owned();
        let service = if target == SLACK_PATH {
            SLACK
        } else {
            ANALYTICS
        };
        match trouble(troubles, service) {
            Trouble::No => {}
            Trouble::Refuse => return Ok(()),
            Trouble::Reject => {
                stream
                    .write_all(b"HTTP/1.1 500 No\r\nContent-Length: 0\r\n\r\n")
                    .await?;
                continue;
            }
            Trouble::Stall => {
                stream.fill_buf().await?;
                return Ok(());
            }
        }
        if target == SLACK_PATH {
            push(Sent::Slack {
                content_type: header(&headers, "content-type").unwrap_or("").to_owned(),
                body,
            });
        } else if let Some(batch) = serde_json::from_str::<serde_json::Value>(&body)
            .ok()
            .and_then(|v| v.get("batch").and_then(|b| b.as_array().cloned()))
        {
            batch.into_iter().for_each(|e| push(Sent::Event(e)));
        } else {
            push(Sent::Other { target, body });
        }
        stream
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{}",
            )
            .await?;
    }
}

static SOFT_BREAK_OR_BYTE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("(?:=\r?\n)|(?:=([0-9A-F]{2}))").expect("a constant pattern"));
static ENCODED_WORDS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"=\?(?i:utf-8)\?([BbQq])\?([^?]*)\?=").expect("a constant pattern")
});

/// White space between two encoded words only separates them.
static BETWEEN_WORDS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\?=\s+=\?").expect("a constant pattern"));

fn quoted_printable(text: &str) -> String {
    let mut out = Vec::new();
    let mut last = 0;
    for c in SOFT_BREAK_OR_BYTE.captures_iter(text) {
        let Some(all) = c.get(0) else { continue };
        out.extend_from_slice(&text.as_bytes()[last..all.start()]);
        if let Some(byte) = c
            .get(1)
            .and_then(|h| u8::from_str_radix(h.as_str(), 16).ok())
        {
            out.push(byte);
        }
        last = all.end();
    }
    out.extend_from_slice(&text.as_bytes()[last..]);
    String::from_utf8_lossy(&out).into_owned()
}

fn encoded_words(text: &str) -> String {
    ENCODED_WORDS
        .replace_all(&BETWEEN_WORDS.replace_all(text, "?==?"), |c: &Captures| {
            if c[1].eq_ignore_ascii_case("b") {
                BASE64_STANDARD
                    .decode(&c[2])
                    .map(|b| String::from_utf8_lossy(&b).into_owned())
                    .unwrap_or_else(|_| c[0].to_owned())
            } else {
                quoted_printable(&c[2].replace('_', " "))
            }
        })
        .into_owned()
}

/// Headers that identify the message or the library and not its content. Each is checked for
/// presence, and `Date` is a clock value the mail library writes to the second.
const MAIL_IDENTITY: [&str; 2] = ["message-id", "date"];

/// The mail a person would read: decoded headers and body. How a library wraps lines and which
/// transfer encoding it picks are not compared.
fn mail(envelope: &[String], data: &str) -> String {
    let (head, body) = data.split_once("\r\n\r\n").unwrap_or((data, ""));
    let head = head.replace("\r\n ", " ").replace("\r\n\t", " ");
    let mut encoding = String::new();
    let mut lines: Vec<String> = head
        .split("\r\n")
        .filter_map(|l| {
            let (name, value) = l.split_once(':')?;
            let name = name.to_lowercase();
            if name == "content-transfer-encoding" {
                encoding = value.trim().to_lowercase();
                return None;
            }
            Some(if MAIL_IDENTITY.contains(&name.as_str()) {
                format!("{name}: <present>")
            } else {
                format!("{name}: {}", encoded_words(value.trim()))
            })
        })
        .collect();
    lines.sort();
    let body = match encoding.as_str() {
        "quoted-printable" => quoted_printable(body),
        "base64" => BASE64_STANDARD
            .decode(body.replace("\r\n", ""))
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_else(|_| body.to_owned()),
        _ => body.to_owned(),
    };
    let envelope: Vec<_> = envelope
        .iter()
        .map(|l| l.split('>').next().unwrap_or(l).to_owned() + ">")
        .collect();
    format!(
        "mail {}\n{}\n\n{}",
        envelope.join(" "),
        lines.join("\n"),
        body.replace("\r\n", "\n").trim_end()
    )
}

/// Properties PostHog's Node library adds about itself.
const LIBRARY_PROPERTIES: [&str; 5] = [
    "$lib",
    "$lib_version",
    "$geoip_disable",
    "$is_server",
    "$process_person_profile",
];

impl Sent {
    /// The text two servers must agree on.
    pub fn render(&self, canon: &mut Canon) -> String {
        match self {
            Self::Mail { envelope, data } => canon.text(&mail(envelope, data)),
            Self::Slack { content_type, body } => {
                format!("slack ({content_type}) {}", canon.text(body))
            }
            Self::Other { target, body } => format!("http {target} {}", canon.text(body)),
            Self::Event(event) => {
                let mut properties = event["properties"].clone();
                if let Some(p) = properties.as_object_mut() {
                    p.retain(|k, _| !LIBRARY_PROPERTIES.contains(&k.as_str()));
                }
                canon.text(&format!(
                    "posthog {} {} {properties} at {}",
                    event["event"], event["distinct_id"], event["timestamp"]
                ))
            }
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Self::Mail { .. } => "mail",
            Self::Slack { .. } => "slack",
            Self::Event(_) => "posthog",
            Self::Other { .. } => "http",
        }
    }

    /// The readable text of a mail, for scenarios that take a link out of it.
    pub fn plain(&self) -> Option<String> {
        match self {
            Self::Mail { envelope, data } => Some(mail(envelope, data)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mail_is_decoded() {
        let text = mail(
            &[
                "MAIL FROM:<a@b.c>".into(),
                "RCPT TO:<d@e.f> NOTIFY=NEVER".into(),
            ],
            "Subject: =?UTF-8?Q?Bright_=E2=80=94_Re?=\r\n =?UTF-8?Q?set?= =?UTF-8?B?IG5vdw==?= x\r\nTo: d@e.f\r\nDate: x\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\n<a href=3D\"x\">caf=C3=A9 lo=\r\nng</a>\r\n",
        );
        assert_eq!(
            text,
            "mail MAIL FROM:<a@b.c> RCPT TO:<d@e.f>\ndate: <present>\nsubject: Bright — Reset now x\nto: d@e.f\n\n<a href=\"x\">café long</a>"
        );
    }
}
