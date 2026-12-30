//! The one upload, as multer 2.3 and busboy 1.6 read it: a form with one part,
//! the picture. Every other number of parts is refused as soon as it shows.

use std::sync::PoisonError;

use axum::http::header;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use http_body_util::BodyExt;
use memchr::memmem;

use super::body::{Upload, is_multipart};
use super::reply::{Reply, Stop, refuse};
use super::route::Req;
use crate::js::Obj;

/// 300 KB.
const LARGEST_FILE: usize = 300 * 1024;
/// How much of a body is kept: the largest file and more than any client puts
/// around it. The rest is read and dropped.
const KEPT: usize = LARGEST_FILE + 256 * 1024;
/// busboy counts the boundaries after the first, so this admits one part.
const BOUNDARIES: usize = 2;
const LONGEST_NAME: usize = 100;
/// The numbers of Node's own HTTP parser, which busboy has too.
const MOST_HEADERS: usize = 2000;
const MOST_HEADER_BYTES: usize = 16 * 1024;
const KINDS: [&str; 3] = ["image/webp", "image/png", "image/jpeg"];

/// An uploaded picture.
#[derive(Debug, PartialEq)]
pub struct Picture {
    pub kind: String,
    pub bytes: Vec<u8>,
}

impl Picture {
    pub fn data_url(&self) -> String {
        format!("data:{};base64,{}", self.kind, STANDARD.encode(&self.bytes))
    }
}

/// Why an upload is refused: the text, and multer's code when it has one.
#[derive(Debug, PartialEq)]
struct Refused(String, Option<&'static str>);

impl Refused {
    fn text(message: &str) -> Self {
        Self(message.to_owned(), None)
    }

    fn code(code: &'static str) -> Self {
        let message = match code {
            "LIMIT_FILE_SIZE" => "File too large. Maximum size is 300KB.",
            "LIMIT_FILE_COUNT" => "Too many files. Upload one avatar image.",
            "LIMIT_PART_COUNT" => "Too many form parts. Upload one avatar image.",
            "LIMIT_FIELD_COUNT" => "Unexpected form fields. Upload one avatar image.",
            "LIMIT_FIELD_KEY" => "Form field name is too long.",
            "LIMIT_UNEXPECTED_FILE" => "Unexpected file field. Use the \"avatar\" field.",
            _ => "Field name missing",
        };
        Self(message.to_owned(), Some(code))
    }
}

/// The picture in the part called `field`, or `None` if the form has none.
pub async fn picture(req: &Req, field: &str) -> Result<Option<Picture>, Stop> {
    let upload = req
        .upload
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    let kind = req
        .header(header::CONTENT_TYPE.as_str())
        .unwrap_or_default();
    let Some(upload) = upload.filter(|_| is_multipart(kind)) else {
        return Ok(None);
    };
    match read_form(kind, &collect(upload).await?, field) {
        Ok(picture) => Ok(picture),
        Err(Refused(error, code)) => {
            let mut body = Obj::from_iter([("error", error)]);
            if let Some(code) = code {
                body.set("code", code);
            }
            Err(Reply::refusal(400, &body).into())
        }
    }
}

async fn collect(Upload(mut body): Upload) -> Result<Vec<u8>, Stop> {
    let mut out = Vec::new();
    while let Some(frame) = body.frame().await {
        let Ok(frame) = frame else {
            return refuse(400, "Request aborted");
        };
        if let Some(data) = frame.data_ref() {
            let room = KEPT - out.len();
            out.extend_from_slice(&data[..data.len().min(room)]);
        }
    }
    Ok(out)
}

fn read_form(kind: &str, body: &[u8], field: &str) -> Result<Option<Picture>, Refused> {
    let Some((name, params)) = content_type(kind.as_bytes()) else {
        return Err(Refused::text("Malformed content type"));
    };
    if name != "multipart/form-data" {
        return Err(Refused(format!("Unsupported content type: {kind}"), None));
    }
    let Some(boundary) = param(&params, "boundary") else {
        return Err(Refused::text("Multipart: Boundary not found"));
    };
    let needle = [b"\r\n--", boundary].concat();
    // The first boundary may be the first thing in the body.
    let body = [b"\r\n", body].concat();
    let mut form = Form {
        field,
        boundaries: 0,
        files: 0,
        headers: None,
        after: After::Nothing,
        file: None,
        found: None,
        is_whole: false,
    };
    // busboy reads on after the last boundary, up to the end of what came with it.
    let mut from = 0;
    for at in memmem::find_iter(&body, &needle) {
        form.push(&body[from..at], true)?;
        from = at + needle.len();
    }
    let mut rest = &body[from..];
    if form.is_whole {
        // What could begin another boundary is kept until more comes, and then forgotten.
        let begun = (1..needle.len())
            .rev()
            .find(|n| rest.ends_with(&needle[..*n]));
        rest = &rest[..rest.len() - begun.unwrap_or(0)];
    }
    form.push(rest, false)?;
    if !form.is_whole {
        Err(Refused::text("Unexpected end of form"))
    } else if form.headers.is_some() {
        Err(Refused::text("Malformed part header"))
    } else {
        Ok(form.found)
    }
}

/// What has followed the last boundary so far.
#[derive(Clone, Copy, PartialEq)]
enum After {
    Nothing,
    Boundary,
    Dash,
    Return,
}

struct Form<'a> {
    field: &'a str,
    boundaries: usize,
    files: usize,
    /// While the lines above a part are read.
    headers: Option<Headers>,
    after: After,
    /// The part being read, if it is a file that is wanted.
    file: Option<Picture>,
    found: Option<Picture>,
    is_whole: bool,
}

impl Form<'_> {
    /// What stands before the next boundary, or before the end.
    fn push(&mut self, mut data: &[u8], is_boundary: bool) -> Result<(), Refused> {
        while !data.is_empty() {
            if let Some(headers) = &mut self.headers {
                match headers.push(data) {
                    Read::Bad => return Err(Refused::text("Malformed part header")),
                    Read::More => break,
                    Read::Done(rest) => {
                        let lines = std::mem::take(&mut headers.lines);
                        self.headers = None;
                        self.start_part(&lines)?;
                        data = rest;
                        if data.is_empty() {
                            break;
                        }
                    }
                }
            }
            if self.after == After::Boundary {
                self.after = match data[0] {
                    b'-' => After::Dash,
                    b'\r' => After::Return,
                    _ => After::Nothing,
                };
                if self.after != After::Nothing {
                    data = &data[1..];
                    // busboy leaves here, and so does not see this boundary.
                    if data.is_empty() {
                        return Ok(());
                    }
                }
            }
            match std::mem::replace(&mut self.after, After::Nothing) {
                After::Dash if data[0] == b'-' => {
                    self.is_whole = true;
                    return Ok(());
                }
                After::Return if data[0] == b'\n' => {
                    data = &data[1..];
                    self.headers = Some(Headers::default());
                    continue;
                }
                _ => {}
            }
            if let Some(file) = &mut self.file {
                if file.bytes.len() + data.len() > LARGEST_FILE {
                    return Err(Refused::code("LIMIT_FILE_SIZE"));
                }
                file.bytes.extend_from_slice(data);
            }
            break;
        }
        if is_boundary {
            self.after = After::Boundary;
            if let Some(file) = self.file.take() {
                self.found = Some(file);
            }
            self.boundaries += 1;
            if self.boundaries > BOUNDARIES {
                return Err(Refused::code("LIMIT_PART_COUNT"));
            }
        }
        Ok(())
    }

    fn start_part(&mut self, lines: &[(String, Vec<u8>)]) -> Result<(), Refused> {
        let first = |name: &str| lines.iter().find(|(n, _)| n == name).map(|(_, v)| &v[..]);
        let disposition = first("content-disposition").filter(|v| !v.is_empty());
        let Some((form_data, params)) = disposition.and_then(disposition_of) else {
            return Ok(());
        };
        if !form_data.eq_ignore_ascii_case(b"form-data") {
            return Ok(());
        }
        let file_name = param(&params, "filename*")
            .filter(|name| !name.is_empty())
            .or_else(|| param(&params, "filename").filter(|name| !name.is_empty()));
        let kind = first("content-type")
            .filter(|v| !v.is_empty())
            .and_then(content_type);
        let kind = kind.map_or_else(|| "text/plain".to_owned(), |(kind, _)| kind);
        if file_name.is_none() && kind != "application/octet-stream" {
            return Err(Refused::code("LIMIT_FIELD_COUNT"));
        }
        if self.files == 1 {
            return Err(Refused::code("LIMIT_FILE_COUNT"));
        }
        self.files += 1;
        let Some(name) = param(&params, "name").filter(|name| !name.is_empty()) else {
            return Err(Refused::code("MISSING_FIELD_NAME"));
        };
        if file_name.is_none_or(is_nameless) {
            return Ok(());
        }
        if name.len() > LONGEST_NAME {
            return Err(Refused::code("LIMIT_FIELD_KEY"));
        }
        if name != self.field.as_bytes() {
            return Err(Refused::code("LIMIT_UNEXPECTED_FILE"));
        }
        if !KINDS.contains(&kind.as_str()) {
            return Err(Refused::text(
                "Invalid file type. Only WebP, PNG, and JPEG are allowed.",
            ));
        }
        self.file = Some(Picture {
            kind,
            bytes: Vec::new(),
        });
        Ok(())
    }
}

/// A path that names no file.
fn is_nameless(path: &[u8]) -> bool {
    let from = memchr::memrchr2(b'/', b'\\', path).map_or(0, |at| at + 1);
    matches!(&path[from..], b"" | b"." | b"..")
}

#[derive(Clone, Copy, Default, PartialEq)]
enum State {
    #[default]
    Name,
    Space,
    Value,
    /// `\r` has been read.
    Return,
    /// `\r\n` has been read.
    Line,
    /// `\r\n\r` has been read.
    End,
}

enum Read<'a> {
    Bad,
    More,
    Done(&'a [u8]),
}

/// The lines above a part.
#[derive(Default)]
struct Headers {
    lines: Vec<(String, Vec<u8>)>,
    count: usize,
    bytes: usize,
    state: State,
    name: String,
    value: Vec<u8>,
}

impl Headers {
    fn push<'a>(&mut self, data: &'a [u8]) -> Read<'a> {
        let mut at = 0;
        while let Some(&byte) = data.get(at) {
            if self.bytes == MOST_HEADER_BYTES {
                return Read::Bad;
            }
            self.bytes += 1;
            match self.state {
                State::Name if byte == b':' && !self.name.is_empty() => self.state = State::Space,
                State::Name if is_token(byte) => {
                    self.name.push(char::from(byte.to_ascii_lowercase()));
                }
                State::Space if byte == b' ' || byte == b'\t' => {}
                // The first character of the value is looked at again.
                State::Space => {
                    self.state = State::Value;
                    continue;
                }
                State::Value if byte == b'\r' => self.state = State::Return,
                State::Value if is_visible(byte) => self.value.push(byte),
                State::Return if byte == b'\n' => self.state = State::Line,
                State::Line if byte == b' ' || byte == b'\t' => {
                    self.state = State::Value;
                    continue;
                }
                State::Line => {
                    self.count += 1;
                    let (name, value) = (
                        std::mem::take(&mut self.name),
                        std::mem::take(&mut self.value),
                    );
                    if self.count < MOST_HEADERS {
                        self.lines.push((name, value));
                    }
                    if byte != b'\r' {
                        self.state = State::Name;
                        continue;
                    }
                    self.state = State::End;
                }
                State::End if byte == b'\n' => return Read::Done(&data[at + 1..]),
                _ => return Read::Bad,
            }
            at += 1;
        }
        Read::More
    }
}

fn is_token(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte)
}

/// What a header's value may hold.
fn is_visible(byte: u8) -> bool {
    byte == b'\t' || byte >= b' ' && byte != 0x7f
}

type Params = Vec<(String, Vec<u8>)>;

fn param<'a>(params: &'a Params, name: &str) -> Option<&'a [u8]> {
    params.iter().find(|(n, _)| n == name).map(|(_, v)| &v[..])
}

fn skip(text: &[u8], is: impl Fn(u8) -> bool) -> (&[u8], &[u8]) {
    let end = text.iter().position(|b| !is(*b)).unwrap_or(text.len());
    text.split_at(end)
}

/// `type/subtype` in lower case, and the parameters.
fn content_type(text: &[u8]) -> Option<(String, Params)> {
    let (kind, rest) = skip(text, is_token);
    let (subtype, rest) = skip(rest.strip_prefix(b"/")?, is_token);
    if kind.is_empty() || subtype.is_empty() {
        return None;
    }
    let lower = |text: &[u8]| String::from_utf8_lossy(text).to_ascii_lowercase();
    let name = format!("{}/{}", lower(kind), lower(subtype));
    Some((name, params(rest, false)?))
}

fn disposition_of(text: &[u8]) -> Option<(&[u8], Params)> {
    let (kind, rest) = skip(text, is_token);
    Some((kind, params(rest, true)?))
}

/// `; name=value; name="value"`, and `; name*=utf-8''value` where that is
/// understood. The first of two with the same name counts.
fn params(mut text: &[u8], knows_extended: bool) -> Option<Params> {
    let blank = |b| b == b' ' || b == b'\t';
    let mut out = Params::new();
    loop {
        text = skip(text, blank).1;
        if text.is_empty() {
            return Some(out);
        }
        text = skip(text.strip_prefix(b";")?, blank).1;
        let (name, rest) = skip(text, is_token);
        let rest = rest.strip_prefix(b"=").filter(|rest| !rest.is_empty())?;
        let (value, rest) = if knows_extended && name.ends_with(b"*") {
            extended(rest)?
        } else if let Some(rest) = rest.strip_prefix(b"\"") {
            quoted(rest)?
        } else {
            let (value, rest) = skip(rest, is_token);
            if value.is_empty() {
                return None;
            }
            (value.to_vec(), rest)
        };
        let name = String::from_utf8_lossy(name).to_ascii_lowercase();
        if param(&out, &name).is_none() {
            out.push((name, value));
        }
        text = rest;
    }
}

/// A backslash hides itself or a quote; before anything else it stays.
fn quoted(text: &[u8]) -> Option<(Vec<u8>, &[u8])> {
    let mut out = Vec::new();
    let mut at = 0;
    loop {
        match *text.get(at)? {
            b'"' => return Some((out, &text[at + 1..])),
            b'\\' if matches!(text.get(at + 1), Some(b'"' | b'\\')) => {
                out.push(text[at + 1]);
                at += 1;
            }
            byte if is_visible(byte) => out.push(byte),
            _ => return None,
        }
        at += 1;
    }
}

/// `charset'language'value`. Only whether the value is empty matters here, so it
/// is not decoded; a character set nobody uses for names is not known.
fn extended(text: &[u8]) -> Option<(Vec<u8>, &[u8])> {
    const CHARSETS: [&[u8]; 6] = [
        b"utf-8",
        b"utf8",
        b"iso-8859-1",
        b"latin1",
        b"us-ascii",
        b"windows-1252",
    ];
    let quote = |text: &[u8]| memchr::memchr(b'\'', text);
    let (charset, rest) = text.split_at(quote(text)?);
    let rest = &rest[1..];
    let rest = &rest[quote(rest)? + 1..];
    let mut at = 0;
    while let Some(byte) = rest.get(at) {
        let hex = |i: usize| rest.get(i).is_some_and(u8::is_ascii_hexdigit);
        match byte {
            b'%' if hex(at + 1) && hex(at + 2) => at += 3,
            b'%' => return None,
            byte if byte.is_ascii_alphanumeric() || b"!#$&+-.^_`|~".contains(byte) => at += 1,
            _ => break,
        }
    }
    let known = CHARSETS.iter().any(|c| charset.eq_ignore_ascii_case(c));
    (known && !rest.is_empty()).then(|| (rest[..at].to_vec(), &rest[at..]))
}

#[cfg(test)]
mod tests {
    use super::{Picture, Refused, is_nameless, params, read_form};

    fn read(body: &str) -> Result<Option<Picture>, Refused> {
        read_form("multipart/form-data; boundary=x", body.as_bytes(), "avatar")
    }

    const HEAD: &str = "--x\r\nContent-Disposition: form-data; name=\"avatar\"; \
                        filename=\"a.png\"\r\nContent-Type: image/png\r\n\r\n";

    #[test]
    fn one_picture_is_taken() {
        let picture = |bytes: &str| {
            Ok(Some(Picture {
                kind: "image/png".to_owned(),
                bytes: bytes.as_bytes().to_vec(),
            }))
        };
        assert_eq!(
            read(&format!("{HEAD}P\r\nG\r\n--x--\r\n")),
            picture("P\r\nG")
        );
        assert_eq!(read(&format!("before\r\n{HEAD}\r\n--x--")), picture(""));
    }

    #[test]
    fn everything_else_is_refused() {
        let code = |body: String| read(&body).err().and_then(|refused| refused.1);
        let many = format!("{HEAD}P\r\n{HEAD}P\r\n--x--");
        assert_eq!(code(many), Some("LIMIT_FILE_COUNT"));
        let large = format!("{HEAD}{}\r\n--x--", "p".repeat(300 * 1024 + 1));
        assert_eq!(code(large), Some("LIMIT_FILE_SIZE"));
        let skipped = "--x\r\nA: b\r\n\r\n1\r\n--x\r\nA: b\r\n\r\n2\r\n--x--";
        assert_eq!(code(skipped.to_owned()), Some("LIMIT_PART_COUNT"));
        let twice = format!("{HEAD}P\r\n--x--\r\n{HEAD}P\r\n--x--");
        assert_eq!(code(twice), Some("LIMIT_PART_COUNT"));
        let after = |text: &str| read(&format!("--x--\r\n--x\r\n\r\n--x\r\n{text}"));
        let bad = Err(Refused::text("Malformed part header"));
        assert_eq!(after("A: b"), bad);
        assert_eq!(after("A: b\r\n\r\nc"), Ok(None));
        assert_eq!(after(""), Ok(None));
        let cut = Err(Refused::text("Unexpected end of form"));
        assert_eq!(read(&format!("{HEAD}P")), cut);
        assert_eq!(read("--x--"), Ok(None));
    }

    #[test]
    fn parameters_are_read_as_busboy_reads_them() {
        let read = |text: &str| params(text.as_bytes(), true);
        let one = |name: &str, value: &str| Some(vec![(name.to_owned(), value.into())]);
        assert_eq!(read("; A=\"b\\\"c\\d\""), one("a", "b\"c\\d"));
        assert_eq!(read(";a=1 ;a=2"), one("a", "1"));
        assert_eq!(read("; a*=UTF-8'en'%41b"), one("a*", "%41b"));
        for bad in [
            "a",
            ";",
            "; a",
            "; a=",
            "; a=\"b",
            "; a*=utf-8''%4",
            "; a*=x''b",
        ] {
            assert_eq!(read(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_folder_is_not_a_file() {
        for (path, nameless) in [
            ("a/", true),
            ("a\\..", true),
            ("a/b", false),
            ("..b", false),
        ] {
            assert_eq!(is_nameless(path.as_bytes()), nameless, "{path}");
        }
    }
}
