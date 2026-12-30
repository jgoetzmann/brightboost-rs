//! The route table. Each route lists its guards in the order Express runs them.

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

use axum::http::Method;
use axum::http::request::Parts;
use futures_util::TryFutureExt;

use super::body::Upload;
use super::limit::{Limiter, Limits};
use super::reply::{Answer, Reply, Stop, Typed};
use crate::app::App;
use crate::auth::{self, Role, User};
use crate::db::Db;
use crate::js::{Js, Obj, decode_uri_component};

/// Path parameters, decoded.
#[derive(Clone, Debug, Default)]
pub struct Params(Vec<(&'static str, String)>);

impl Params {
    /// The parameter, or `""` for a name the route does not have.
    pub fn get(&self, name: &str) -> &str {
        self.0
            .iter()
            .find(|(n, _)| *n == name)
            .map_or("", |(_, v)| v.as_str())
    }
}

/// Whether the database has been asked about the token's session yet, and what
/// it said. The pipeline asks before an answer leaves if no handler did.
#[derive(Clone, Debug, Default)]
pub struct SessionState(Arc<AtomicU8>);

impl SessionState {
    const UNKNOWN: u8 = 0;
    const SETTLED: u8 = 1;
    const REFUSED: u8 = 2;

    pub fn settle(&self) {
        self.0.store(Self::SETTLED, Ordering::Release);
    }

    pub fn is_settled(&self) -> bool {
        self.0.load(Ordering::Acquire) != Self::UNKNOWN
    }

    pub fn is_refused(&self) -> bool {
        self.0.load(Ordering::Acquire) == Self::REFUSED
    }

    /// Takes the database's word, and stops unless the session is live.
    pub fn judge(&self, live: Result<bool, sqlx::Error>) -> Result<(), Stop> {
        let live = auth::require_live(live);
        let state = if live.is_ok() {
            Self::SETTLED
        } else {
            Self::REFUSED
        };
        self.0.store(state, Ordering::Release);
        live
    }
}

/// What a statement brings back: a row that may be missing, or a list that may be empty.
pub trait Found {
    fn any(&self) -> bool;
}

impl<T> Found for Option<T> {
    fn any(&self) -> bool {
        self.is_some()
    }
}

impl<T> Found for Vec<T> {
    fn any(&self) -> bool {
        !self.is_empty()
    }
}

/// `req`.
#[derive(Debug)]
pub struct Req {
    pub app: Arc<App>,
    pub params: Params,
    pub query: Obj,
    pub parts: Arc<Parts>,
    pub ip: String,
    pub body: Js,
    /// The body, if it is not JSON and nobody has read it.
    pub upload: Mutex<Option<Upload>>,
    pub user: Option<User>,
    pub session: SessionState,
}

impl Req {
    /// The signed-in user; a guest is refused.
    pub fn user(&self) -> Result<&User, Stop> {
        self.user
            .as_ref()
            .ok_or_else(|| Reply::error(401, "unauthorized").into())
    }

    /// Runs the first read of a route marked [`Route::reads`] while the
    /// database confirms the session, which saves the wait for one of them. An
    /// ended session is refused whatever the read found.
    pub async fn read<T>(
        &self,
        read: impl Future<Output = Result<T, sqlx::Error>>,
    ) -> Result<T, Stop> {
        self.beside_session(read).await?.map_err(Stop::from)
    }

    /// [`Req::read`], for work whose failure the handler answers itself.
    pub async fn beside_session<T>(&self, work: impl Future<Output = T>) -> Result<T, Stop> {
        let Some(user) = self.user.as_ref().filter(|_| !self.session.is_settled()) else {
            return Ok(work.await);
        };
        let (live, done) = tokio::join!(auth::session_is_live(&self.app.db, user), work);
        self.session.judge(live)?;
        Ok(done)
    }

    /// The pool, for statements that write. A handler marked [`Route::reads`]
    /// that has not asked about the session yet asks here, so that nothing is
    /// ever written for one that has ended.
    pub async fn writer(&self) -> Result<&Db, Stop> {
        self.beside_session(std::future::ready(())).await?;
        Ok(&self.app.db)
    }

    /// For the busiest reads: one statement that also tells whether the session
    /// is live. If it fails, the session is asked about alone, so that an outage
    /// and a broken query are still told apart.
    pub async fn read_with_session<T>(
        &self,
        read: impl Future<Output = Result<T, sqlx::Error>>,
        live: impl FnOnce(&T) -> bool,
    ) -> Result<T, Stop> {
        let read = read.await;
        if let Some(user) = self.user.as_ref().filter(|_| !self.session.is_settled()) {
            let live = match &read {
                Ok(found) => Ok(live(found)),
                Err(_) => auth::session_is_live(&self.app.db, user).await,
            };
            self.session.judge(live)?;
        }
        read.map_err(Stop::from)
    }

    /// For a statement that asks for the caller's account too and so finds and
    /// changes nothing for an ended session: a row that comes back is also the word
    /// that it is live. Without one the pipeline still asks.
    pub async fn proven<T: Found>(
        &self,
        statement: impl Future<Output = Result<T, sqlx::Error>>,
    ) -> Result<T, sqlx::Error> {
        let found = statement.await;
        if found.as_ref().is_ok_and(Found::any) {
            self.session.settle();
        }
        found
    }

    /// [`Req::proven`], for a row that comes back in any case and says itself
    /// whether the session is live.
    pub async fn proven_by<T>(
        &self,
        statement: impl Future<Output = Result<T, sqlx::Error>>,
        live: impl FnOnce(&T) -> bool,
    ) -> Result<T, sqlx::Error> {
        let found = statement.await?;
        if live(&found) {
            self.session.settle();
        }
        Ok(found)
    }

    /// `typeof req.query[name] === "string" ? … : undefined`.
    pub fn query_str(&self, name: &str) -> Option<&str> {
        self.query.get(name).and_then(Js::as_str)
    }

    /// `req.header(name)`.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.parts.headers.get(name).and_then(|v| v.to_str().ok())
    }
}

/// What a limiter counts by.
#[derive(Clone, Copy, Debug)]
pub enum By {
    /// `ipKeyGenerator(req.ip)`.
    Ip,
    /// `role:id` of the signed-in user.
    Account,
    Request(fn(&Req) -> String),
}

#[derive(Clone, Copy, Debug)]
pub enum Guard {
    /// `requireAuth`.
    Auth,
    /// `requireRole`: that role, or an admin.
    Role(Role),
    /// `requireStaff`.
    Staff,
    Limit(fn(&Limits) -> &Limiter, By),
    /// The first limiter when the request is what the test looks for, or else
    /// the second.
    LimitEither(fn(&Req) -> bool, [fn(&Limits) -> &Limiter; 2], By),
    /// `requireStudentReadAccess(param)`.
    StudentRead(&'static str),
    /// A middleware of one route, such as one that parses the body first.
    Check(fn(&mut Req) -> Result<(), Stop>),
}

type Running = Pin<Box<dyn Future<Output = Answer> + Send>>;

pub struct Route {
    pub method: Method,
    pub path: &'static str,
    /// How many of the segments are where its router is mounted.
    mount: Option<usize>,
    segments: Vec<&'static str>,
    pub guards: Vec<Guard>,
    pub only_reads: bool,
    pub handler: Box<dyn Fn(Req) -> Running + Send + Sync>,
    /// Describes the type of the handler's answer.
    #[cfg(test)]
    pub says: fn(&mut crate::types::Types) -> Option<String>,
}

impl std::fmt::Debug for Route {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {} {:?}", self.method, self.path, self.guards)
    }
}

fn route<F, A, T>(method: Method, path: &'static str, handler: F) -> Route
where
    F: Fn(Req) -> A + Send + Sync + 'static,
    A: Future<Output = Answer<T>> + Send + 'static,
    T: Typed + ?Sized + 'static,
{
    let segments = split(path);
    Route {
        method,
        path,
        mount: mount(path, &segments),
        segments,
        guards: Vec::new(),
        only_reads: false,
        handler: Box::new(move |req| Box::pin(handler(req).map_ok(Reply::untyped))),
        #[cfg(test)]
        says: crate::types::Types::name::<T>,
    }
}

macro_rules! methods {
    ($($name:ident $method:ident),*) => {$(
        pub fn $name<F, A, T>(path: &'static str, handler: F) -> Route
        where
            F: Fn(Req) -> A + Send + Sync + 'static,
            A: Future<Output = Answer<T>> + Send + 'static,
            T: Typed + ?Sized + 'static,
        {
            route(Method::$method, path, handler)
        }
    )*};
}
methods!(get GET, post POST, put PUT, patch PATCH, delete DELETE);

impl Route {
    fn guard(mut self, guard: Guard) -> Self {
        self.guards.push(guard);
        self
    }
    #[must_use]
    pub fn auth(self) -> Self {
        self.guard(Guard::Auth)
    }
    #[must_use]
    pub fn role(self, role: Role) -> Self {
        self.guard(Guard::Role(role))
    }
    #[must_use]
    pub fn staff(self) -> Self {
        self.guard(Guard::Staff)
    }
    #[must_use]
    pub fn limit(self, limiter: fn(&Limits) -> &Limiter, by: By) -> Self {
        self.guard(Guard::Limit(limiter, by))
    }
    #[must_use]
    pub fn limit_either(
        self,
        first: fn(&Req) -> bool,
        limiters: [fn(&Limits) -> &Limiter; 2],
        by: By,
    ) -> Self {
        self.guard(Guard::LimitEither(first, limiters, by))
    }
    #[must_use]
    pub fn student_read(self, param: &'static str) -> Self {
        self.guard(Guard::StudentRead(param))
    }
    #[must_use]
    pub fn check(self, check: fn(&mut Req) -> Result<(), Stop>) -> Self {
        self.guard(Guard::Check(check))
    }
    /// The handler's first statement only reads, so it may run beside the session
    /// check ([`Req::read`]) instead of after it. Whatever it writes later, it
    /// writes through [`Req::writer`].
    #[must_use]
    pub fn reads(mut self) -> Self {
        self.only_reads = true;
        self
    }
}

/// Routes in Express's order, grouped by how many segments they have.
#[derive(Debug, Default)]
pub struct Table {
    by_length: Vec<Vec<Route>>,
}

impl Table {
    pub fn new(routes: impl IntoIterator<Item = Route>) -> Self {
        let mut table = Self::default();
        for route in routes {
            let length = route.segments.len();
            while table.by_length.len() <= length {
                table.by_length.push(Vec::new());
            }
            table.by_length[length].push(route);
        }
        table
    }

    pub fn routes(&self) -> impl Iterator<Item = &Route> {
        self.by_length.iter().flatten()
    }

    /// The first route whose path matches, whatever the case and with or
    /// without a trailing slash.
    pub fn find(&self, method: &Method, path: &str) -> Option<(&Route, Params)> {
        let mut segments = split(path);
        let doubled = segments.iter().position(|segment| segment.is_empty());
        if let Some(at) = doubled {
            segments.remove(at);
        }
        'routes: for route in self.by_length.get(segments.len())? {
            let head = *method == Method::HEAD && route.method == Method::GET;
            if !head && route.method != *method {
                continue;
            }
            if doubled.is_some() && doubled != route.mount {
                continue;
            }
            for (want, have) in route.segments.iter().zip(&segments) {
                let same = if want.starts_with(':') {
                    !have.is_empty()
                } else {
                    want.eq_ignore_ascii_case(have)
                };
                if !same {
                    continue 'routes;
                }
            }
            let params = route.segments.iter().zip(&segments);
            let params = params.filter_map(|(want, have)| {
                let value = decode_uri_component(have)?;
                Some((want.strip_prefix(':')?, value.into_owned()))
            });
            return Some((route, Params(params.collect())));
        }
        None
    }
}

/// No router has this one, though its path begins like those of the first.
const ON_THE_APP: &str = "/api/ready";

/// Where Express mounts the routers. A mount takes the slash after it, so one more is no error there.
/// The longest comes first where one is inside another.
const MOUNTS: [&str; 4] = [
    "/api/donations",
    "/api/great-work/machines",
    "/api",
    "/context",
];

fn mount(path: &str, segments: &[&str]) -> Option<usize> {
    if path == ON_THE_APP {
        return None;
    }
    MOUNTS.into_iter().find_map(|mount| {
        let mount = split(mount);
        segments.starts_with(&mount).then_some(mount.len())
    })
}

/// `/a/b/` is `["a", "b"]`.
fn split(path: &str) -> Vec<&str> {
    let path = path.strip_prefix('/').unwrap_or(path);
    if path.is_empty() {
        return Vec::new();
    }
    path.strip_suffix('/').unwrap_or(path).split('/').collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn nothing(_: Req) -> Answer {
        Ok(Reply::empty(200))
    }

    fn table() -> Table {
        Table::new([
            get("/api/things/new", nothing),
            get("/api/things/:id", nothing),
            post("/api/things/:id", nothing),
            get("/api/donations/:id", nothing),
            get("/context", nothing),
            get("/", nothing),
        ])
    }

    fn found(method: &Method, path: &str) -> String {
        match table().find(method, path) {
            Some((route, params)) => format!("{} {}", route.path, params.get("id")),
            None => "-".to_owned(),
        }
    }

    #[test]
    fn paths_match_as_express_matches_them() {
        for (path, want) in [
            ("/", "/ "),
            ("/api/things/new", "/api/things/new "),
            ("/API/Things/NEW/", "/api/things/new "),
            ("/api/things/a%20b", "/api/things/:id a b"),
            ("/api//things/x", "/api/things/:id x"),
            ("/api///things/x", "-"),
            ("/api/things//", "-"),
            ("/api/things//x", "-"),
            ("/api/donations//x", "/api/donations/:id x"),
            ("/api//donations/x", "-"),
            ("/context//", "/context "),
            ("/context///", "-"),
            ("//", "-"),
            ("/api/things/", "-"),
            ("/api/things/a/b", "-"),
            ("/api/%74hings/x", "-"),
        ] {
            assert_eq!(found(&Method::GET, path), want, "{path}");
        }
        assert_eq!(found(&Method::HEAD, "/api/things/x"), "/api/things/:id x");
        assert_eq!(
            found(&Method::POST, "/api/things/new"),
            "/api/things/:id new"
        );
        assert_eq!(found(&Method::DELETE, "/api/things/x"), "-");
    }
}
