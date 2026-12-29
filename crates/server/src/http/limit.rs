//! express-rate-limit 8 with its in-memory store: fixed windows per key.

use std::borrow::Cow;
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Mutex, PoisonError};

use axum::http::{HeaderMap, HeaderName, HeaderValue, header};

use super::reply::Reply;

const MINUTE_MS: i64 = 60_000;
pub const QUARTER_HOUR_MS: i64 = 15 * MINUTE_MS;
/// Below this many keys a sweep for expired ones is not worth its walk.
const SWEEP_AT: usize = 1024;
/// express-rate-limit counts an IPv6 household as one client.
const IPV6_SUBNET_BITS: u32 = 56;

#[derive(Clone, Copy, Debug)]
struct Window {
    hits: u32,
    ends_ms: i64,
}

#[derive(Debug)]
struct Store {
    windows: HashMap<Box<str>, Window>,
    sweep_at: usize,
}

#[derive(Clone, Copy, Debug)]
pub enum Message {
    Text(&'static str),
    Json(&'static str),
}

#[derive(Debug)]
pub struct Limiter {
    window_ms: i64,
    limit: u32,
    /// `RateLimit-Policy`.
    policy: HeaderValue,
    message: Message,
    /// Answers below 400 give their hit back.
    pub failures_only: bool,
    store: Mutex<Store>,
}

const POLICY: HeaderName = HeaderName::from_static("ratelimit-policy");
const LIMIT: HeaderName = HeaderName::from_static("ratelimit-limit");
const REMAINING: HeaderName = HeaderName::from_static("ratelimit-remaining");
const RESET: HeaderName = HeaderName::from_static("ratelimit-reset");
const FORWARDED_FOR: HeaderName = HeaderName::from_static("x-forwarded-for");

impl Limiter {
    pub fn new(window_ms: i64, limit: u32, message: Message) -> Self {
        let policy = format!("{limit};w={}", window_ms.div_ceil_ms());
        Self {
            window_ms,
            limit,
            policy: HeaderValue::try_from(policy).unwrap_or(HeaderValue::from_static("")),
            message,
            failures_only: false,
            store: Mutex::new(Store {
                windows: HashMap::new(),
                sweep_at: SWEEP_AT,
            }),
        }
    }

    /// 15 minutes, answering with `{ error }`.
    pub fn quarter_hour(limit: u32, error: &'static str) -> Self {
        Self::new(QUARTER_HOUR_MS, limit, Message::Json(error))
    }

    #[must_use]
    pub fn failures_only(mut self) -> Self {
        self.failures_only = true;
        self
    }

    /// Counts a request, writes the `RateLimit-*` headers, and refuses it once
    /// the window is spent.
    pub fn hit(&self, key: &str, now_ms: i64, out: &mut HeaderMap) -> Result<(), Reply> {
        let window = self.count(key, now_ms);
        let reset = (window.ends_ms - now_ms).max(0).div_ceil_ms();
        let left = self.limit.saturating_sub(window.hits);
        out.insert(POLICY, self.policy.clone());
        out.insert(LIMIT, self.limit.into());
        out.insert(REMAINING, left.into());
        out.insert(RESET, reset.into());
        if window.hits <= self.limit {
            return Ok(());
        }
        out.insert(header::RETRY_AFTER, reset.into());
        Err(match self.message {
            Message::Text(text) => Reply::text(429, None, text),
            Message::Json(error) => Reply::error(429, error),
        })
    }

    fn count(&self, key: &str, now_ms: i64) -> Window {
        let mut store = self.store.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(window) = store.windows.get_mut(key) {
            if window.ends_ms <= now_ms {
                *window = Window {
                    hits: 0,
                    ends_ms: now_ms + self.window_ms,
                };
            }
            window.hits += 1;
            return *window;
        }
        if store.windows.len() >= store.sweep_at {
            store.windows.retain(|_, w| w.ends_ms > now_ms);
            store.sweep_at = SWEEP_AT.max(store.windows.len() * 2);
        }
        let window = Window {
            hits: 1,
            ends_ms: now_ms + self.window_ms,
        };
        store.windows.insert(key.into(), window);
        window
    }

    pub fn give_back(&self, key: &str) {
        let mut store = self.store.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(window) = store.windows.get_mut(key) {
            window.hits = window.hits.saturating_sub(1);
        }
    }
}

trait CeilSeconds {
    fn div_ceil_ms(self) -> i64;
}

impl CeilSeconds for i64 {
    fn div_ceil_ms(self) -> i64 {
        (self + 999) / 1000
    }
}

/// The client as Express sees it behind one trusted proxy: the address that
/// proxy appended to `X-Forwarded-For`, or the socket's own.
pub fn client_ip(headers: &HeaderMap, peer: IpAddr) -> String {
    headers
        .get_all(FORWARDED_FOR)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .map(|a| a.trim_matches(' '))
        .rfind(|a| !a.is_empty())
        .map_or_else(|| peer.to_string(), str::to_owned)
}

/// One bucket per IPv4 address, or per IPv6 /56. An IPv4 address in IPv6's notation is the client it
/// names: all of them share one /56 (`port/differences.md`).
pub fn ip_key(ip: &str) -> Cow<'_, str> {
    match ip.parse::<IpAddr>() {
        Ok(IpAddr::V6(v6)) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return v4.to_string().into();
            }
            let mask = u128::MAX << (u128::BITS - IPV6_SUBNET_BITS);
            let start = std::net::Ipv6Addr::from_bits(v6.to_bits() & mask);
            format!("{start}/{IPV6_SUBNET_BITS}").into()
        }
        _ => ip.into(),
    }
}

/// Every limiter of the app. Each has its own store, so one never spends
/// another's budget.
#[derive(Debug)]
pub struct Limits {
    pub api: Limiter,
    pub context: Limiter,
    pub auth: Limiter,
    pub pathways_register_ip: Limiter,
    pub pathways_register_code: Limiter,
    pub pathways_login_ip: Limiter,
    pub pathways_login_account: Limiter,
    pub home_access_proof: Limiter,
    pub class_discovery: Limiter,
    pub class_login_ip: Limiter,
    pub class_login_account: Limiter,
    pub sensitive_ops: Limiter,
    pub consent_preview: Limiter,
    pub creation_create: Limiter,
    pub creation_update: Limiter,
    pub creation_encouragement: Limiter,
    pub game_action: Limiter,
}

impl Limits {
    /// The numbers and their reasons are in `backend/src/utils/security.ts`.
    pub fn new(config: &crate::config::Config) -> Self {
        const ATTEMPTS: &str = "Too many attempts, please try again later.";
        const CREATIONS_IN_TESTS: u32 = 3;
        let creations =
            |live, error| Limiter::quarter_hour(config.limit(live, CREATIONS_IN_TESTS), error);
        Self {
            api: Limiter::new(
                QUARTER_HOUR_MS,
                1000,
                Message::Text("Too many requests from this IP, please try again after 15 minutes"),
            ),
            context: Limiter::new(
                MINUTE_MS,
                60,
                Message::Json("Too many context requests, please try again later."),
            ),
            auth: Limiter::quarter_hour(
                20,
                "Too many login/signup attempts, please try again later.",
            ),
            pathways_register_ip: Limiter::quarter_hour(60, ATTEMPTS),
            pathways_register_code: Limiter::quarter_hour(90, ATTEMPTS),
            pathways_login_ip: Limiter::quarter_hour(60, ATTEMPTS).failures_only(),
            pathways_login_account: Limiter::quarter_hour(8, ATTEMPTS).failures_only(),
            home_access_proof: Limiter::quarter_hour(20, ATTEMPTS).failures_only(),
            class_discovery: Limiter::quarter_hour(
                60,
                "Too many class lookups, please try again later.",
            )
            .failures_only(),
            class_login_ip: Limiter::quarter_hour(
                60,
                "Too many sign-in attempts, please try again later.",
            )
            .failures_only(),
            class_login_account: Limiter::quarter_hour(
                8,
                "Too many sign-in attempts for this student, please ask your teacher.",
            )
            .failures_only(),
            sensitive_ops: Limiter::quarter_hour(
                50,
                "Too many requests for this operation, please try again later.",
            ),
            consent_preview: Limiter::quarter_hour(config.limit(30, 200), "too_many_previews"),
            creation_create: creations(10, "Too many new creations, please wait and try again."),
            creation_update: creations(
                120,
                "Too many creation updates, please wait and try again.",
            ),
            creation_encouragement: creations(60, "Too many boosts, please wait and try again."),
            game_action: Limiter::quarter_hour(
                config.limit(200, 5),
                "Too many game actions, please slow down.",
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_is_spent_refused_and_renewed() {
        let limiter = Limiter::quarter_hour(2, "slow down");
        let mut out = HeaderMap::new();
        assert!(limiter.hit("a", 0, &mut out).is_ok());
        assert!(limiter.hit("a", 1, &mut out).is_ok());
        assert_eq!(out["ratelimit-remaining"], "0");
        assert_eq!(out["ratelimit-policy"], "2;w=900");
        let refused = limiter.hit("a", 1001, &mut out).unwrap_err();
        assert_eq!(refused.status, 429);
        assert_eq!(out["retry-after"], "899");
        assert!(
            limiter.hit("b", 1001, &mut out).is_ok(),
            "keys are separate"
        );
        assert!(
            limiter.hit("a", QUARTER_HOUR_MS, &mut out).is_ok(),
            "a new window"
        );
    }

    #[test]
    fn a_returned_hit_can_be_spent_again() {
        let limiter = Limiter::quarter_hour(1, "slow down").failures_only();
        for _ in 0..5 {
            assert!(limiter.hit("a", 0, &mut HeaderMap::new()).is_ok());
            limiter.give_back("a");
        }
    }

    #[test]
    fn expired_keys_do_not_pile_up() {
        let limiter = Limiter::quarter_hour(1, "slow down");
        for i in 0..10_000 {
            let now = i64::from(i) * QUARTER_HOUR_MS;
            limiter.count(&i.to_string(), now);
        }
        assert!(limiter.store.lock().unwrap().windows.len() <= SWEEP_AT);
    }

    #[test]
    fn only_the_last_forwarded_hop_is_trusted() {
        let peer: IpAddr = "10.0.0.1".parse().unwrap();
        let ip = |values: &[&str]| {
            let mut headers = HeaderMap::new();
            for v in values {
                headers.append("x-forwarded-for", HeaderValue::from_str(v).unwrap());
            }
            client_ip(&headers, peer)
        };
        assert_eq!(ip(&[]), "10.0.0.1");
        assert_eq!(ip(&["6.6.6.6, 1.2.3.4"]), "1.2.3.4");
        assert_eq!(ip(&["6.6.6.6", " 1.2.3.4 ,"]), "1.2.3.4");
        assert_eq!(ip_key("2001:db8:1:2ff::1"), "2001:db8:1:200::/56");
        assert_eq!(ip_key("1.2.3.4"), "1.2.3.4");
        for mapped in ["::ffff:1.2.3.4", "::FFFF:102:304", "0:0:0:0:0:ffff:1.2.3.4"] {
            assert_eq!(ip_key(mapped), "1.2.3.4", "{mapped}");
        }
        // Near it, and not one.
        assert_eq!(ip_key("::1.2.3.4"), "::/56");
        assert_eq!(ip_key("::1"), "::/56");
    }
}
