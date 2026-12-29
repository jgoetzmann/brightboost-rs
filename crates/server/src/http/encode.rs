//! The last stage: ETag and 304, `Vary`, and compression (compression 1.8).

use std::io::Write;
use std::pin::Pin;
use std::sync::{Arc, OnceLock};
use std::task::{Context, Poll};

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

/// `Accept-Encoding` as negotiator 0.6.4 ranks it.
fn negotiate(accept: Option<&str>) -> Encoding {
    let Some(accept) = accept.filter(|a| !a.is_empty()) else {
        return Encoding::Identity;
    };
    let mut specs: Vec<(String, f64)> = Vec::new();
    for part in accept.split(',') {
        let mut fields = part.split(';');
        let name = fields.next().unwrap_or_default().trim();
        if name.is_empty() || name.contains(char::is_whitespace) {
            continue;
        }
        let q = fields
            .map(str::trim)
            .find_map(|f| f.strip_prefix("q="))
            .map_or(1.0, |q| q.trim().parse().unwrap_or(f64::NAN));
        specs.push((name.to_ascii_lowercase(), q));
    }
    if !specs
        .iter()
        .any(|(name, _)| name == "identity" || name == "*")
    {
        let lowest = specs
            .iter()
            .map(|(_, q)| if *q == 0.0 || q.is_nan() { 1.0 } else { *q })
            .fold(1.0, f64::min);
        specs.push(("identity".to_owned(), lowest));
    }
    let quality = |name: &str| {
        let named = specs.iter().find(|(n, _)| n == name);
        named
            .or_else(|| specs.iter().find(|(n, _)| n == "*"))
            .map_or(0.0, |(_, q)| *q)
    };
    let mut best = (Encoding::Identity, 0.0);
    for (encoding, name) in Encoding::OFFERED {
        let q = quality(name);
        if q > best.1 {
            best = (encoding, q);
        }
    }
    best.0
}

fn accepted(request: &HeaderMap) -> Encoding {
    let accept = request.get(header::ACCEPT_ENCODING);
    negotiate(accept.and_then(|v| v.to_str().ok()))
}

/// A JSON body kept in memory. Its ETag and compressed forms are made once.
#[derive(Debug)]
pub struct Stored {
    pub body: Bytes,
    etag: Option<HeaderValue>,
    brotli: OnceLock<Option<Bytes>>,
    gzip: OnceLock<Option<Bytes>>,
}

impl Stored {
    pub fn json<T: Serialize + ?Sized>(value: &T) -> Arc<Self> {
        let body = Bytes::from(js::stringify(value));
        Arc::new(Self {
            etag: etag(&body),
            body,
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

/// Express's weak ETag: the length in hex and 27 characters of the SHA-1.
fn etag(body: &[u8]) -> Option<HeaderValue> {
    const DIGEST_CHARS: usize = 27;
    let digest = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA1_FOR_LEGACY_USE_ONLY, body);
    let mut tag = format!("W/\"{:x}-", body.len());
    let end = tag.len() + DIGEST_CHARS;
    STANDARD_NO_PAD.encode_string(digest, &mut tag);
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
    let mut stored = None;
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
            tagged(&mut out, etag(&body));
            (kind, Bytes::from(body))
        }
        Content::Stored(kept) => {
            tagged(&mut out, kept.etag.clone());
            let body = kept.body.clone();
            stored = Some(kept);
            (HeaderValue::from_static(JSON), body)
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
                && let Some(small) = match &stored {
                    Some(kept) => kept.compressed(encoding),
                    None => compress(encoding, BROTLI_QUALITY, &body)
                        .ok()
                        .map(Bytes::from),
                }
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
    use super::*;

    #[test]
    fn encodings_are_ranked_as_negotiator_ranks_them() {
        for (accept, want) in [
            (None, Encoding::Identity),
            (Some(""), Encoding::Identity),
            (Some("gzip, deflate, br"), Encoding::Brotli),
            (Some("gzip, deflate, br, zstd"), Encoding::Brotli),
            (Some("gzip;q=1.0, br;q=0.5"), Encoding::Gzip),
            (Some("deflate, gzip"), Encoding::Gzip),
            (Some("deflate"), Encoding::Deflate),
            (Some("*"), Encoding::Brotli),
            (Some("*;q=0.5, gzip"), Encoding::Gzip),
            (Some("identity"), Encoding::Identity),
            (Some("br;q=0"), Encoding::Identity),
            (Some("zstd"), Encoding::Identity),
            (Some("identity, gzip;q=0.5"), Encoding::Identity),
        ] {
            assert_eq!(negotiate(accept), want, "{accept:?}");
        }
    }

    #[test]
    fn etags_are_expresss() {
        let body = br#"{"status":"ready"}"#;
        let tag = etag(body).unwrap();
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
}
