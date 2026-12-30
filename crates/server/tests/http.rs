//! The pipeline without a database behind it: what must be refused is refused
//! before, or because, the database cannot answer.

use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{HeaderValue, Method, Request, StatusCode};
use axum::response::Response;
use brightboost_server::app::{App, handle};
use brightboost_server::auth::{Role, SessionAuth, User, issue, session_key};
use brightboost_server::config::{Config, Mode};
use brightboost_server::db::{self, Db};
use brightboost_server::http::route::Guard;
use http_body_util::BodyExt;

const SECRET: &str = "a-test-secret";
const ORIGIN: &str = "https://brightboost.org";

fn app() -> Arc<App> {
    let config = Config {
        mode: Mode::Production,
        // Nothing listens on port 1.
        database_url: "postgres://nobody@127.0.0.1:1/none".to_owned(),
        session_secret: SECRET.to_owned(),
        origins: vec![ORIGIN.to_owned()],
        dev_role_header: true,
        ..Config::default()
    };
    let pool = Db::new(&config.database_url, Duration::from_millis(50)).expect("a lazy pool");
    App::new(config, pool).expect("an app")
}

async fn send(app: &Arc<App>, mut request: Request<Body>) -> Response {
    // HTTP/1.1 is refused without one, before anything else is looked at.
    let host = HeaderValue::from_static("bright.test");
    request.headers_mut().insert("host", host);
    handle(app.clone(), IpAddr::V4(Ipv4Addr::LOCALHOST), request).await
}

async fn text(response: Response) -> String {
    let body = response.into_body().collect().await.expect("a body");
    String::from_utf8(body.to_bytes().to_vec()).expect("text")
}

fn token(role: Role) -> String {
    let user = User {
        id: "someone".to_owned(),
        role,
        auth: Some(SessionAuth::Password),
        version: 0,
    };
    issue(&user, &session_key(SECRET), db::now_ms() / 1000)
}

/// `:id` and friends filled in, so the path reaches its route.
fn concrete(path: &str) -> String {
    path.split('/')
        .map(|s| if s.starts_with(':') { "x" } else { s })
        .collect::<Vec<_>>()
        .join("/")
}

#[tokio::test]
async fn a_stranger_is_refused_by_every_guarded_route() {
    let app = app();
    for route in app.routes() {
        let guarded = route.guards.iter().any(|g| {
            matches!(
                g,
                Guard::Auth | Guard::Role(_) | Guard::Staff | Guard::StudentRead(_)
            )
        });
        if !guarded {
            continue;
        }
        let build = || {
            Request::builder()
                .method(route.method.clone())
                .uri(concrete(route.path))
        };
        let guest = send(&app, build().body(Body::empty()).expect("a request")).await;
        assert_eq!(guest.status(), StatusCode::UNAUTHORIZED, "{route:?}");
        let forged = build().header("authorization", "Bearer a.b.c");
        let forged = send(&app, forged.body(Body::empty()).expect("a request")).await;
        assert_eq!(forged.status(), StatusCode::FORBIDDEN, "{route:?}");
        // x-role is a development door. Production does not have it.
        let posing = build()
            .header("x-role", "admin")
            .header("x-user-id", "someone");
        let posing = send(&app, posing.body(Body::empty()).expect("a request")).await;
        assert_eq!(posing.status(), StatusCode::UNAUTHORIZED, "{route:?}");
    }
}

#[tokio::test]
async fn an_outage_is_not_a_logout_and_authorizes_nothing() {
    let app = app();
    for uri in ["/", "/api/nope"] {
        let request = Request::builder()
            .uri(uri)
            .header("authorization", format!("Bearer {}", token(Role::Admin)))
            .body(Body::empty())
            .expect("a request");
        let response = send(&app, request).await;
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(
            text(response).await,
            r#"{"error":"session_check_unavailable"}"#
        );
    }
}

#[tokio::test]
async fn an_origin_nobody_listed_gets_no_cors_headers() {
    let app = app();
    for method in [Method::GET, Method::OPTIONS] {
        let request = |origin: &str| {
            Request::builder()
                .method(method.clone())
                .uri("/health")
                .header("origin", origin)
                .body(Body::empty())
                .expect("a request")
        };
        let good = send(&app, request(ORIGIN)).await;
        assert!(good.status().is_success());
        assert_eq!(good.headers()["access-control-allow-origin"], ORIGIN);
        let evil = send(&app, request("https://evil.test")).await;
        assert_eq!(evil.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert!(!evil.headers().contains_key("access-control-allow-origin"));
    }
}

#[tokio::test]
async fn the_api_limit_counts_api_requests_only() {
    const LIMIT: usize = 1000;
    let app = app();
    let get = |uri: &str| {
        Request::builder()
            .uri(uri)
            .body(Body::empty())
            .expect("a request")
    };
    for _ in 0..LIMIT {
        assert_eq!(
            send(&app, get("/api/nope")).await.status(),
            StatusCode::NOT_FOUND
        );
    }
    let refused = send(&app, get("/api/nope")).await;
    assert_eq!(refused.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(refused.headers()["ratelimit-remaining"], "0");
    assert!(refused.headers().contains_key("retry-after"));
    assert!(!refused.headers().contains_key("cache-control"));
    assert_eq!(send(&app, get("/health")).await.status(), StatusCode::OK);
}

/// Browsers send UTF-8. Node reads the other encodings too (`port/differences.md`).
#[tokio::test]
async fn a_json_body_in_another_encoding_is_refused() {
    let app = app();
    let sent = r#"{"email":"a@b.example","password":"secret"}"#;
    // 500: the body was read, and there is no database here to look the address up in.
    for (charset, status) in [("utf-8", 500), ("utf-16", 415), ("utf-7", 415)] {
        let request = Request::post("/api/login")
            .header("content-length", sent.len())
            .header(
                "content-type",
                format!("application/json; charset={charset}"),
            )
            .body(Body::from(sent))
            .expect("a request");
        assert_eq!(
            send(&app, request).await.status().as_u16(),
            status,
            "{charset}"
        );
    }
}
