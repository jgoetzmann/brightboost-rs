//! Everything the environment decides, read once at start.

use std::env;
use std::path::PathBuf;

use crate::db::Date;
use crate::http::files::FOLDER;
use crate::js;
use crate::routes::schemas;
use crate::services::{analytics::DEFAULT_HOST, mail};

/// Node's fallback. Production refuses to start with it.
const DEV_SECRET: &str = "default_dev_secret";
const DEFAULT_PORT: u16 = 3000;
const DEV_FRONTEND: &str = "http://localhost:5173";
/// How long a stopping server waits for requests in flight.
const DEFAULT_GRACE_MS: u64 = 8000;
const MIN_GRACE_MS: u64 = 100;
const MAX_GRACE_MS: u64 = 120_000;

const KNOWN_ORIGINS: [&str; 5] = [
    "https://brightboost.org",
    "https://www.brightboost.org",
    "https://fe-production-3552.up.railway.app",
    "http://localhost:5173",
    "http://localhost:3000",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    Production,
    Development,
    Test,
    /// `NODE_ENV` unset or anything else: no development doors, no strict CSP.
    #[default]
    Other,
}

#[derive(Clone, Debug, Default)]
pub struct Config {
    pub mode: Mode,
    pub port: u16,
    pub grace_ms: u64,
    pub database_url: String,
    /// `DIRECT_URL`: past the pooler, for `release`. The same as the other where there is none.
    pub direct_url: String,
    pub session_secret: String,
    pub origins: Vec<String>,
    /// `ALLOW_DEV_ROLE_HEADER=1`: `x-role` and `x-user-id` name the user.
    pub dev_role_header: bool,
    /// The Node server that still owns the routes this one does not.
    pub upstream: Option<String>,
    /// `NODE_ROUTES="GET /api/modules,…"`: routes handed back to it, or `*` for all.
    pub node_routes: Vec<String>,
    pub donations: Donations,
    pub mail: mail::Settings,
    /// The built client, if this server also answers with it: `SERVE_FRONTEND=true`,
    /// in production.
    pub client: Option<PathBuf>,
    /// Where the links in mails lead.
    pub frontend_url: String,
    pub slack_webhook: Option<String>,
    pub posthog_key: Option<String>,
    pub posthog_host: String,
    /// The commit this server was built from, for the deployment notice.
    pub commit: Option<String>,
}

/// `DONATION_*`: the campaign the client shows, and who may report gifts to it.
#[derive(Clone, Debug, Default)]
pub struct Donations {
    /// An https address without credentials, or nothing.
    pub checkout_url: Option<String>,
    pub campaign: Option<(String, Date)>,
    pub sync_token: Option<String>,
}

impl Donations {
    fn from_env() -> Self {
        let checkout_url = var("DONATION_CHECKOUT_URL")
            .and_then(|text| url::Url::parse(&text).ok())
            .filter(|url| {
                url.scheme() == "https" && url.username().is_empty() && url.password().is_none()
            })
            .map(String::from);
        let id = var("DONATION_CAMPAIGN_ID").map(|id| js::trim(&id).to_owned());
        let start = var("DONATION_SYNC_START").filter(|start| schemas::TIMESTAMP.accepts(start));
        Self {
            checkout_url,
            campaign: id
                .filter(|id| !id.is_empty())
                .zip(start.and_then(|start| Date::parse(&start))),
            sync_token: var("DONATION_SYNC_TOKEN"),
        }
    }
}

fn var(name: &str) -> Option<String> {
    env::var(name).ok().filter(|v| !v.is_empty())
}

impl Config {
    pub fn from_env() -> Result<Self, String> {
        let mode = match var("NODE_ENV").as_deref() {
            Some("production") => Mode::Production,
            Some("development") => Mode::Development,
            Some("test") => Mode::Test,
            _ => Mode::Other,
        };
        let session_secret = var("SESSION_SECRET").unwrap_or_else(|| DEV_SECRET.to_owned());
        if mode == Mode::Production && session_secret == DEV_SECRET {
            return Err("SESSION_SECRET is missing or default in production".to_owned());
        }
        let database_url = var("DATABASE_URL").ok_or("DATABASE_URL is missing")?;
        let extra = var("FRONTEND_ORIGINS")
            .or_else(|| var("FRONTEND_ORIGIN"))
            .or_else(|| var("ALLOWED_ORIGINS"))
            .unwrap_or_default();
        let origins = KNOWN_ORIGINS
            .into_iter()
            .map(str::to_owned)
            .chain(list(&extra))
            .collect();
        Ok(Self {
            mode,
            port: var("PORT")
                .and_then(|p| p.parse().ok())
                .unwrap_or(DEFAULT_PORT),
            grace_ms: grace_ms(var("SHUTDOWN_GRACE_MS").as_deref()),
            direct_url: var("DIRECT_URL").unwrap_or_else(|| database_url.clone()),
            database_url,
            session_secret,
            origins,
            dev_role_header: var("ALLOW_DEV_ROLE_HEADER").as_deref() == Some("1"),
            upstream: var("NODE_UPSTREAM"),
            node_routes: list(&var("NODE_ROUTES").unwrap_or_default()),
            donations: Donations::from_env(),
            mail: mail::Settings {
                host: var("SMTP_HOST"),
                port: var("SMTP_PORT").and_then(|p| p.parse().ok()),
                user: var("SMTP_USER"),
                password: var("SMTP_PASS"),
                from: var("MAIL_FROM"),
            },
            client: var("SERVE_FRONTEND")
                .filter(|serve| serve == "true" && mode == Mode::Production)
                .map(|_| PathBuf::from(FOLDER)),
            frontend_url: var("FRONTEND_URL").unwrap_or_else(|| DEV_FRONTEND.to_owned()),
            slack_webhook: var("SLACK_WEBHOOK_URL"),
            posthog_key: var("POSTHOG_KEY"),
            posthog_host: var("POSTHOG_HOST").unwrap_or_else(|| DEFAULT_HOST.to_owned()),
            commit: var("RAILWAY_GIT_COMMIT_SHA"),
        })
    }

    pub fn dev_or_test(&self) -> bool {
        matches!(self.mode, Mode::Development | Mode::Test)
    }

    /// The limits the Node suite lowers under `NODE_ENV=test`.
    pub fn limit(&self, live: u32, test: u32) -> u32 {
        if self.mode == Mode::Test { test } else { live }
    }
}

fn list(text: &str) -> Vec<String> {
    text.split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_owned)
        .collect()
}

fn grace_ms(raw: Option<&str>) -> u64 {
    raw.and_then(|r| r.trim().parse().ok())
        .filter(|ms| (MIN_GRACE_MS..=MAX_GRACE_MS).contains(ms))
        .unwrap_or(DEFAULT_GRACE_MS)
}

#[cfg(test)]
mod tests {
    use super::grace_ms;

    #[test]
    fn grace_is_bounded() {
        assert_eq!(grace_ms(Some("100")), 100);
        for bad in [
            None,
            Some(""),
            Some("99"),
            Some("120001"),
            Some("1.5"),
            Some("x"),
        ] {
            assert_eq!(grace_ms(bad), 8000, "{bad:?}");
        }
    }
}
