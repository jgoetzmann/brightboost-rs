//! The last stage: ETag and 304, `Vary`, and compression (compression 1.8).

use std::cmp::Ordering;
use std::fmt;
use std::io::Write;
use std::marker::PhantomData;
use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::task::{Context, Poll};

use aws_lc_rs::digest;
use axum::body::Body;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::Response;
use base64::Engine;
use base64::engine::general_purpose::STANDARD_NO_PAD;
use bytes::Bytes;
use hyper::body::Frame;
use serde::Serialize;

use super::files::Sent;
use super::reply::{Content, JSON, Reply};
use crate::js;

/// Smaller bodies travel as they are.
const THRESHOLD: usize = 1024;
/// For a body made for one request. Compressing is most of the work on a long
/// answer. Over the 25 answers of the corpus above the threshold, 1 KB each once
/// compressed, 1 takes 26 us each and 2 takes 35, for 60 bytes less. Node's 4
/// takes 65 us and saves 150. From 2 on, 256 KB of tables are also cleared for each.
const BROTLI_QUALITY: u32 = 1;
/// 64 KB. A window larger than the body only costs memory to clear.
const BROTLI_WINDOW: u32 = 16;
/// Node's window, for bodies that would not fit in the other.
const BROTLI_WIDE_WINDOW: u32 = 22;
const BROTLI_BUFFER: usize = 4096;
const GZIP_LEVEL: u32 = 6;
/// A stored body is compressed once and sent many times.
const STORED_BROTLI_QUALITY: u32 = 9;
/// For files, which are compressed when the image is built.
const BEST_BROTLI_QUALITY: u32 = 11;
const BEST_BROTLI_WINDOW: u32 = 24;
const BEST_GZIP_LEVEL: u32 = 9;
/// Answers a [`Shared`] keeps. The catalog has nine: the families, and the
/// variants of each of three bands or of all, playable or not. Classes print a
/// few of the worksheets at a time.
const SHARED_ANSWERS: usize = 64;
/// What compresses, besides text.
const COMPRESSIBLE: [&str; 12] = [
    "application/javascript",
    "application/json",
    "application/manifest+json",
    "application/vnd.ms-fontobject",
    "application/wasm",
    "application/xhtml+xml",
    "application/xml",
    "font/otf",
    "font/ttf",
    "image/bmp",
    "image/svg+xml",
    "image/x-icon",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    Brotli,
    Gzip,
    Deflate,
    Identity,
}

impl Encoding {
    /// How many of `OFFERED` are preferred.
    const PREFERRED: usize = 2;
    /// In the order the server offers them; the first two are preferred.
    const OFFERED: [(Self, &'static str); 4] = [
        (Self::Brotli, "br"),
        (Self::Gzip, "gzip"),
        (Self::Deflate, "deflate"),
        (Self::Identity, "identity"),
    ];

    /// What `Content-Encoding` calls it; nothing for a body as it is.
    fn name(self) -> Option<&'static str> {
        let offered = Self::OFFERED.iter().find(|(encoding, _)| *encoding == self);
        offered
            .map(|(_, name)| *name)
            .filter(|_| self != Self::Identity)
    }
}

/// One entry of `Accept-Encoding`.
#[derive(Clone, Copy)]
struct Wish<'a> {
    name: &'a str,
    q: f64,
}

impl<'a> Wish<'a> {
    fn parse(entry: &'a str) -> Option<Self> {
        let (name, parameters) = match entry.split_once(';') {
            Some((name, parameters)) => (name, Some(parameters)),
            None => (entry, None),
        };
        let name = js::trim(name);
        if name.is_empty() || name.contains(js::is_js_space) {
            return None;
        }
        let q = parameters
            .into_iter()
            .flat_map(|parameters| parameters.split(';'))
            .map(|parameter| {
                let mut halves = js::trim(parameter).split('=');
                (halves.next(), halves.next())
            })
            .find(|(key, _)| *key == Some("q"))
            .map_or(1.0, |(_, q)| js::parse_float(q.unwrap_or_default()));
        Some(Self { name, q })
    }
}

/// `Accept-Encoding` as negotiator 0.6.4 ranks it.
fn negotiate(accept: &str) -> Encoding {
    let mut wishes: Vec<Wish> = accept.split(',').filter_map(Wish::parse).collect();
    let says = |wish: &Wish, name: &str| wish.name.eq_ignore_ascii_case(name);
    if !wishes.iter().any(|w| says(w, "identity") || w.name == "*") {
        let q = wishes
            .iter()
            .map(|wish| wish.q)
            .filter(|q| *q != 0.0 && !q.is_nan())
            .fold(1.0, f64::min);
        wishes.push(Wish {
            name: "identity",
            q,
        });
    }
    // For each encoding its own entries come before `*`, then the highest q counts, then the last entry.
    let choose = |name: &str| {
        let mut found: Option<(bool, f64, usize)> = None;
        for (at, wish) in wishes.iter().enumerate() {
            let exact = says(wish, name);
            if !exact && wish.name != "*" {
                continue;
            }
            let beats = |(e, q, _): (bool, f64, usize)| match e == exact {
                true => wish.q.partial_cmp(&q) != Some(Ordering::Less),
                false => exact,
            };
            if found.is_none_or(beats) {
                found = Some((exact, wish.q, at));
            }
        }
        found
    };
    // The two preferred ones win a tie, in their order. The others go by how they were named, then by
    // which was named first.
    let mut best = (Encoding::Identity, 0.0, (0, false, 0));
    for (place, (encoding, name)) in Encoding::OFFERED.into_iter().enumerate() {
        let Some((exact, q, at)) = choose(name).filter(|(_, q, _)| *q > 0.0) else {
            continue;
        };
        let rank = if place < Encoding::PREFERRED {
            (place, false, 0)
        } else {
            (Encoding::PREFERRED, !exact, at)
        };
        if q > best.1 || (q == best.1 && rank < best.2) {
            best = (encoding, q, rank);
        }
    }
    best.0
}

fn accepted(request: &HeaderMap) -> Encoding {
    let accept = request.get(header::ACCEPT_ENCODING);
    let bytes = accept.map_or(&b""[..], HeaderValue::as_bytes);
    // Node reads a header as Latin-1.
    match std::str::from_utf8(bytes) {
        Ok(text) if text.is_ascii() => negotiate(text),
        _ => negotiate(&bytes.iter().map(|b| char::from(*b)).collect::<String>()),
    }
}

/// A body kept in memory. Its ETag and compressed forms are made once.
#[derive(Debug)]
pub struct Stored {
    pub kind: &'static str,
    pub body: Bytes,
    etag: Option<HeaderValue>,
    brotli: OnceLock<Option<Bytes>>,
    gzip: OnceLock<Option<Bytes>>,
}

/// A [`Stored`] body and the type of its JSON, for [`Reply`].
pub struct StoredAs<T: ?Sized>(Arc<Stored>, PhantomData<fn(&T)>);

impl<T: ?Sized> StoredAs<T> {
    pub fn stored(&self) -> &Arc<Stored> {
        &self.0
    }
}

impl<T: ?Sized> Clone for StoredAs<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone(), PhantomData)
    }
}

impl<T: ?Sized> fmt::Debug for StoredAs<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl Stored {
    pub fn json<T: Serialize + ?Sized>(value: &T) -> StoredAs<T> {
        StoredAs(Self::new(JSON, js::stringify(value)), PhantomData)
    }

    fn new(kind: &'static str, body: Vec<u8>) -> Arc<Self> {
        Arc::new(Self {
            kind,
            etag: etag(hash(&body), body.len()),
            body: Bytes::from(body),
            brotli: OnceLock::new(),
            gzip: OnceLock::new(),
        })
    }

    fn compressed(&self, encoding: Encoding) -> Option<Bytes> {
        let make = |quality| {
            compress(encoding, quality, &self.body)
                .ok()
                .map(Bytes::from)
        };
        match encoding {
            Encoding::Brotli => self
                .brotli
                .get_or_init(|| make(STORED_BROTLI_QUALITY))
                .clone(),
            Encoding::Gzip => self.gzip.get_or_init(|| make(BROTLI_QUALITY)).clone(),
            Encoding::Deflate | Encoding::Identity => make(BROTLI_QUALITY),
        }
    }
}

/// Keeps the ETag and the compressed forms of answers that are the same for
/// everybody. The database is still asked each time: what is kept is found by the
/// whole body, so a changed row is seen at once. Never for what one person's
/// answer holds, which would stay in memory after it.
#[derive(Debug, Default)]
pub struct Shared(Mutex<Vec<Arc<Stored>>>);

impl Shared {
    pub fn json<T: Serialize + ?Sized>(&self, value: &T) -> StoredAs<T> {
        StoredAs(self.find(JSON, js::stringify(value)), PhantomData)
    }

    /// A body that is not JSON.
    pub fn keep(&self, kind: &'static str, body: Vec<u8>) -> StoredAs<()> {
        StoredAs(self.find(kind, body), PhantomData)
    }

    fn find(&self, kind: &'static str, body: Vec<u8>) -> Arc<Stored> {
        let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let same = |known: &&Arc<Stored>| known.kind == kind && known.body == body;
        if let Some(known) = kept.iter().find(same) {
            return known.clone();
        }
        let new = Stored::new(kind, body);
        if kept.len() == SHARED_ANSWERS {
            kept.remove(0);
        }
        kept.push(new.clone());
        new
    }
}

/// The start of an answer, the same for everybody, compressed and hashed once.
/// What belongs to one person comes after it.
pub struct Opening {
    pub text: Vec<u8>,
    hash: digest::Context,
    brotli: OnceLock<Option<Vec<u8>>>,
}

impl fmt::Debug for Opening {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Opening")
    }
}

impl Opening {
    pub fn new(text: Vec<u8>) -> Self {
        Self {
            hash: hash(&text),
            text,
            brotli: OnceLock::new(),
        }
    }

    /// The whole answer in brotli: the opening, the rest as it is in a block of its
    /// own (RFC 7932, 9.2: `ISLAST` 0, four nibbles of length less one,
    /// `ISUNCOMPRESSED` 1), and the empty last block. Nothing for a longer rest.
    fn followed_by(&self, rest: &[u8]) -> Option<Bytes> {
        const UNCOMPRESSED: u32 = 1 << 19;
        const LENGTH_AT: u32 = 3;
        const LAST_AND_EMPTY: u8 = 3;
        let length = u32::try_from(rest.len().checked_sub(1)?).ok()?;
        let block = (length << LENGTH_AT | UNCOMPRESSED).to_le_bytes();
        let start = self.brotli.get_or_init(|| flushed(&self.text).ok());
        let start = start.as_ref().filter(|_| rest.len() < THRESHOLD)?;
        Some(
            [start, &block[..3], rest, &[LAST_AND_EMPTY]]
                .concat()
                .into(),
        )
    }
}

/// Brotli up to the end of a byte, without an end: more may follow.
fn flushed(text: &[u8]) -> std::io::Result<Vec<u8>> {
    let (quality, window) = (STORED_BROTLI_QUALITY, BROTLI_WINDOW);
    let mut writer = brotli::CompressorWriter::new(Vec::new(), BROTLI_BUFFER, quality, window);
    writer.write_all(text)?;
    writer.flush()?;
    let end = writer.get_ref().len();
    let mut out = writer.into_inner();
    out.truncate(end);
    Ok(out)
}

/// A body of unannounced length. Node compresses while it sends, so a compressed
/// answer has no `Content-Length`.
struct Chunk(Option<Bytes>);

impl hyper::body::Body for Chunk {
    type Data = Bytes;
    type Error = std::convert::Infallible;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
        Poll::Ready(self.0.take().map(|bytes| Ok(Frame::data(bytes))))
    }
}

/// `quality` is brotli's; zlib keeps its default level.
fn compress(encoding: Encoding, quality: u32, body: &[u8]) -> std::io::Result<Vec<u8>> {
    let room = Vec::with_capacity(body.len() / 4);
    match encoding {
        Encoding::Brotli => {
            let window = if body.len() >> BROTLI_WINDOW == 0 {
                BROTLI_WINDOW
            } else {
                BROTLI_WIDE_WINDOW
            };
            let mut writer = brotli::CompressorWriter::new(room, BROTLI_BUFFER, quality, window);
            writer.write_all(body)?;
            Ok(writer.into_inner())
        }
        Encoding::Gzip => {
            let level = flate2::Compression::new(GZIP_LEVEL);
            let mut writer = flate2::write::GzEncoder::new(room, level);
            writer.write_all(body)?;
            writer.finish()
        }
        Encoding::Deflate => {
            let level = flate2::Compression::new(GZIP_LEVEL);
            let mut writer = flate2::write::ZlibEncoder::new(room, level);
            writer.write_all(body)?;
            writer.finish()
        }
        Encoding::Identity => Ok(body.to_vec()),
    }
}

/// As small as it gets, whatever time it takes.
pub fn smallest(encoding: Encoding, body: &[u8]) -> std::io::Result<Vec<u8>> {
    let mut out = Vec::new();
    match encoding {
        Encoding::Brotli => {
            let (quality, window) = (BEST_BROTLI_QUALITY, BEST_BROTLI_WINDOW);
            let mut writer =
                brotli::CompressorWriter::new(&mut out, BROTLI_BUFFER, quality, window);
            writer.write_all(body)?;
        }
        Encoding::Gzip => {
            let level = flate2::Compression::new(BEST_GZIP_LEVEL);
            let mut writer = flate2::write::GzEncoder::new(&mut out, level);
            writer.write_all(body)?;
            writer.finish()?;
        }
        Encoding::Deflate | Encoding::Identity => out.extend_from_slice(body),
    }
    Ok(out)
}

/// Whether Node would compress a body of this type and length.
pub fn is_worth_it(kind: &HeaderValue, length: u64) -> bool {
    compressible(kind) && length >= THRESHOLD as u64
}

fn hash(body: &[u8]) -> digest::Context {
    let mut hash = digest::Context::new(&digest::SHA1_FOR_LEGACY_USE_ONLY);
    hash.update(body);
    hash
}

/// Express's weak ETag: the length in hex and 27 characters of the SHA-1.
fn etag(hash: digest::Context, length: usize) -> Option<HeaderValue> {
    const DIGEST_CHARS: usize = 27;
    let mut tag = format!("W/\"{length:x}-");
    let end = tag.len() + DIGEST_CHARS;
    STANDARD_NO_PAD.encode_string(hash.finish(), &mut tag);
    tag.truncate(end);
    tag.push('"');
    HeaderValue::try_from(tag).ok()
}

/// `fresh`: the client already holds this version.
fn is_fresh(request: &HeaderMap, etag: &HeaderValue) -> bool {
    let get = |name| {
        request
            .get(name)
            .and_then(|v: &HeaderValue| v.to_str().ok())
    };
    if request.contains_key(header::IF_MODIFIED_SINCE) {
        // No reply here has a Last-Modified, which makes this condition stale.
        return false;
    }
    let Some(known) = get(header::IF_NONE_MATCH).filter(|k| !k.is_empty()) else {
        return false;
    };
    !reloads(request) && (known == "*" || names(known, etag.to_str().unwrap_or_default()))
}

/// The reader pressed reload: nothing the client has counts.
pub fn reloads(request: &HeaderMap) -> bool {
    let wishes = request.get(header::CACHE_CONTROL);
    wishes
        .and_then(|v| v.to_str().ok())
        .is_some_and(|c| c.split(',').any(|d| d.trim() == "no-cache"))
}

/// Whether a list of ETags has this one. Weak and strong ones are the same here.
pub fn names(list: &str, etag: &str) -> bool {
    let strong = |tag: &str| tag.strip_prefix("W/").unwrap_or(tag).to_owned();
    list.split(',')
        .any(|tag| strong(tag.trim_matches(' ')) == strong(etag))
}

fn compressible(kind: &HeaderValue) -> bool {
    kind.to_str().is_ok_and(|kind| {
        let kind = kind.split(';').next().unwrap_or(kind);
        kind.starts_with("text/") || COMPRESSIBLE.contains(&kind)
    })
}

fn vary_on_encoding(headers: &mut HeaderMap) {
    let value = match headers.get(header::VARY).and_then(|v| v.to_str().ok()) {
        None | Some("") => "Accept-Encoding".to_owned(),
        Some("Origin") => {
            // What CORS left, on nearly every answer.
            let both = HeaderValue::from_static("Origin, Accept-Encoding");
            headers.insert(header::VARY, both);
            return;
        }
        Some(have) if have.to_ascii_lowercase().contains("accept-encoding") => return,
        Some(have) => format!("{have}, Accept-Encoding"),
    };
    if let Ok(value) = HeaderValue::from_str(&value) {
        headers.insert(header::VARY, value);
    }
}

/// Turns a reply into the response, on top of the headers set so far.
pub fn finish(method: &Method, request: &HeaderMap, mut out: HeaderMap, reply: Reply) -> Response {
    let mut status = reply.status;
    let (mut stored, mut opening) = (None, None);
    let mut tagged = |out: &mut HeaderMap, tag: Option<HeaderValue>| {
        let Some(tag) = tag else { return };
        let cacheable = *method == Method::GET || *method == Method::HEAD;
        if cacheable && status.is_success() && is_fresh(request, &tag) {
            status = StatusCode::NOT_MODIFIED;
        }
        out.insert(header::ETAG, tag);
    };
    let (kind, body) = match reply.content {
        Content::Empty => {
            apply(&mut out, reply.headers);
            if status != StatusCode::NO_CONTENT && status != StatusCode::NOT_MODIFIED {
                out.insert(header::CONTENT_LENGTH, HeaderValue::from_static("0"));
            }
            return respond(status, out, Bytes::new());
        }
        Content::File(file) => {
            return send_file(method, request, (status, out), file, reply.headers);
        }
        Content::Page(title, message) => {
            let page = format!(
                "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
                 <title>{title}</title>\n</head>\n<body>\n<pre>{message}</pre>\n</body>\n</html>\n"
            );
            out.insert(
                header::CONTENT_SECURITY_POLICY,
                HeaderValue::from_static("default-src 'none'"),
            );
            (
                HeaderValue::from_static("text/html; charset=utf-8"),
                page.into(),
            )
        }
        Content::Sent(kind, body) => {
            tagged(&mut out, etag(hash(&body), body.len()));
            (kind, Bytes::from(body))
        }
        Content::Opened(start, body) => {
            let mut hash = start.hash.clone();
            hash.update(&body[start.text.len()..]);
            tagged(&mut out, etag(hash, body.len()));
            opening = Some(start);
            (HeaderValue::from_static(JSON), Bytes::from(body))
        }
        Content::Stored(kept) => {
            tagged(&mut out, kept.etag.clone());
            let (kind, body) = (kept.kind, kept.body.clone());
            stored = Some(kept);
            (HeaderValue::from_static(kind), body)
        }
    };
    let compress_kind = compressible(&kind);
    out.insert(header::CONTENT_TYPE, kind);
    apply(&mut out, reply.headers);
    if status == StatusCode::NOT_MODIFIED || status == StatusCode::NO_CONTENT {
        out.remove(header::CONTENT_TYPE);
        return respond(status, out, Bytes::new());
    }
    let mut body = body;
    if compress_kind {
        vary_on_encoding(&mut out);
        if body.len() >= THRESHOLD && *method != Method::HEAD {
            let encoding = accepted(request);
            if let Some(name) = encoding.name()
                && let Some(small) = match (&stored, opening) {
                    (Some(kept), _) => kept.compressed(encoding),
                    (_, Some(start)) if encoding == Encoding::Brotli => {
                        start.followed_by(&body[start.text.len()..])
                    }
                    _ => None,
                }
                .or_else(|| {
                    compress(encoding, BROTLI_QUALITY, &body)
                        .ok()
                        .map(Bytes::from)
                })
            {
                out.insert(header::CONTENT_ENCODING, HeaderValue::from_static(name));
                return respond(status, out, Body::new(Chunk(Some(small))));
            }
        }
    }
    out.insert(header::CONTENT_LENGTH, body.len().into());
    if *method == Method::HEAD {
        body = Bytes::new();
    }
    respond(status, out, body)
}

/// A file, in the packed form the client prefers. A part of one, or a file that
/// was not packed, travels as it is.
fn send_file(
    method: &Method,
    request: &HeaderMap,
    (status, mut out): (StatusCode, HeaderMap),
    mut file: Sent,
    headers: Changes,
) -> Response {
    let varies = compressible(&file.kind());
    out.insert(header::CONTENT_TYPE, file.kind());
    apply(&mut out, headers);
    if varies {
        vary_on_encoding(&mut out);
    }
    if *method == Method::HEAD {
        out.insert(header::CONTENT_LENGTH, file.length.into());
        return respond(status, out, Bytes::new());
    }
    let encoding = accepted(request);
    match (encoding.name(), file.packed(encoding)) {
        (Some(name), Some(packed)) => {
            file = packed;
            out.insert(header::CONTENT_ENCODING, HeaderValue::from_static(name));
        }
        _ => {
            out.insert(header::CONTENT_LENGTH, file.length.into());
        }
    }
    respond(status, out, Body::new(file.body()))
}

type Changes = Vec<(axum::http::HeaderName, Option<HeaderValue>)>;

fn apply(out: &mut HeaderMap, changes: Changes) {
    for (name, value) in changes {
        match value {
            Some(value) => {
                out.insert(name, value);
            }
            None => {
                out.remove(name);
            }
        }
    }
}

fn respond(status: StatusCode, headers: HeaderMap, body: impl Into<Body>) -> Response {
    let mut response = Response::new(body.into());
    *response.status_mut() = status;
    *response.headers_mut() = headers;
    response
}

#[cfg(test)]
mod tests {
    use std::sync::LazyLock;

    use super::*;
    use crate::http::reply::HTML;

    #[test]
    fn encodings_are_ranked_as_negotiator_ranks_them() {
        for (accept, want) in [
            ("", Encoding::Identity),
            ("gzip, deflate, br", Encoding::Brotli),
            ("gzip, deflate, br, zstd", Encoding::Brotli),
            ("gzip;q=1.0, br;q=0.5", Encoding::Gzip),
            ("deflate, gzip", Encoding::Gzip),
            ("deflate", Encoding::Deflate),
            ("*", Encoding::Brotli),
            ("*;q=0.5, gzip", Encoding::Gzip),
            ("identity", Encoding::Identity),
            ("br;q=0", Encoding::Identity),
            ("zstd", Encoding::Identity),
            ("identity, gzip;q=0.5", Encoding::Identity),
            ("gzip;q=0.5, gzip", Encoding::Gzip),
            ("*;q=0, gzip;q=0, *", Encoding::Brotli),
            ("*, br;q=0", Encoding::Gzip),
            ("identity, deflate", Encoding::Identity),
            ("deflate, identity", Encoding::Deflate),
            ("identity, br;q=0, gzip;q=0, *", Encoding::Identity),
            ("br;q=0, gzip;q=0, *", Encoding::Deflate),
            ("identity;q=0.4, gzip;q=0.5x", Encoding::Gzip),
            ("gzip;q", Encoding::Identity),
            ("gzip;", Encoding::Gzip),
            ("gzip;Q=0", Encoding::Gzip),
            ("gzip br", Encoding::Identity),
        ] {
            assert_eq!(negotiate(accept), want, "{accept:?}");
        }
    }

    #[test]
    fn etags_are_expresss() {
        let body = br#"{"status":"ready"}"#;
        let tag = etag(hash(body), body.len()).unwrap();
        assert_eq!(tag, "W/\"12-4TtQgvFNX2eV2jVHUVwyech4XJg\"");
        let mut request = HeaderMap::new();
        assert!(!is_fresh(&request, &tag));
        request.insert(
            header::IF_NONE_MATCH,
            "\"x\", \"12-4TtQgvFNX2eV2jVHUVwyech4XJg\"".parse().unwrap(),
        );
        assert!(is_fresh(&request, &tag));
        request.insert(header::CACHE_CONTROL, "no-cache".parse().unwrap());
        assert!(!is_fresh(&request, &tag));
    }

    fn unpacked(small: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        std::io::copy(&mut brotli::Decompressor::new(small, 4096), &mut out).unwrap();
        out
    }

    #[test]
    fn a_shared_answer_is_kept_for_the_same_bytes_only() {
        let shared = Shared::default();
        let first = shared.json("a");
        assert!(Arc::ptr_eq(first.stored(), shared.json("a").stored()));
        for i in 0..100 {
            let text = format!("body {i}");
            assert_eq!(shared.json(&text).stored().body, js::stringify(&text));
            assert!(shared.0.lock().unwrap().len() <= SHARED_ANSWERS);
        }
        assert!(
            !Arc::ptr_eq(first.stored(), shared.json("a").stored()),
            "the oldest leaves"
        );
        assert_eq!(shared.keep(HTML, js::stringify("a")).stored().kind, HTML);
    }

    #[tokio::test]
    async fn an_opening_is_followed_by_one_persons_bytes() {
        static START: LazyLock<Opening> =
            LazyLock::new(|| Opening::new("For everybody. ".repeat(200).into_bytes()));
        let long = "é".repeat(THRESHOLD);
        for rest in ["null}", "{\"items\":[true]}}", "}", "", &long] {
            let whole = [&START.text, rest.as_bytes()].concat();
            for (accept, encoding) in [("br", Encoding::Brotli), ("gzip", Encoding::Gzip)] {
                let request = HeaderMap::from_iter([(
                    header::ACCEPT_ENCODING,
                    HeaderValue::from_static(accept),
                )]);
                let reply = Reply::new(200, Content::Opened(&START, whole.clone()));
                let answer = finish(&Method::GET, &request, HeaderMap::new(), reply);
                let tag = etag(hash(&whole), whole.len());
                assert_eq!(answer.headers().get(header::ETAG), tag.as_ref());
                let small = axum::body::to_bytes(answer.into_body(), usize::MAX).await;
                let small = small.unwrap();
                match encoding {
                    Encoding::Brotli => assert!(unpacked(&small) == whole, "{rest}"),
                    _ => {
                        let mut out = Vec::new();
                        flate2::write::GzDecoder::new(&mut out)
                            .write_all(&small)
                            .unwrap();
                        assert!(out == whole, "{rest}");
                    }
                }
            }
        }
    }
}
