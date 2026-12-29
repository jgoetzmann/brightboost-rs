//! A plain HTTP/1.1 client that shows exactly what came over the wire. Libraries normalise paths,
//! merge headers and undo compression; each of those would hide a difference.
use std::io::Read as _;

use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpStream,
};

use crate::Result;

#[derive(Debug, Clone, Default)]
pub struct Request {
    pub method: String,
    pub target: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
}

#[derive(Debug, Clone, Default)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    /// The body with only the transfer framing removed; still compressed if it was.
    pub body: Vec<u8>,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// The body as the client's program sees it.
    pub fn decoded(&self) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        match self.header("content-encoding") {
            None | Some("identity") => out.clone_from(&self.body),
            _ if self.body.is_empty() => {}
            Some("gzip") => {
                flate2::read::MultiGzDecoder::new(&self.body[..]).read_to_end(&mut out)?;
            }
            Some("deflate") => {
                flate2::read::ZlibDecoder::new(&self.body[..]).read_to_end(&mut out)?;
            }
            Some("br") => {
                brotli_decompressor::Decompressor::new(&self.body[..], 4096)
                    .read_to_end(&mut out)?;
            }
            Some(other) => return Err(format!("unknown content-encoding {other}").into()),
        }
        Ok(out)
    }
}

/// One keep-alive connection, as a browser would hold.
pub struct Client {
    address: String,
    connection: Option<BufReader<TcpStream>>,
}

impl Client {
    pub fn new(address: impl Into<String>) -> Self {
        Self {
            address: address.into(),
            connection: None,
        }
    }

    pub fn address(&self) -> &str {
        &self.address
    }

    pub async fn send(&mut self, request: &Request) -> Result<Response> {
        let wire = encode(request);
        if let Some(open) = self.connection.take()
            && let Some(answer) = self.exchange(open, request, &wire).await?
        {
            return Ok(answer);
        }
        // No connection, or the server closed an idle one before reading anything.
        let stream = TcpStream::connect(&self.address).await?;
        stream.set_nodelay(true)?;
        self.exchange(BufReader::new(stream), request, &wire)
            .await?
            .ok_or_else(|| {
                format!("{} closed the connection without answering", self.address).into()
            })
    }

    /// `None` when the connection turned out to be dead before the first byte of an answer.
    async fn exchange(
        &mut self,
        mut connection: BufReader<TcpStream>,
        request: &Request,
        wire: &[u8],
    ) -> Result<Option<Response>> {
        if connection.get_mut().write_all(wire).await.is_err() {
            return Ok(None);
        }
        match connection.fill_buf().await {
            Ok([]) | Err(_) => return Ok(None),
            Ok(_) => {}
        }
        let (response, reusable) = read_response(&mut connection, request.method == "HEAD").await?;
        if reusable {
            self.connection = Some(connection);
        }
        Ok(Some(response))
    }
}

fn encode(request: &Request) -> Vec<u8> {
    let mut head = format!("{} {} HTTP/1.1\r\n", request.method, request.target);
    for (name, value) in &request.headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    if let Some(body) = &request.body
        && !request.headers.iter().any(|(n, _)| {
            n.eq_ignore_ascii_case("content-length") || n.eq_ignore_ascii_case("transfer-encoding")
        })
    {
        head.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    head.push_str("\r\n");
    let mut wire = head.into_bytes();
    wire.extend_from_slice(request.body.as_deref().unwrap_or_default());
    wire
}

/// Reads the start line and headers of a message.
pub async fn read_head(
    stream: &mut BufReader<TcpStream>,
) -> Result<(String, Vec<(String, String)>)> {
    let mut line = Vec::new();
    let mut lines = Vec::new();
    loop {
        line.clear();
        if stream.read_until(b'\n', &mut line).await? == 0 {
            return Err("the connection closed inside the headers".into());
        }
        let text = String::from_utf8_lossy(&line)
            .trim_end_matches(['\r', '\n'])
            .to_owned();
        if text.is_empty() {
            break;
        }
        lines.push(text);
    }
    let mut lines = lines.into_iter();
    let start = lines.next().ok_or("empty message")?;
    let headers = lines
        .map(|l| match l.split_once(':') {
            Some((n, v)) => (n.to_owned(), v.trim().to_owned()),
            None => (l, String::new()),
        })
        .collect();
    Ok((start, headers))
}

pub fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

/// Reads a body framed by `Transfer-Encoding` or `Content-Length`; `None` if it has neither.
pub async fn read_framed(
    stream: &mut BufReader<TcpStream>,
    headers: &[(String, String)],
) -> Result<Option<Vec<u8>>> {
    let mut body = Vec::new();
    if header(headers, "transfer-encoding").is_some_and(|v| v.eq_ignore_ascii_case("chunked")) {
        loop {
            let mut size = String::new();
            stream.read_line(&mut size).await?;
            let size = usize::from_str_radix(size.trim(), 16)
                .map_err(|_| format!("bad chunk size {size:?}"))?;
            let start = body.len();
            body.resize(start + size, 0);
            stream.read_exact(&mut body[start..]).await?;
            let mut end = [0; 2];
            stream.read_exact(&mut end).await?;
            if size == 0 {
                return Ok(Some(body));
            }
        }
    }
    let Some(length) = header(headers, "content-length") else {
        return Ok(None);
    };
    body.resize(length.parse()?, 0);
    stream.read_exact(&mut body).await?;
    Ok(Some(body))
}

pub async fn read_response(
    stream: &mut BufReader<TcpStream>,
    head_request: bool,
) -> Result<(Response, bool)> {
    let (start, headers) = read_head(stream).await?;
    let status: u16 = start
        .split(' ')
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| format!("bad status line {start:?}"))?;
    let mut reusable =
        !header(&headers, "connection").is_some_and(|v| v.eq_ignore_ascii_case("close"));
    let body = if head_request || status == 204 || status == 304 {
        Vec::new()
    } else if let Some(body) = read_framed(stream, &headers).await? {
        body
    } else {
        reusable = false;
        let mut body = Vec::new();
        stream.read_to_end(&mut body).await?;
        body
    };
    Ok((
        Response {
            status,
            headers,
            body,
        },
        reusable,
    ))
}

/// Writes a response with the framing the parsed one had.
pub fn encode_response(response: &Response, head_request: bool) -> Vec<u8> {
    let mut out = format!("HTTP/1.1 {} X\r\n", response.status).into_bytes();
    let chunked = header(&response.headers, "transfer-encoding").is_some();
    for (name, value) in &response.headers {
        let value = if name.eq_ignore_ascii_case("content-length") && !head_request {
            response.body.len().to_string()
        } else {
            value.clone()
        };
        out.extend_from_slice(format!("{name}: {value}\r\n").as_bytes());
    }
    out.extend_from_slice(b"\r\n");
    if head_request || matches!(response.status, 204 | 304) {
        return out;
    }
    if chunked {
        if !response.body.is_empty() {
            out.extend_from_slice(format!("{:x}\r\n", response.body.len()).as_bytes());
            out.extend_from_slice(&response.body);
            out.extend_from_slice(b"\r\n");
        }
        out.extend_from_slice(b"0\r\n\r\n");
    } else {
        out.extend_from_slice(&response.body);
    }
    out
}
