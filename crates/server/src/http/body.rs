//! `express.json({ limit: "50kb" })`: body-parser 1.20 and raw-body 2.5.

use std::io::Read;

use axum::body::Body;
use axum::http::{HeaderMap, header};
use bytes::BytesMut;
use http_body_util::BodyExt;

use super::reply::{Reply, Stop, refuse};
use crate::js::{self, Js, Obj};

/// No request here needs more; a larger one is refused before it is parsed.
pub const LIMIT: usize = 50 * 1024;

fn text<'a>(headers: &'a HeaderMap, name: &header::HeaderName) -> Option<&'a str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

/// A body that is not JSON, which only the route that wants it reads.
#[derive(Debug)]
pub struct Upload(pub Body);

/// `req.body`: `{}` unless the request carries JSON. A body of another kind is
/// left in `unread`.
pub async fn read(
    headers: &HeaderMap,
    body: Body,
    unread: &mut Option<Upload>,
) -> Result<Js, Stop> {
    let empty = || Ok(Js::Obj(Obj::new()));
    let length = text(headers, &header::CONTENT_LENGTH).and_then(|v| v.parse::<usize>().ok());
    if length.is_none() && !headers.contains_key(header::TRANSFER_ENCODING) {
        return empty();
    }
    let Some(kind) = text(headers, &header::CONTENT_TYPE).filter(|k| is_json(k)) else {
        *unread = Some(Upload(body));
        return empty();
    };
    let charset = charset(kind);
    if !charset.is_empty() && charset != "utf-8" {
        let message = format!("unsupported charset \"{}\"", charset.to_uppercase());
        return refuse(415, &message);
    }
    let encoding = text(headers, &header::CONTENT_ENCODING)
        .filter(|e| !e.is_empty())
        .unwrap_or("identity")
        .to_lowercase();
    if !["identity", "gzip", "deflate"].contains(&encoding.as_str()) {
        return refuse(415, &format!("unsupported content encoding \"{encoding}\""));
    }
    let plain = encoding == "identity";
    let raw = collect(body, if plain { length } else { None }).await?;
    let raw = match encoding.as_str() {
        "gzip" => {
            magic(&raw, |a, b| a == 0x1f && b == 0x8b)?;
            inflate(flate2::read::MultiGzDecoder::new(&raw[..]))?
        }
        "deflate" => {
            // RFC 1950: method 8, and the two bytes divide by 31.
            magic(&raw, |a, b| {
                a & 15 == 8 && (u16::from(a) << 8 | u16::from(b)) % 31 == 0
            })?;
            inflate(flate2::read::ZlibDecoder::new(&raw[..]))?
        }
        _ => raw.to_vec(),
    };
    parse(&raw)
}

fn too_large() -> Stop {
    Reply::error(413, "request entity too large").into()
}

/// Reads to the end even when the body is too large, so the client gets the
/// answer instead of a reset connection.
async fn collect(mut body: Body, length: Option<usize>) -> Result<BytesMut, Stop> {
    let mut out = BytesMut::with_capacity(length.unwrap_or(0).min(LIMIT));
    let mut over = length.is_some_and(|n| n > LIMIT);
    while let Some(frame) = body.frame().await {
        let Ok(frame) = frame else {
            return refuse(400, "request aborted");
        };
        if let Some(data) = frame.data_ref() {
            over |= out.len() + data.len() > LIMIT;
            if !over {
                out.extend_from_slice(data);
            }
        }
    }
    if over { Err(too_large()) } else { Ok(out) }
}

fn magic(raw: &[u8], is: fn(u8, u8) -> bool) -> Result<(), Stop> {
    match raw {
        [a, b, ..] if !is(*a, *b) => refuse(400, "incorrect header check"),
        _ => Ok(()),
    }
}

fn inflate(reader: impl Read) -> Result<Vec<u8>, Stop> {
    let mut out = Vec::new();
    // One byte over the limit is enough to know.
    let cap = LIMIT as u64 + 1;
    match reader.take(cap).read_to_end(&mut out) {
        Ok(_) if out.len() > LIMIT => Err(too_large()),
        Ok(_) => Ok(out),
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
            refuse(400, "unexpected end of file")
        }
        Err(_) => refuse(400, "incorrect data check"),
    }
}

fn parse(raw: &[u8]) -> Result<Js, Stop> {
    let raw = raw.strip_prefix(b"\xef\xbb\xbf").unwrap_or(raw);
    if raw.is_empty() {
        return Ok(Js::Obj(Obj::new()));
    }
    let text = String::from_utf8_lossy(raw);
    if let Some(message) = js::strict_error(&text) {
        return refuse(400, &message);
    }
    js::parse(&text).or_else(|message| refuse(400, &message))
}

/// `type-is`: the media type is `application/json` and its parameters parse.
fn is_json(kind: &str) -> bool {
    let (name, rest) = kind.split_at(kind.find(';').unwrap_or(kind.len()));
    name.trim_matches(' ')
        .eq_ignore_ascii_case("application/json")
        && parameters(rest).is_some()
}

/// `type-is`: `multipart/` and any subtype.
pub fn is_multipart(kind: &str) -> bool {
    let (name, rest) = kind.split_at(kind.find(';').unwrap_or(kind.len()));
    let subtype = name
        .trim_matches(' ')
        .split_once('/')
        .filter(|(kind, subtype)| kind.eq_ignore_ascii_case("multipart") && is_name(subtype));
    subtype.is_some() && parameters(rest).is_some()
}

/// A registered name: a letter or digit first, 127 characters at most.
fn is_name(text: &str) -> bool {
    text.len() <= 127
        && text.starts_with(|c: char| c.is_ascii_alphanumeric())
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$&^_.+-".contains(&b))
}

fn charset(kind: &str) -> String {
    let rest = &kind[kind.find(';').unwrap_or(kind.len())..];
    parameters(rest)
        .into_iter()
        .flatten()
        .filter(|(name, _)| name == "charset")
        .map(|(_, value)| value.to_lowercase())
        .next_back()
        .unwrap_or_default()
}

/// `; name=value; name="quoted"`, or `None` if any of it is malformed.
fn parameters(mut rest: &str) -> Option<Vec<(String, String)>> {
    let token = |c: char| c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c);
    let mut out = Vec::new();
    while !rest.is_empty() {
        rest = rest.strip_prefix(';')?.trim_start_matches(' ');
        let end = rest.find(|c| !token(c))?;
        let name = rest[..end].to_ascii_lowercase();
        rest = rest[end..].trim_start_matches(' ').strip_prefix('=')?;
        rest = rest.trim_start_matches(' ');
        let mut value = String::new();
        if let Some(mut quoted) = rest.strip_prefix('"') {
            loop {
                let mut chars = quoted.chars();
                match chars.next()? {
                    '"' => break,
                    '\\' => value.push(chars.next()?),
                    c => value.push(c),
                }
                quoted = chars.as_str();
            }
            rest = &quoted[1..];
        } else {
            let end = rest.find(|c| !token(c)).unwrap_or(rest.len());
            if end == 0 {
                return None;
            }
            value.push_str(&rest[..end]);
            rest = &rest[end..];
        }
        if name.is_empty() {
            return None;
        }
        rest = rest.trim_start_matches(' ');
        out.push((name, value));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::{charset, is_json, is_multipart};

    #[test]
    fn content_types_match_as_type_is_does() {
        for good in [
            "application/json",
            " Application/JSON ",
            "application/json; charset=utf-8",
            "application/json;charset=\"utf-8\" ; x=y",
            "application/json; charset=\"\"",
        ] {
            assert!(is_json(good), "{good}");
        }
        for bad in [
            "text/json",
            "application/json;",
            "application/json; x",
            "application/json; charset=",
            "application/jsonp",
            "",
        ] {
            assert!(!is_json(bad), "{bad}");
        }
        assert_eq!(charset("application/json; Charset=\"UTF-16\""), "utf-16");
        assert_eq!(charset("application/json"), "");
        for (kind, is) in [
            ("Multipart/form-data; boundary=x", true),
            ("multipart/mixed", true),
            ("multipart/form-data; boundary", false),
            ("multipart/", false),
            ("multiparts/x", false),
        ] {
            assert_eq!(is_multipart(kind), is, "{kind}");
        }
    }
}
