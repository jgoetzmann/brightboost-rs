//! While both servers run, what this one does not own goes to Node untouched.
//! Removed with Node (docs/port/PLAN.md, step 4).

use axum::body::Body;
use axum::http::request::Parts;
use axum::http::uri::{Authority, Scheme};
use axum::http::{HeaderMap, HeaderValue, Request, Uri, header};
use axum::response::Response;
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::TokioExecutor;

use super::encode;
use super::reply::Reply;

/// The app-wide limiter's policy. This server counts it for both.
const SHARED_POLICY: &str = "1000;w=900";
const RATE_LIMIT_HEADERS: [&str; 5] = [
    "ratelimit-policy",
    "ratelimit-limit",
    "ratelimit-remaining",
    "ratelimit-reset",
    "retry-after",
];

#[derive(Debug)]
pub struct Upstream {
    authority: Authority,
    client: Client<HttpConnector, Body>,
}

impl Upstream {
    pub fn new(url: &str) -> Result<Self, String> {
        let uri: Uri = url.parse().map_err(|e| format!("NODE_UPSTREAM: {e}"))?;
        if uri.scheme() != Some(&Scheme::HTTP) {
            return Err("NODE_UPSTREAM must be an http:// address".to_owned());
        }
        let authority = uri
            .authority()
            .cloned()
            .ok_or("NODE_UPSTREAM has no host")?;
        let mut connector = HttpConnector::new();
        connector.set_nodelay(true);
        let client = Client::builder(TokioExecutor::new()).build(connector);
        Ok(Self { authority, client })
    }

    pub async fn forward(&self, parts: &Parts, ip: &str, body: Body, out: &HeaderMap) -> Response {
        let mut request = Request::new(body);
        *request.method_mut() = parts.method.clone();
        *request.headers_mut() = parts.headers.clone();
        for hop in [
            header::CONNECTION,
            header::TRANSFER_ENCODING,
            header::UPGRADE,
        ] {
            request.headers_mut().remove(hop);
        }
        // Node trusts one hop too. It must read the client, not this server.
        if !parts.headers.contains_key("x-forwarded-for")
            && let Ok(ip) = HeaderValue::from_str(ip)
        {
            request.headers_mut().insert("x-forwarded-for", ip);
        }
        let target = parts.uri.path_and_query().map_or("/", |p| p.as_str());
        let uri = Uri::builder()
            .scheme(Scheme::HTTP)
            .authority(self.authority.clone())
            .path_and_query(target)
            .build();
        let Ok(uri) = uri else {
            return encode::finish(
                &parts.method,
                &parts.headers,
                out.clone(),
                Reply::empty(400),
            );
        };
        *request.uri_mut() = uri;
        match self.client.request(request).await {
            Ok(response) => {
                let mut response = response.map(Body::new);
                merge(response.headers_mut(), out);
                response
            }
            Err(error) => {
                eprintln!("Node did not answer: {error}");
                let reply = Reply::error(502, "bad_gateway");
                encode::finish(&parts.method, &parts.headers, out.clone(), reply)
            }
        }
    }
}

/// Node's headers stand, but for the hop's own and the count kept here.
fn merge(headers: &mut HeaderMap, out: &HeaderMap) {
    for hop in ["connection", "keep-alive", "transfer-encoding"] {
        headers.remove(hop);
    }
    if headers
        .get("ratelimit-policy")
        .is_some_and(|p| p == SHARED_POLICY)
    {
        for name in RATE_LIMIT_HEADERS {
            if let Some(value) = out.get(name) {
                headers.insert(name, value.clone());
            }
        }
    }
}
