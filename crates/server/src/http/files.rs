//! The client's built files. Which file an address gets follows the nginx that
//! stood before Node (`docs/nginx.conf` in the commit `node-final`): the build
//! writes a page for each public address, one empty page for the app, and one for
//! an address that is wrong. How a file is sent (conditions, ranges) follows
//! `express.static` (send 0.19).
//!
//! The folder is read once, at the start: a release never changes it. A request
//! is looked up in that list and nowhere else, so no path can lead out of the
//! folder. Compressed forms are made by [`pack`] when the image is built.

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

use axum::http::{HeaderMap, HeaderValue, header};
use bytes::BytesMut;
use http_body_util::channel::Channel;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc2822;
use time::macros::format_description;
use tokio::io::{AsyncReadExt, AsyncSeekExt};

use super::encode::{self, Encoding};
use super::policy;
use super::reply::{Content, Reply};
use crate::js::decode_uri_component;

/// Where the client is built, seen from where the server starts.
pub const FOLDER: &str = "dist";
/// Holds the compressed forms, below the folder. Never served by name.
const PACKED: &str = ".packed";
const INDEX: &str = "index.html";
/// The page without content in which the app starts, and the page for a wrong
/// address. Neither has an address of its own.
const SHELL: &str = "app-shell.html";
const MISSING: &str = "404.html";
/// Everything below these is a page of the app.
const APP: [&str; 4] = ["admin", "pathways", "student", "teacher"];
/// So are these, but nothing below them.
const APP_PAGES: [&str; 11] = [
    "arena",
    "avatar",
    "class-login",
    "forgot-password",
    "home-access/accept",
    "login",
    "modules",
    "reset-password",
    "signup",
    "student-login",
    "teacher-login",
];
/// An address that has moved, and where to.
const MOVED: (&str, &str) = ("teachers", "/for-teachers");
/// Endings that are never a page.
const NO_PAGES: [&str; 7] = ["css", "gif", "ico", "jpeg", "jpg", "js", "png"];
/// Vite puts a hash of what is in a file into its name here, so a name never
/// gets another content and nobody has to ask again.
const HASHED: &str = "assets/";
const FOREVER: &str = "public, max-age=31536000, immutable";
/// Asks whether the file is still the same, which takes a short answer.
const ASK_AGAIN: &str = "public, max-age=0";
/// What is read, and held for a slow client, at a time.
const CHUNK: usize = 64 * 1024;
/// Chunks read ahead of the network.
const AHEAD: usize = 2;

/// The type of each ending, as mime 1.6 knows them, for what a client is made of.
const TYPES: [(&str, &str); 44] = [
    ("aac", "audio/x-aac"),
    ("bmp", "image/bmp"),
    ("css", "text/css; charset=UTF-8"),
    ("csv", "text/csv; charset=UTF-8"),
    ("eot", "application/vnd.ms-fontobject"),
    ("flac", "audio/x-flac"),
    ("gif", "image/gif"),
    ("gz", "application/gzip"),
    ("htm", "text/html; charset=UTF-8"),
    ("html", "text/html; charset=UTF-8"),
    ("ico", "image/x-icon"),
    ("jpeg", "image/jpeg"),
    ("jpg", "image/jpeg"),
    ("js", "application/javascript; charset=UTF-8"),
    ("json", "application/json; charset=UTF-8"),
    ("m4a", "audio/mp4"),
    ("map", "application/json; charset=UTF-8"),
    ("markdown", "text/markdown; charset=UTF-8"),
    ("md", "text/markdown; charset=UTF-8"),
    ("mjs", "application/javascript; charset=UTF-8"),
    ("mov", "video/quicktime"),
    ("mp3", "audio/mpeg"),
    ("mp4", "video/mp4"),
    ("oga", "audio/ogg"),
    ("ogg", "audio/ogg"),
    ("ogv", "video/ogg"),
    ("otf", "font/otf"),
    ("pdf", "application/pdf"),
    ("png", "image/png"),
    ("svg", "image/svg+xml"),
    ("ttf", "font/ttf"),
    ("txt", "text/plain; charset=UTF-8"),
    ("unityweb", "application/vnd.unity"),
    ("vtt", "text/vtt; charset=UTF-8"),
    ("wasm", "application/wasm"),
    ("wav", "audio/wav"),
    ("webm", "video/webm"),
    ("webmanifest", "application/manifest+json"),
    ("webp", "image/webp"),
    ("woff", "font/woff"),
    ("woff2", "font/woff2"),
    ("xhtml", "application/xhtml+xml"),
    ("xml", "application/xml"),
    ("zip", "application/zip"),
];
/// Anything else.
const UNKNOWN: &str = "application/octet-stream";

fn type_of(path: &str) -> &'static str {
    let ending = path.rsplit(['.', '/']).next().unwrap_or_default();
    let ending = ending.to_ascii_lowercase();
    let known = TYPES.binary_search_by_key(&ending.as_str(), |(ending, _)| ending);
    known.map_or(UNKNOWN, |i| TYPES[i].1)
}

/// The forms [`pack`] makes, and how it calls their files.
const FORMS: [(Encoding, &str); 2] = [(Encoding::Brotli, "br"), (Encoding::Gzip, "gz")];

/// A place on the disk, and how many bytes are there.
type Stored = (PathBuf, u64);

/// A file, or a part of it, on its way out.
#[derive(Debug)]
pub struct Sent {
    file: Arc<File>,
    /// Which of [`FORMS`]; nothing for the file as it is.
    form: Option<usize>,
    start: u64,
    pub length: u64,
}

impl Sent {
    pub fn kind(&self) -> HeaderValue {
        self.file.kind.clone()
    }

    /// The whole file in this encoding, if it was packed. A part is never packed.
    pub fn packed(&self, encoding: Encoding) -> Option<Self> {
        let form = FORMS.iter().position(|(form, _)| *form == encoding)?;
        let (_, length) = self.file.packed[form].as_ref()?;
        (self.length == self.file.size).then(|| Self {
            file: self.file.clone(),
            form: Some(form),
            start: 0,
            length: *length,
        })
    }

    fn path(&self) -> &Path {
        let packed = self.form.and_then(|form| self.file.packed[form].as_ref());
        packed.map_or(&self.file.path, |(path, _)| path)
    }

    /// Reads while the client takes. A file that ends early ends the connection,
    /// so that nobody takes half of it for the whole.
    pub fn body(self) -> Channel<bytes::Bytes, io::Error> {
        let (mut to_client, body) = Channel::new(AHEAD);
        tokio::spawn(async move {
            let read = async {
                let mut file = tokio::fs::File::open(self.path()).await?;
                if self.start > 0 {
                    file.seek(io::SeekFrom::Start(self.start)).await?;
                }
                let mut left = self.length;
                while left > 0 {
                    let mut chunk = BytesMut::with_capacity(CHUNK);
                    let n = (&mut file).take(left).read_buf(&mut chunk).await?;
                    if n == 0 {
                        return Err(io::ErrorKind::UnexpectedEof.into());
                    }
                    left -= n as u64;
                    if to_client.send_data(chunk.freeze()).await.is_err() {
                        break;
                    }
                }
                Ok(())
            };
            if let Err(error) = read.await {
                eprintln!("[files] {}: {error}", self.path().display());
                to_client.abort(error);
            }
        });
        body
    }
}

#[derive(Debug)]
struct File {
    path: PathBuf,
    size: u64,
    kind: HeaderValue,
    kept: &'static str,
    etag: String,
    /// In seconds, which is all that `Last-Modified` can say.
    modified: i64,
    last_modified: HeaderValue,
    packed: [Option<Stored>; FORMS.len()],
}

impl File {
    fn read(folder: &Path, name: &str, about: &fs::Metadata) -> Result<Self, String> {
        const NANOS_PER_MS: u128 = 1_000_000;
        let odd = |e: &dyn std::fmt::Display| format!("{name}: {e}");
        let since = about.modified().map_err(|e| odd(&e))?;
        let since = since.duration_since(UNIX_EPOCH).map_err(|e| odd(&e))?;
        // Node rounds to the nearest.
        let ms = (since.as_nanos() + NANOS_PER_MS / 2) / NANOS_PER_MS;
        let modified = i64::try_from(ms / 1000).map_err(|e| odd(&e))?;
        let date = OffsetDateTime::from_unix_timestamp(modified)
            .map_err(|e| odd(&e))?
            .format(format_description!(
                "[weekday repr:short], [day] [month repr:short] [year] [hour]:[minute]:[second] GMT"
            ))
            .map_err(|e| odd(&e))?;
        let packed = FORMS.map(|(_, ending)| {
            let path = folder.join(PACKED).join(format!("{name}.{ending}"));
            let size = fs::metadata(&path).ok()?.len();
            Some((path, size))
        });
        Ok(Self {
            path: folder.join(name),
            size: about.len(),
            kind: HeaderValue::from_static(type_of(name)),
            kept: if name.starts_with(HASHED) {
                FOREVER
            } else {
                ASK_AGAIN
            },
            etag: format!("W/\"{:x}-{ms:x}\"", about.len()),
            modified,
            last_modified: HeaderValue::from_str(&date).map_err(|e| odd(&e))?,
            packed,
        })
    }

    /// `send`: the conditions, the range, then the file.
    fn send(self: &Arc<Self>, request: &HeaderMap, so_far: &HeaderMap) -> Reply {
        let asked = Asked {
            request,
            file: self,
        };
        let mut reply = if asked.is_refused() {
            self.error(412, "Precondition Failed")
        } else if asked.is_fresh() {
            Reply::empty(304).without(header::CONTENT_LENGTH)
        } else {
            match asked.range() {
                Range::Whole => self.part(200, 0, self.size),
                Range::Part(start, end) => {
                    let range = format!("bytes {start}-{end}/{}", self.size);
                    self.part(206, start, end - start + 1)
                        .header(header::CONTENT_RANGE, &range)
                }
                Range::Outside => self
                    .error(416, "Range Not Satisfiable")
                    .header(header::CONTENT_RANGE, &format!("bytes */{}", self.size)),
            }
        };
        reply = reply
            .header(header::ACCEPT_RANGES, "bytes")
            .header(header::ETAG, &self.etag);
        let modified = Some(self.last_modified.clone());
        reply.headers.push((header::LAST_MODIFIED, modified));
        if !so_far.contains_key(header::CACHE_CONTROL) {
            reply = reply.header(header::CACHE_CONTROL, self.kept);
        }
        reply
    }

    fn part(self: &Arc<Self>, status: u16, start: u64, length: u64) -> Reply {
        let sent = Sent {
            file: self.clone(),
            form: None,
            start,
            length,
        };
        Reply::new(status, Content::File(sent))
    }

    /// `res.status(…).json({ error })` keeps the type the file had set.
    fn error(&self, status: u16, message: &str) -> Reply {
        let kind = self.kind.to_str().unwrap_or(UNKNOWN);
        let kind = kind.split(';').next().unwrap_or(kind);
        Reply::error(status, message)
            .header(header::CONTENT_TYPE, &format!("{kind}; charset=utf-8"))
    }
}

enum Range {
    Whole,
    /// First and last byte.
    Part(u64, u64),
    Outside,
}

/// A request that may name what the client has already.
struct Asked<'a> {
    request: &'a HeaderMap,
    file: &'a File,
}

/// An HTTP date in seconds. Browsers send back the one they were given.
fn seconds(date: &str) -> Option<i64> {
    let date = date.replace("GMT", "+0000");
    let date = OffsetDateTime::parse(&date, &Rfc2822).ok()?;
    Some(date.unix_timestamp())
}

impl Asked<'_> {
    fn get(&self, name: header::HeaderName) -> Option<&str> {
        let value = self.request.get(name)?.to_str().ok()?;
        Some(value).filter(|v| !v.is_empty())
    }

    /// The client wants the file only as it knows it, and it has changed.
    fn is_refused(&self) -> bool {
        if let Some(known) = self.get(header::IF_MATCH) {
            return known != "*" && !encode::names(known, &self.file.etag);
        }
        let since = self.get(header::IF_UNMODIFIED_SINCE).and_then(seconds);
        since.is_some_and(|since| self.file.modified > since)
    }

    /// The client has it.
    fn is_fresh(&self) -> bool {
        let known = self.get(header::IF_NONE_MATCH);
        let since = self.get(header::IF_MODIFIED_SINCE);
        if known.is_none() && since.is_none() || encode::reloads(self.request) {
            return false;
        }
        known.is_none_or(|known| known == "*" || encode::names(known, &self.file.etag))
            && since.is_none_or(|since| seconds(since).is_some_and(|s| self.file.modified <= s))
    }

    /// range-parser 1.2, with ranges that touch made one. Of several that are
    /// left, none is served.
    fn range(&self) -> Range {
        let asked = self.get(header::RANGE).map(|r| r.trim_start_matches(' '));
        let Some(asked) = asked.and_then(|r| r.strip_prefix("bytes=")) else {
            return Range::Whole;
        };
        let size = self.file.size;
        let mut ranges: Vec<(u64, u64)> = asked
            .split(',')
            .filter_map(|range| {
                let mut ends = range.split('-').map(|n| n.trim().parse::<u64>().ok());
                let (start, end) = (ends.next()?, ends.next().flatten());
                let last = size.checked_sub(1)?;
                let (start, end) = match (start, end) {
                    (Some(start), end) => (start, end.unwrap_or(last).min(last)),
                    (None, end) => (size.checked_sub(end?)?, last),
                };
                (start <= end).then_some((start, end))
            })
            .collect();
        ranges.sort_unstable();
        ranges.dedup_by(|next, one| {
            let touches = next.0 <= one.1 + 1;
            if touches {
                one.1 = one.1.max(next.1);
            }
            touches
        });
        // The part continues what the client has only if the file is still the same.
        let same = self.get(header::IF_RANGE).is_none_or(|known| {
            if known.contains('"') {
                known.contains(&self.file.etag)
            } else {
                seconds(known).is_some_and(|s| self.file.modified <= s)
            }
        });
        match ranges[..] {
            _ if !same => Range::Whole,
            [] => Range::Outside,
            [(start, end)] => Range::Part(start, end),
            _ => Range::Whole,
        }
    }
}

/// Every file below the folder, by its path from there.
#[derive(Debug)]
pub struct Files {
    files: HashMap<String, Arc<File>>,
    shell: Arc<File>,
    missing: Arc<File>,
    policy: String,
}

enum Found<'a> {
    File(&'a Arc<File>),
    Moved(&'static str),
    Nothing,
}

/// Calls `each` with the path of every file from the folder, `.packed` left out.
fn walk(
    folder: &Path,
    below: &str,
    each: &mut dyn FnMut(&str) -> io::Result<()>,
) -> io::Result<()> {
    for entry in fs::read_dir(folder.join(below))? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if below.is_empty() && name == PACKED {
            continue;
        }
        let path = if below.is_empty() {
            name.to_owned()
        } else {
            format!("{below}/{name}")
        };
        if fs::metadata(entry.path())?.is_dir() {
            walk(folder, &path, each)?;
        } else {
            each(&path)?;
        }
    }
    Ok(())
}

impl Files {
    /// `None` if there is no client: the server then only answers the API.
    pub fn open(folder: &Path) -> Result<Option<Self>, String> {
        if !folder.join(INDEX).exists() {
            return Ok(None);
        }
        let mut files = HashMap::new();
        let mut scripts = BTreeSet::new();
        walk(folder, "", &mut |name| {
            let path = folder.join(name);
            let file = File::read(folder, name, &fs::metadata(&path)?).map_err(io::Error::other)?;
            files.insert(name.to_owned(), Arc::new(file));
            if [INDEX, SHELL, MISSING]
                .iter()
                .any(|page| name.ends_with(page))
            {
                scripts.extend(policy::inline_scripts(&fs::read_to_string(path)?));
            }
            Ok(())
        })
        .map_err(|e| format!("{}: {e}", folder.display()))?;
        let page = |name: &str| {
            let page = files.get(name).cloned();
            page.ok_or_else(|| format!("{}/{name} is missing: `npm run build`", folder.display()))
        };
        Ok(Some(Self {
            shell: page(SHELL)?,
            missing: page(MISSING)?,
            policy: policy::client(&scripts.into_iter().collect::<Vec<_>>()),
            files,
        }))
    }

    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    fn find(&self, path: &str) -> Found<'_> {
        let Some((name, is_folder)) = clean(path) else {
            return Found::Nothing;
        };
        let file = |name: &str| self.files.get(name);
        let last = name.rsplit('/').next().unwrap_or_default();
        if name == MOVED.0 {
            return Found::Moved(MOVED.1);
        }
        if last.starts_with('.') || [SHELL, MISSING].contains(&name.as_str()) {
            return Found::Nothing;
        }
        let ending = last.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
        let is_page = is_folder || !ending.is_some_and(|e| NO_PAGES.contains(&e.as_str()));
        let page = || match name.as_str() {
            "" => file(INDEX),
            name => file(&format!("{name}/{INDEX}")),
        };
        let app = || {
            let first = name.split('/').next().unwrap_or_default();
            APP.contains(&first) || APP_PAGES.contains(&name.as_str())
        };
        let found = is_page.then(page).flatten();
        let found = found.or_else(|| file(&name).filter(|_| !is_folder));
        let found = found.or_else(|| (is_page && app()).then_some(&self.shell));
        found.map_or(Found::Nothing, Found::File)
    }

    /// What a GET or HEAD that no route takes is answered with.
    pub fn answer(
        &self,
        path: &str,
        query: Option<&str>,
        request: &HeaderMap,
        so_far: &HeaderMap,
    ) -> Reply {
        if path == "/api" || path.starts_with("/api/") {
            return Reply::empty(404);
        }
        let reply = match self.find(path) {
            Found::File(file) => file.send(request, so_far),
            Found::Moved(to) => {
                let query = query.map(|q| format!("?{q}")).unwrap_or_default();
                return Reply::redirect(&format!("{to}{query}"));
            }
            Found::Nothing => {
                let page = self.missing.part(404, 0, self.missing.size);
                page.header(header::CACHE_CONTROL, ASK_AGAIN)
            }
        };
        reply.header(header::CONTENT_SECURITY_POLICY, &self.policy)
    }
}

/// The path from the client's folder that an address names, and whether it ends
/// like a folder. Nothing for one that leads out of it.
fn clean(path: &str) -> Option<(String, bool)> {
    let decoded = decode_uri_component(path)?;
    let mut parts: Vec<&str> = Vec::new();
    for part in decoded.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    Some((parts.join("/"), decoded.ends_with('/')))
}

/// Compresses what is worth it, once and as small as it gets: a Unity game's code
/// is 32 MB, and Node compressed it for every player. Returns what it did.
pub fn pack(folder: &Path) -> Result<String, String> {
    let odd = |e: io::Error| format!("{}: {e}", folder.display());
    let mut names = Vec::new();
    walk(folder, "", &mut |name| {
        let size = fs::metadata(folder.join(name))?.len();
        if encode::is_worth_it(&HeaderValue::from_static(type_of(name)), size) {
            names.push((size, name.to_owned()));
        }
        Ok(())
    })
    .map_err(odd)?;
    // The large ones first, so that no thread is left alone with one at the end.
    names.sort_unstable();
    let count = names.len();
    let work = Mutex::new((names, [0_u64; 3]));
    let next = || work.lock().ok()?.0.pop();
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(|| -> io::Result<()> {
                    while let Some((size, name)) = next() {
                        let body = fs::read(folder.join(&name))?;
                        let mut sizes = [size, 0, 0];
                        for (i, (form, ending)) in FORMS.into_iter().enumerate() {
                            let path = folder.join(PACKED).join(format!("{name}.{ending}"));
                            fs::create_dir_all(path.parent().unwrap_or(folder))?;
                            let packed = encode::smallest(form, &body)?;
                            fs::File::create(path)?.write_all(&packed)?;
                            sizes[i + 1] = packed.len() as u64;
                        }
                        if let Ok(mut work) = work.lock() {
                            for (sum, size) in work.1.iter_mut().zip(sizes) {
                                *sum += size;
                            }
                        }
                    }
                    Ok(())
                })
            })
            .collect();
        workers.into_iter().try_for_each(|worker| {
            worker
                .join()
                .unwrap_or_else(|_| Err(io::Error::other("a thread stopped")))
        })
    })
    .map_err(odd)?;
    let [plain, brotli, gzip] = work.into_inner().map_err(|e| e.to_string())?.1;
    Ok(format!(
        "{count} files: {plain} bytes, {brotli} as brotli, {gzip} as gzip"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endings_are_sorted_for_the_search() {
        assert!(TYPES.is_sorted_by_key(|(ending, _)| ending));
        assert_eq!(type_of("a/b.JS"), "application/javascript; charset=UTF-8");
        assert_eq!(type_of("png"), "image/png");
        assert_eq!(type_of("a.png/b"), UNKNOWN);
    }
}
