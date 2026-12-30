//! Differences put in on purpose. Each one must be reported, or the harness proves nothing.
use tokio::{
    io::{AsyncWriteExt as _, BufReader},
    net::{TcpListener, TcpStream},
    task::JoinHandle,
};

use crate::{
    Result,
    compare::etag,
    http::{Client, Request, Response, encode_response, read_framed, read_head},
    recorder::Lose,
};

/// Changes an answer on its way from the right server.
pub type Rewrite = fn(&mut Response) -> Result<()>;

#[derive(Clone, Copy)]
pub enum How {
    Answer(Rewrite),
    /// Changes the answers of the left server, then those of the right one.
    Answers(Rewrite, Rewrite),
    /// Runs on the right database after each request, before the rows are compared.
    Rows(&'static str),
    Lose(Lose),
    /// A piece of SQL that reaches the right Postgres as another.
    Statement(&'static str, &'static str),
    /// Mail, Slack and analytics keep working for the right server when the scenario breaks them.
    NoTrouble,
}

pub struct Plant {
    pub name: &'static str,
    /// The scenario it is planted in, which is identical without it.
    pub scenario: &'static str,
    pub how: How,
    /// What the report must name, all of it and nothing else.
    pub found_as: &'static [&'static str],
}

/// Reads one user: ids, numbers, times, nulls, under the compression threshold.
const PROFILE: &str = "planted/a small answer";
/// Lists classes: several ids in one answer.
const LIST: &str = "planted/a list";
const LARGE: &str = "planted/a large answer";
/// Inserts one row and sends one mail.
const RESET: &str = "planted/a password reset";
/// Creates a user and answers with a token.
const SIGNUP: &str = "planted/a signup";
const NO_MAIL: &str = "planted/a password reset without mail";
/// Both requests wait for a lock on the avatar, and the second starts from what the first left.
const QUEUE: &str = "planted/two finishes that wait for one avatar";
/// Nobody reads the answer, so only the rows can tell.
const GONE: &str = "planted/a finish whose tab is closed";
/// Every read of a teacher, once the session has ended.
const ENDED: &str = "ended sessions/teacher";
/// Rust refuses it, and the case says so. Both servers are Node here, so each plant plays Rust.
const DECLARED: &str = "planted/a body in UTF-16";
/// Node answers one of the two with an error, and ours does not.
const DECLARED_RACE: &str = "pathways_play/at once: one challenge solved twice";
/// Only what is true afterwards is checked.
const RACE: &str = "planted/two finishes in any order";

pub const PLANTS: &[Plant] = &[
    Plant {
        name: "changed status",
        scenario: PROFILE,
        how: How::Answer(|r| {
            r.status = 201;
            Ok(())
        }),
        found_as: &["status"],
    },
    Plant {
        name: "one header missing",
        scenario: PROFILE,
        how: How::Answer(|r| {
            r.headers
                .retain(|(n, _)| !n.eq_ignore_ascii_case("x-frame-options"));
            Ok(())
        }),
        found_as: &["header x-frame-options"],
    },
    Plant {
        name: "rate limit counted twice",
        scenario: PROFILE,
        how: How::Answer(|r| {
            for (n, v) in &mut r.headers {
                if n.eq_ignore_ascii_case("ratelimit-remaining") {
                    *v = (v.parse::<u32>()? - 1).to_string();
                }
            }
            Ok(())
        }),
        found_as: &["header ratelimit-remaining"],
    },
    Plant {
        name: "wrong etag",
        scenario: PROFILE,
        how: How::Answer(|r| {
            for (n, v) in &mut r.headers {
                if n.eq_ignore_ascii_case("etag") {
                    *v = etag(b"another body");
                }
            }
            Ok(())
        }),
        found_as: &["header etag"],
    },
    Plant {
        name: "key order",
        scenario: PROFILE,
        how: How::Answer(|r| body(r, r#"("grade":4),("xp":140)"#, "$2,$1")),
        found_as: &["body"],
    },
    Plant {
        name: "1.0 for 1",
        scenario: PROFILE,
        how: How::Answer(|r| body(r, r#""xp":140\b"#, r#""xp":140.0"#)),
        found_as: &["body"],
    },
    Plant {
        name: "null for omitted",
        scenario: PROFILE,
        how: How::Answer(|r| body(r, r"\}$", r#","className":null}"#)),
        found_as: &["body"],
    },
    Plant {
        name: "omitted for null",
        scenario: PROFILE,
        how: How::Answer(|r| body(r, r#","[A-Za-z]+":null"#, "")),
        found_as: &["body"],
    },
    Plant {
        name: "one timestamp digit",
        scenario: PROFILE,
        how: How::Answer(|r| body(r, r"(T\d\d:\d\d:\d\d\.\d)(\d)(\dZ)", "${1}x$3")),
        found_as: &["body"],
    },
    Plant {
        name: "a byte after the body",
        scenario: PROFILE,
        how: How::Answer(|r| body(r, "$", "\n")),
        found_as: &["body"],
    },
    Plant {
        name: "swapped ids",
        scenario: LIST,
        how: How::Answer(|r| body(r, r#"(?s)("id":"[^"]*")(.*?)("id":"[^"]*")"#, "$3$2$1")),
        found_as: &["body"],
    },
    Plant {
        name: "missing gzip",
        scenario: LARGE,
        how: How::Answer(|r| {
            r.body = r.decoded()?;
            r.headers
                .retain(|(n, _)| !n.eq_ignore_ascii_case("content-encoding"));
            Ok(())
        }),
        found_as: &["header content-encoding"],
    },
    Plant {
        name: "a missing row",
        scenario: RESET,
        how: How::Rows(
            r#"DELETE FROM "PasswordResetToken" WHERE "createdAt" > now() AT TIME ZONE 'UTC' - interval '5 seconds'"#,
        ),
        found_as: &["rows"],
    },
    Plant {
        name: "an extra row",
        scenario: RESET,
        how: How::Rows(
            r#"INSERT INTO "PasswordResetToken" (id, token, "userId", "expiresAt")
               SELECT 'planted', 'planted', id, now() FROM "User" WHERE id = 'student-123'"#,
        ),
        found_as: &["rows"],
    },
    Plant {
        name: "one changed column",
        scenario: RESET,
        how: How::Rows(
            r#"UPDATE "PasswordResetToken" SET "expiresAt" = "expiresAt" + interval '1 hour' WHERE "createdAt" > now() AT TIME ZONE 'UTC' - interval '5 seconds'"#,
        ),
        found_as: &["rows"],
    },
    Plant {
        name: "a changed row nobody asked about",
        scenario: PROFILE,
        how: How::Rows(r#"UPDATE "User" SET xp = xp + 1 WHERE id = 'student-123'"#),
        found_as: &["rows"],
    },
    Plant {
        name: "a JSON null where nothing was stored",
        scenario: PROFILE,
        how: How::Rows(
            r#"UPDATE "PathwayEnrollment" SET "trackBoundaries" = 'null' WHERE "trackBoundaries" IS NULL"#,
        ),
        found_as: &["rows"],
    },
    Plant {
        name: "missing mail",
        scenario: RESET,
        how: How::Lose(Lose::Mail),
        found_as: &["mail"],
    },
    Plant {
        name: "missing Slack message",
        scenario: RESET,
        how: How::Lose(Lose::Slack),
        found_as: &["slack"],
    },
    Plant {
        name: "missing analytics event",
        scenario: SIGNUP,
        how: How::Lose(Lose::Events),
        found_as: &["posthog"],
    },
    Plant {
        name: "a token with a bad signature",
        scenario: SIGNUP,
        how: How::Answer(|r| body(r, r#"(eyJ[^".]*\.[^".]*\.)[^"]{4}"#, "${1}AAAA")),
        found_as: &["body"],
    },
    Plant {
        name: "a new time with two decimals",
        scenario: SIGNUP,
        how: How::Answer(|r| body(r, r#"("createdAt":"[^"]*)\dZ"#, "${1}Z")),
        found_as: &["body"],
    },
    Plant {
        name: "a new time from before the request",
        scenario: SIGNUP,
        how: How::Answer(|r| body(r, r#""createdAt":"\d{4}"#, r#""createdAt":"2025"#)),
        found_as: &["body"],
    },
    Plant {
        name: "mail that arrives while the mail server is down",
        scenario: NO_MAIL,
        how: How::NoTrouble,
        found_as: &["mail"],
    },
    Plant {
        name: "a row read without its lock",
        scenario: QUEUE,
        how: How::Statement("FOR UPDATE", "          "),
        found_as: &["body", "rows"],
    },
    Plant {
        name: "a save undone because its client hung up",
        scenario: GONE,
        how: How::Statement("COMMIT", "ABORT "),
        found_as: &["rows"],
    },
    Plant {
        name: "a session that outlives its end",
        scenario: ENDED,
        how: How::Statement(r#""sessionVersion" = $"#, r#""sessionVersion">= $"#),
        found_as: &["status", "body", "header"],
    },
    Plant {
        name: "a reward given twice, whoever wins",
        scenario: RACE,
        how: How::Rows(r#"UPDATE "Avatar" SET xp = xp + 50 WHERE "studentId" = 'px-lonely'"#),
        found_as: &["holds"],
    },
    Plant {
        name: "a declared difference that is gone",
        scenario: DECLARED,
        how: How::Answer(|_| Ok(())),
        found_as: &["no longer differs: body", "no longer differs: status"],
    },
    Plant {
        name: "a declared difference with another answer of ours",
        scenario: DECLARED,
        how: How::Answer(|r| {
            r.status = 415;
            body(r, "$", " ")
        }),
        found_as: &["not as declared on the right: body"],
    },
    Plant {
        name: "a declared difference with another answer of Node's",
        scenario: DECLARED,
        how: How::Answers(|r| body(r, "$", " "), refuse_encoding),
        found_as: &["not as declared on the left: body"],
    },
    Plant {
        name: "a declared difference of a race that is gone",
        scenario: DECLARED_RACE,
        how: How::Answer(|_| Ok(())),
        found_as: &["expected statuses", "not as declared on the right"],
    },
    Plant {
        name: "a header beside a declared difference",
        scenario: DECLARED,
        how: How::Answer(|r| {
            refuse_encoding(r)?;
            r.headers
                .retain(|(n, _)| !n.eq_ignore_ascii_case("x-frame-options"));
            Ok(())
        }),
        found_as: &["header x-frame-options"],
    },
];

/// Turns Node's answer in [`DECLARED`] into ours.
fn refuse_encoding(response: &mut Response) -> Result<()> {
    response.status = 415;
    body(
        response,
        "(?s)^.*$",
        r#"{"error":"unsupported charset \"UTF-16\""}"#,
    )
}

/// Replaces the first match in the body and keeps the headers that describe the body right, so
/// that only the body differs.
fn body(response: &mut Response, pattern: &str, with: &str) -> Result<()> {
    if response.header("content-encoding").is_some() {
        return Err("plant this in an answer that is not compressed".into());
    }
    let old = String::from_utf8(response.body.clone())?;
    let new = regex::Regex::new(pattern)?.replace(&old, with).into_owned();
    if new == old {
        return Err(format!("nothing in the answer matches {pattern}: {old}").into());
    }
    response.body = new.into_bytes();
    let length = response.body.len().to_string();
    let tag = etag(&response.body);
    for (n, v) in &mut response.headers {
        if n.eq_ignore_ascii_case("content-length") {
            v.clone_from(&length);
        } else if n.eq_ignore_ascii_case("etag") {
            v.clone_from(&tag);
        }
    }
    Ok(())
}

/// Forwards to `server` and rewrites every answer.
pub struct Rewriter {
    pub address: String,
    task: JoinHandle<()>,
}

impl Rewriter {
    pub fn start(listener: TcpListener, server: String, rewrite: Rewrite) -> Result<Self> {
        let address = listener.local_addr()?.to_string();
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let server = server.clone();
                tokio::spawn(async move {
                    if let Err(e) = forward(stream, &server, rewrite).await {
                        eprintln!("the planting proxy: {e}");
                    }
                });
            }
        });
        Ok(Self { address, task })
    }
}

impl Drop for Rewriter {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn forward(stream: TcpStream, server: &str, rewrite: Rewrite) -> Result<()> {
    let mut stream = BufReader::new(stream);
    let mut client = Client::new(server);
    // An error here is the client closing its connection.
    while let Ok((start, headers)) = read_head(&mut stream).await {
        let mut parts = start.split(' ');
        let (method, target) = (
            parts.next().unwrap_or_default().to_owned(),
            parts.next().unwrap_or_default().to_owned(),
        );
        let body = read_framed(&mut stream, &headers).await?;
        let request = Request {
            method,
            target,
            headers,
            body,
        };
        let mut response = client.send(&request).await?;
        rewrite(&mut response)?;
        stream
            .get_mut()
            .write_all(&encode_response(&response, request.method == "HEAD"))
            .await?;
    }
    Ok(())
}
