//! One request through the stages `backend/src/server.ts` puts it through, in
//! the same order: headers, limits, CORS, body, session, route.

use std::net::IpAddr;
use std::sync::Arc;

use axum::body::Body;
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, Request, header};
use axum::response::Response;

use crate::auth;
use crate::config::{Config, Mode};
use crate::db::{self, Db};
use crate::http::files::Files;
use crate::http::limit::{Limiter, Limits, client_ip, ip_key};
use crate::http::proxy::Upstream;
use crate::http::reply::{Reply, Stop, withhold_credentials};
use crate::http::route::{By, Guard, Params, Req, Route, SessionState, Table};
use crate::http::{body, encode, query};
use crate::js::{Obj, decode_uri_component};
use crate::ready::Ready;
use crate::routes::{self, Signals};
use crate::services::analytics::Analytics;
use crate::services::mail::Mailer;
use crate::services::modules::Modules;
use crate::services::outbound::Outbound;

#[derive(Debug)]
pub struct App {
    pub config: Config,
    pub db: Db,
    pub limits: Limits,
    pub ready: Ready,
    pub modules: Modules,
    pub signals: Signals,
    pub outbound: Outbound,
    pub analytics: Analytics,
    pub mail: Mailer,
    /// Routes that answer before the session is looked at.
    public: Table,
    private: Table,
    /// Helmet's headers, on every answer.
    security: HeaderMap,
    pub session_key: auth::SessionKey,
    upstream: Option<Upstream>,
    client: Option<Files>,
}

impl App {
    pub fn new(config: Config, db: Db) -> Result<Arc<Self>, String> {
        let upstream = config.upstream.as_deref().map(Upstream::new).transpose()?;
        let client = config.client.as_deref().map(Files::open).transpose()?;
        let client = client.flatten();
        if config.client.is_some() && client.is_none() {
            eprintln!("[WARN] SERVE_FRONTEND=true but dist/index.html missing; running API-only.");
        }
        let ours = |route: &Route| {
            // The client's first page is at the address that says "ok" without it.
            let hidden = client.is_some() && route.path == "/";
            !hidden
                && !config
                    .node_routes
                    .iter()
                    .any(|r| r == "*" || *r == format!("{} {}", route.method, route.path))
        };
        let outbound = Outbound::new()?;
        let (key, host) = (config.posthog_key.clone(), &config.posthog_host);
        Ok(Arc::new(Self {
            analytics: Analytics::new(key, host, outbound.clone()),
            mail: Mailer::new(&config.mail, config.mode == Mode::Production)?,
            outbound,
            limits: Limits::new(&config),
            ready: Ready::default(),
            modules: Modules::default(),
            signals: Signals::default(),
            public: Table::new(routes::public().into_iter().filter(ours)),
            private: Table::new(routes::private().into_iter().filter(ours)),
            security: security(config.mode),
            session_key: auth::session_key(&config.session_secret),
            upstream,
            client,
            db,
            config,
        }))
    }

    pub fn routes(&self) -> impl Iterator<Item = &Route> {
        self.public.routes().chain(self.private.routes())
    }
}

/// Helmet 8.1 as configured, and the Permissions-Policy. Outside production,
/// scripts may also be inline.
fn security(mode: Mode) -> HeaderMap {
    // Room for the headers a stage adds: a copy has as much, and need not grow.
    let mut out = HeaderMap::with_capacity(32);
    let headers = [
        ("content-security-policy", CSP),
        ("cross-origin-opener-policy", "same-origin"),
        ("cross-origin-resource-policy", "cross-origin"),
        ("origin-agent-cluster", "?1"),
        ("referrer-policy", "strict-origin-when-cross-origin"),
        (
            "strict-transport-security",
            "max-age=31536000; includeSubDomains; preload",
        ),
        ("x-content-type-options", "nosniff"),
        ("x-dns-prefetch-control", "off"),
        ("x-download-options", "noopen"),
        ("x-frame-options", "DENY"),
        ("x-permitted-cross-domain-policies", "none"),
        ("x-xss-protection", "0"),
        (
            "permissions-policy",
            "geolocation=(), microphone=(), camera=(), payment=(), usb=(), magnetometer=(), \
             accelerometer=(), gyroscope=()",
        ),
    ];
    out.extend(headers.map(|(name, value)| {
        let name = HeaderName::from_static(name);
        (name, HeaderValue::from_static(value))
    }));
    if mode != Mode::Production {
        let csp = CSP.replace("script-src 'self'", "script-src 'self' 'unsafe-inline'");
        if let Ok(csp) = HeaderValue::from_str(&csp) {
            out.insert(header::CONTENT_SECURITY_POLICY, csp);
        }
    }
    out
}

const CSP: &str = "default-src 'self';img-src 'self' data: cdn.gpteng.co api.dicebear.com \
    stub-bucket.s3.amazonaws.com quantumai.google;script-src 'self' cdn.gpteng.co \
    quantumai.google;style-src 'self' 'unsafe-inline';connect-src 'self' \
    cl-quantum-game.appspot.com;object-src 'none';frame-ancestors 'none';base-uri 'self';\
    form-action 'self';upgrade-insecure-requests;font-src 'self' https: data:;\
    script-src-attr 'none'";

/// Whether `app.use(mount, …)` sees this path.
fn under(mount: &str, path: &str) -> bool {
    let (mount, path) = (mount.as_bytes(), path.as_bytes());
    path.len() >= mount.len()
        && path[..mount.len()].eq_ignore_ascii_case(mount)
        && path.get(mount.len()).is_none_or(|b| *b == b'/')
}

fn no_cache(out: &mut HeaderMap) {
    out.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-store, no-cache, must-revalidate, proxy-revalidate"),
    );
    out.insert(header::PRAGMA, HeaderValue::from_static("no-cache"));
    out.insert(header::EXPIRES, HeaderValue::from_static("0"));
}

/// cors 2.8: `Err` for an origin nobody listed, which Express answers with 500.
fn cors(config: &Config, headers: &HeaderMap, out: &mut HeaderMap) -> Result<(), Stop> {
    let origin = headers.get(header::ORIGIN).filter(|o| !o.is_empty());
    if let Some(origin) = origin {
        if !config.origins.iter().any(|o| o == origin) {
            return Err(Stop::Unexpected(format!("CORS blocked origin: {origin:?}")));
        }
        out.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin.clone());
    }
    out.insert(header::VARY, HeaderValue::from_static("Origin"));
    out.insert(
        header::ACCESS_CONTROL_ALLOW_CREDENTIALS,
        HeaderValue::from_static("true"),
    );
    Ok(())
}

fn preflight(out: &mut HeaderMap) -> Reply {
    out.insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("GET,POST,PUT,PATCH,DELETE,OPTIONS"),
    );
    out.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static("Content-Type,Authorization"),
    );
    Reply::empty(204)
}

pub async fn handle(app: Arc<App>, peer: IpAddr, request: Request<Body>) -> Response {
    let (parts, body) = request.into_parts();
    let parts = Arc::new(parts);
    let mut out = app.security.clone();
    let ip = client_ip(&parts.headers, peer);
    match respond(&app, &parts, ip, body, &mut out).await {
        Ok(Passed::Answered(reply)) => encode::finish(&parts.method, &parts.headers, out, reply),
        Ok(Passed::Forwarded(response)) => response,
        Err(stop) => encode::finish(&parts.method, &parts.headers, out, stop.into()),
    }
}

enum Passed {
    Answered(Reply),
    Forwarded(Response),
}

async fn respond(
    app: &Arc<App>,
    parts: &Arc<Parts>,
    ip: String,
    body: Body,
    out: &mut HeaderMap,
) -> Result<Passed, Stop> {
    let (method, path) = (&parts.method, parts.uri.path());
    if under("/api", path) {
        app.limits.api.hit(&ip_key(&ip), db::now_ms(), out)?;
        no_cache(out);
    }
    // `app.options("*")` decodes every path before CORS or a route sees it.
    if decode_uri_component(path).is_none() {
        let message = format!("Failed to decode param '{path}'");
        return Err(Reply::error(400, &message).into());
    }
    cors(&app.config, &parts.headers, out)?;
    if *method == Method::OPTIONS {
        return Ok(Passed::Answered(preflight(out)));
    }
    let public = app.public.find(method, path);
    let private = match public {
        Some(_) => None,
        None => app.private.find(method, path),
    };
    // What lies below `/context` is counted here, so none of it is Node's.
    let upstream = app.upstream.as_ref().filter(|_| !under("/context", path));
    if let (None, None, Some(upstream)) = (&public, &private, upstream) {
        return Ok(Passed::Forwarded(
            upstream.forward(parts, &ip, body, out).await,
        ));
    }
    let mut upload = None;
    let body = body::read(&parts.headers, body, &mut upload).await?;
    let mut req = Req {
        app: app.clone(),
        params: Params::default(),
        query: parts.uri.query().map_or_else(Obj::new, query::parse),
        parts: parts.clone(),
        ip,
        body,
        upload: upload.into(),
        user: None,
        session: SessionState::default(),
    };
    // Its router counts every request below it, found or not.
    if under("/context", path) {
        let limiter = &app.limits.context;
        limiter.hit(&ip_key(&req.ip), db::now_ms(), out)?;
    }
    if let Some((route, params)) = public {
        req.params = params;
        return run(route, req, out).await.map(Passed::Answered);
    }

    let mut dev = false;
    req.user = auth::dev_user(&app.config, &parts.headers);
    if req.user.is_some() {
        dev = true;
        req.session.settle();
    } else if let Some(token) = auth::bearer(&parts.headers) {
        let now_s = db::now_ms() / 1000;
        let user = auth::verify(token, &app.session_key, now_s);
        req.user = Some(user.ok_or_else(auth::invalid_token)?);
    }
    let user = req.user.clone().filter(|_| !dev);
    let only_reads = private.as_ref().is_some_and(|(route, _)| route.only_reads);
    if let Some(user) = user.as_ref().filter(|_| !only_reads) {
        let live = auth::session_is_live(&app.db, user).await;
        req.session.judge(live)?;
    }
    let answer = match private {
        Some((route, params)) => {
            req.params = params;
            run(route, req, out).await
        }
        None => match &app.client {
            Some(client) if *method == Method::GET || *method == Method::HEAD => {
                client.answer(path, parts.uri.query(), &parts.headers, out)
            }
            _ => Err(Reply::not_found(method.as_str(), path).into()),
        },
    };
    let reply = answer.unwrap_or_else(Reply::from);
    let classroom = user.is_some_and(|u| u.is_classroom_session());
    Ok(Passed::Answered(if classroom {
        withhold_credentials(reply)
    } else {
        reply
    }))
}

/// The route's guards, then its handler.
async fn run(route: &Route, mut req: Req, out: &mut HeaderMap) -> Result<Reply, Stop> {
    let app = req.app.clone();
    let (session, user) = (req.session.clone(), req.user.clone());
    let limited = route
        .guards
        .iter()
        .any(|g| matches!(g, Guard::Limit(..) | Guard::LimitEither(..)));
    let before = (route.only_reads && limited).then(|| out.clone());
    let mut hits = Vec::new();
    let answer = async {
        let mut spend = |limiter: fn(&Limits) -> &Limiter, by: By, req: &Req| {
            let limiter = limiter(&app.limits);
            let key = match by {
                By::Ip => ip_key(&req.ip).into_owned(),
                By::Account => req.user.as_ref().map_or_else(
                    || "unauthenticated".to_owned(),
                    |u| format!("{}:{}", u.role.as_str(), u.id),
                ),
                By::Request(key) => key(req),
            };
            let spent = limiter.hit(&key, db::now_ms(), out);
            hits.push((limiter, key));
            spent
        };
        for guard in &route.guards {
            match *guard {
                Guard::Auth => {
                    req.user()?;
                }
                Guard::Role(role) => {
                    let user = req.user()?;
                    if user.role != role && !user.is_staff() {
                        return Err(Reply::error(403, "forbidden").into());
                    }
                }
                Guard::Staff => staff(&app, &req).await?,
                Guard::StudentRead(param) => {
                    let target = req.params.get(param);
                    match auth::may_read_student(&app.db, req.user()?, target).await {
                        Ok(true) => {}
                        Ok(false) => return Err(Reply::error(403, "forbidden").into()),
                        Err(error) => {
                            eprintln!("Authorization check failed: {error}");
                            return Err(Reply::error(500, "Internal server error").into());
                        }
                    }
                }
                Guard::Limit(limiter, by) => spend(limiter, by, &req)?,
                Guard::LimitEither(first, [one, other], by) => {
                    spend(if first(&req) { one } else { other }, by, &req)?;
                }
                Guard::Check(check) => check(&mut req)?,
            }
        }
        (route.handler)(req).await
    }
    .await;
    let mut reply = answer.unwrap_or_else(Reply::from);
    // Nothing leaves on the word of a token the database has not confirmed.
    if let Some(user) = user.filter(|_| !session.is_settled()) {
        let live = auth::session_is_live(&app.db, &user).await;
        if let Err(stop) = session.judge(live) {
            reply = stop.into();
        }
    }
    // An ended session is refused before the guards, so none of them counted it.
    let uncounted = session.is_refused();
    if let Some(before) = before.filter(|_| uncounted) {
        *out = before;
    }
    let succeeded = reply.status.as_u16() < 400;
    for (limiter, key) in hits {
        if uncounted || (succeeded && limiter.failures_only) {
            limiter.give_back(&key);
        }
    }
    Ok(reply)
}

/// #873: the role is read again for every staff call. The session check does it,
/// since it looks for an account with the token's role: it was made already, or a
/// route that only reads makes it before anything leaves. Only the development
/// user has had none.
async fn staff(app: &App, req: &Req) -> Result<(), Stop> {
    let user = req.user()?;
    if !user.is_staff() {
        return Err(Reply::error(403, "forbidden").into());
    }
    if auth::dev_user(&app.config, &req.parts.headers).is_none() {
        return Ok(());
    }
    match auth::is_staff_account(&app.db, &user.id).await {
        Ok(true) => Ok(()),
        Ok(false) => Err(Reply::error(403, "forbidden").into()),
        Err(error) => {
            eprintln!("Staff check failed: {error}");
            Err(Reply::error(500, "Internal server error").into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::under;

    #[test]
    fn the_api_prefix_is_a_whole_segment() {
        for yes in ["/api", "/api/", "/API/x", "/api//x"] {
            assert!(under("/api", yes), "{yes}");
        }
        for no in ["/", "/ap", "/apix", "/x/api", "/context"] {
            assert!(!under("/api", no), "{no}");
        }
    }
}
