//! What a handler answers with, before the pipeline adds headers and encodes it.

use std::marker::PhantomData;
use std::sync::Arc;

use axum::http::{HeaderName, HeaderValue, StatusCode, header};
use serde::Serialize;

use super::encode::{Opening, Stored, StoredAs};
use super::files::Sent;
use crate::js::{self, Js};

pub const JSON: &str = "application/json; charset=utf-8";
pub const HTML: &str = "text/html; charset=utf-8";

#[derive(Debug)]
pub enum Content {
    /// `res.end()`: no type, no ETag.
    Empty,
    /// `res.send(…)`: gets an ETag and may be compressed.
    Sent(HeaderValue, Vec<u8>),
    /// The same, for a body kept in memory with its ETag and compressed forms.
    Stored(Arc<Stored>),
    /// JSON that starts with an opening everybody gets, and is whole here.
    Opened(&'static Opening, Vec<u8>),
    /// A page of Express's own, with its title: no ETag, and its own content policy.
    Page(&'static str, String),
    /// A file of the client. Its headers come with it.
    File(Sent),
}

/// What a handler may say it answers with: anything. Only the tests ask for more, that `ts-rs` can
/// describe it, and so a type without a description does not pass `cargo test` (`crate::types`).
#[cfg(not(test))]
pub trait Typed {}
#[cfg(not(test))]
impl<T: ?Sized> Typed for T {}
#[cfg(test)]
pub trait Typed: ts_rs::TS {}
#[cfg(test)]
impl<T: ts_rs::TS + ?Sized> Typed for T {}

/// An answer. `T` is the value whose JSON a 2xx has, and `()` stands for no JSON. Nothing reads it
/// when the server runs: `src/types/api.ts` is made of it.
#[derive(Debug)]
pub struct Reply<T: ?Sized = ()> {
    pub status: StatusCode,
    /// Applied in order; `None` removes a header an earlier stage set.
    pub headers: Vec<(HeaderName, Option<HeaderValue>)>,
    pub content: Content,
    /// `fn(&T)`, so that an answer made of borrowed text also counts as one of `'static` text.
    says: PhantomData<fn(&T)>,
}

/// The type of an answer that is one of two.
#[derive(Debug)]
pub struct Either<A: ?Sized, B: ?Sized>(PhantomData<fn(&A, &B)>);

impl Reply {
    pub fn new(status: u16, content: Content) -> Self {
        Self {
            status: StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            headers: Vec::new(),
            content,
            says: PhantomData,
        }
    }

    /// `res.status(status).json(value)`.
    pub fn json<V: Serialize + ?Sized>(status: u16, value: &V) -> Reply<V> {
        let body = js::stringify(value);
        // Only a refusal quotes a text that Postgres would not have stored.
        let refused = status >= StatusCode::BAD_REQUEST.as_u16();
        let body = if refused {
            js::spell_halves(body)
        } else {
            body
        };
        Self::json_bytes(status, body).saying()
    }

    /// JSON that is already text, spelled as `JSON.stringify` spells it.
    pub fn json_bytes(status: u16, body: Vec<u8>) -> Self {
        Self::new(status, Content::Sent(HeaderValue::from_static(JSON), body))
    }

    /// 200 with a body kept in memory.
    pub fn stored<V: ?Sized>(body: &StoredAs<V>) -> Reply<V> {
        Self::new(200, Content::Stored(body.stored().clone())).saying()
    }

    /// 200 with JSON whose start everybody gets. The caller says what both make together.
    pub fn opened<V: ?Sized>(
        start: &'static Opening,
        rest: &(impl Serialize + ?Sized),
    ) -> Reply<V> {
        let mut body = start.text.clone();
        body.extend_from_slice(&js::stringify(rest));
        body.push(b'}');
        Self::new(200, Content::Opened(start, body)).saying()
    }

    pub fn ok<V: Serialize + ?Sized>(value: &V) -> Reply<V> {
        Self::json(200, value)
    }

    /// `res.status(status).send(text)`, typed as HTML unless `kind` says otherwise.
    pub fn text(status: u16, kind: Option<&'static str>, body: impl Into<Vec<u8>>) -> Self {
        let kind = HeaderValue::from_static(kind.unwrap_or(HTML));
        Self::new(status, Content::Sent(kind, body.into()))
    }

    /// `res.sendStatus(status)`.
    pub fn status_text(status: u16) -> Self {
        let status = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        let text = status.canonical_reason().unwrap_or_default();
        Self::text(status.as_u16(), Some("text/plain; charset=utf-8"), text)
    }

    /// `res.status(status).end()`.
    pub fn empty(status: u16) -> Self {
        Self::new(status, Content::Empty)
    }

    /// Express's own "Cannot GET /path" page.
    pub fn not_found(method: &str, path: &str) -> Self {
        let message = format!("Cannot {method} {}", encode_url(path));
        Self::new(404, Content::Page("Error", escape_html(&message)))
    }

    /// serve-static's answer to a folder asked for without its last slash.
    pub fn redirect(target: &str) -> Self {
        let target = encode_url(target);
        let message = format!("Redirecting to {}", escape_html(&target));
        Self::new(301, Content::Page("Redirecting", message))
            .header(header::CONTENT_TYPE, "text/html; charset=UTF-8")
            .header(header::LOCATION, &target)
    }
}

impl<T: ?Sized> Reply<T> {
    /// The same answer under another type. Private: a handler's type is what it wrote.
    fn saying<U: ?Sized>(self) -> Reply<U> {
        Reply {
            status: self.status,
            headers: self.headers,
            content: self.content,
            says: PhantomData,
        }
    }

    /// For the pipeline, which only sends it.
    pub fn untyped(self) -> Reply {
        self.saying()
    }

    /// For a handler that has two answers: this is the first.
    pub fn first_of<U: ?Sized>(self) -> Reply<Either<T, U>> {
        self.saying()
    }

    /// For a handler that has two answers: this is the second.
    pub fn second_of<U: ?Sized>(self) -> Reply<Either<U, T>> {
        self.saying()
    }

    /// `res.status(status).json(value)` that turns the request down. It says nothing about what
    /// the handler answers otherwise.
    pub fn refusal(status: u16, value: &(impl Serialize + ?Sized)) -> Self {
        debug_assert!(status >= StatusCode::BAD_REQUEST.as_u16(), "not a refusal");
        Reply::json(status, value).saying()
    }

    /// `res.status(status).json({ error })`.
    pub fn error(status: u16, error: &str) -> Self {
        #[derive(Serialize)]
        struct Body<'a> {
            error: &'a str,
        }
        Self::refusal(status, &Body { error })
    }

    #[must_use]
    pub fn header(mut self, name: HeaderName, value: &str) -> Self {
        if let Ok(value) = HeaderValue::from_str(value) {
            self.headers.push((name, Some(value)));
        }
        self
    }

    /// `private, max-age=…` instead of the API's no-store headers.
    #[must_use]
    pub fn cached_for(self, seconds: u32) -> Self {
        self.header(
            header::CACHE_CONTROL,
            &format!("private, max-age={seconds}"),
        )
        .without(header::PRAGMA)
        .without(header::EXPIRES)
    }

    #[must_use]
    pub fn without(mut self, name: HeaderName) -> Self {
        self.headers.push((name, None));
        self
    }
}

/// Why a handler stopped early.
#[derive(Debug)]
pub enum Stop {
    Reply(Box<Reply>),
    /// Anything Node would have thrown: logged, and answered with a plain 500.
    Unexpected(String),
}

pub type Answer<T = ()> = Result<Reply<T>, Stop>;

impl From<Reply> for Stop {
    fn from(reply: Reply) -> Self {
        Self::Reply(Box::new(reply))
    }
}

impl From<sqlx::Error> for Stop {
    fn from(error: sqlx::Error) -> Self {
        Self::Unexpected(error.to_string())
    }
}

impl From<Stop> for Reply {
    fn from(stop: Stop) -> Self {
        match stop {
            Stop::Reply(reply) => *reply,
            Stop::Unexpected(message) => {
                eprintln!("Unhandled error: {message}");
                Self::error(500, "Internal server error")
            }
        }
    }
}

/// `catch (e) { console.error(…); res.status(500).json({ error }) }`.
pub trait OrFail<T> {
    fn or_fail(self, error: &str) -> Result<T, Stop>;
}

impl<T> OrFail<T> for Result<T, sqlx::Error> {
    fn or_fail(self, error: &str) -> Result<T, Stop> {
        self.map_err(|cause| {
            eprintln!("{error}: {cause}");
            Reply::error(500, error).into()
        })
    }
}

/// Stops with `{ error }`: `return res.status(status).json({ error })`.
pub fn refuse<T>(status: u16, error: &str) -> Result<T, Stop> {
    Err(Reply::error(status, error).into())
}

/// #872: a classroom session never sees a family's addresses, whichever
/// endpoint echoes the user row.
pub fn withhold_credentials(mut reply: Reply) -> Reply {
    let body: &[u8] = match &reply.content {
        Content::Sent(kind, body) if kind == JSON => body,
        Content::Stored(stored) if stored.kind == JSON => &stored.body,
        Content::Opened(_, body) => body,
        _ => return reply,
    };
    let named = ["\"email\"", "\"parentEmail\""];
    if named
        .iter()
        .any(|key| memchr::memmem::find(body, key.as_bytes()).is_some())
        && let Ok(text) = std::str::from_utf8(body)
        && let Ok(mut value) = js::parse(text)
    {
        withhold(&mut value);
        reply.content = Content::Sent(HeaderValue::from_static(JSON), js::stringify(&value));
    }
    reply
}

fn withhold(value: &mut Js) {
    match value {
        Js::Arr(items) => items.iter_mut().for_each(withhold),
        Js::Obj(map) => {
            for (key, value) in map.iter_mut() {
                if key == "email" || key == "parentEmail" {
                    *value = Js::Null;
                } else {
                    withhold(value);
                }
            }
        }
        _ => {}
    }
}

fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '"' => out.push_str("&quot;"),
            '&' => out.push_str("&amp;"),
            '\'' => out.push_str("&#39;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c => out.push(c),
        }
    }
    out
}

/// `encodeurl`: percent-encodes what a URL may not hold, and leaves valid
/// `%XX` alone.
fn encode_url(url: &str) -> String {
    let bytes = url.as_bytes();
    let mut out = String::with_capacity(url.len());
    for (i, b) in bytes.iter().enumerate() {
        let hex = |at: usize| bytes.get(at).is_some_and(u8::is_ascii_hexdigit);
        let keep = match b {
            b'%' => hex(i + 1) && hex(i + 2),
            b'!' | b'#'..=b';' | b'=' | b'?'..=b'_' | b'a'..=b'z' | b'|' | b'~' => true,
            _ => false,
        };
        if keep {
            out.push(char::from(*b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{Content, Reply, encode_url, withhold_credentials};

    #[test]
    fn urls_are_encoded_once() {
        assert_eq!(
            encode_url("/a%20b/%zz/é\"`{"),
            "/a%20b/%25zz/%C3%A9%22%60%7B"
        );
    }

    #[test]
    fn classroom_replies_lose_addresses_at_any_depth() {
        for (body, want) in [
            (
                r#"{"email":"a@b.co","list":[{"parentEmail":"p","name":"email"}]}"#,
                r#"{"email":null,"list":[{"parentEmail":null,"name":"email"}]}"#,
            ),
            (r#"[{"parentEmail":"p"}]"#, r#"[{"parentEmail":null}]"#),
        ] {
            let reply = withhold_credentials(Reply::json_bytes(200, body.into()));
            let Content::Sent(_, got) = reply.content else {
                panic!("no body")
            };
            assert_eq!(got, want.as_bytes());
        }
    }
}
