//! `backend/src/services/analytics.ts`: events for PostHog, sent in batches
//! behind the answers. Without `POSTHOG_KEY` nothing happens.
//!
//! Student privacy: an event names its user by database id, and its properties
//! are ids, enums and numbers. Never a name, an address or text a child wrote.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use hyper::StatusCode;
use serde::Serialize;
use tokio::sync::Notify;

use super::outbound::Outbound;
use crate::db::{Date, uuid_v7};
use crate::js::{Js, Obj};

pub const DEFAULT_HOST: &str = "https://us.i.posthog.com";
/// These are the numbers of the library Node used, posthog-node 5.21.
const SEND_AT: usize = 20;
const MOST_IN_BATCH: usize = 100;
const MOST_WAITING: usize = 1000;
const SEND_AFTER: Duration = Duration::from_secs(10);
const TRIES: u32 = 4;
const TRY_AGAIN_AFTER: Duration = Duration::from_secs(3);
const ANSWER_WITHIN: Duration = Duration::from_secs(10);
/// Dashboards filter on the sender, so the events keep the name they had.
const LIBRARY: &str = "posthog-node";
const LIBRARY_VERSION: &str = "5.21.2";

#[derive(Clone, Debug, Serialize)]
struct Event {
    distinct_id: String,
    event: &'static str,
    properties: Js,
    r#type: &'static str,
    library: &'static str,
    library_version: &'static str,
    timestamp: Date,
    uuid: String,
}

enum Failed {
    Refused(StatusCode),
    Unreachable(String),
}

#[derive(Debug)]
struct Sender {
    key: String,
    url: String,
    outbound: Outbound,
    waiting: Mutex<VecDeque<Event>>,
    full: Notify,
}

#[derive(Clone, Debug)]
pub struct Analytics(Option<Arc<Sender>>);

impl Analytics {
    pub fn new(key: Option<String>, host: &str, outbound: Outbound) -> Self {
        Self(key.map(|key| {
            Arc::new(Sender {
                key,
                url: format!("{}/batch/", host.trim_end_matches('/')),
                outbound,
                waiting: Mutex::default(),
                full: Notify::new(),
            })
        }))
    }

    /// Queues an event and returns at once.
    pub fn track(&self, user: &str, event: &'static str, mut properties: Obj) {
        let Some(sender) = &self.0 else {
            return;
        };
        properties.set("$lib", LIBRARY);
        properties.set("$lib_version", LIBRARY_VERSION);
        properties.set("$geoip_disable", true);
        let count = sender.push(Event {
            distinct_id: user.to_owned(),
            event,
            properties: properties.into(),
            r#type: "capture",
            library: LIBRARY,
            library_version: LIBRARY_VERSION,
            timestamp: Date::now(),
            uuid: uuid_v7(),
        });
        if count == 1 {
            let sender = sender.clone();
            tokio::spawn(async move {
                let _ = tokio::time::timeout(SEND_AFTER, sender.full.notified()).await;
                sender.send_all().await;
            });
        } else if count >= SEND_AT {
            sender.full.notify_one();
        }
    }

    /// Sends what is waiting. The process may stop afterwards.
    pub async fn flush(&self) {
        if let Some(sender) = &self.0 {
            sender.send_all().await;
        }
    }
}

impl Sender {
    fn waiting(&self) -> std::sync::MutexGuard<'_, VecDeque<Event>> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// How many events wait now. The oldest makes room.
    fn push(&self, event: Event) -> usize {
        let mut waiting = self.waiting();
        if waiting.len() >= MOST_WAITING {
            waiting.pop_front();
        }
        waiting.push_back(event);
        waiting.len()
    }

    async fn send_all(&self) {
        loop {
            let batch: Vec<Event> = {
                let mut waiting = self.waiting();
                let count = waiting.len().min(MOST_IN_BATCH);
                waiting.drain(..count).collect()
            };
            if batch.is_empty() {
                return;
            }
            match self.send(&batch).await {
                Ok(()) => {}
                Err(Failed::Refused(status)) => {
                    eprintln!("[analytics] {} events lost: {status}", batch.len());
                    return;
                }
                // They wait for the next event, or for the next flush.
                Err(Failed::Unreachable(error)) => {
                    eprintln!("[analytics] {} events wait: {error}", batch.len());
                    self.put_back(batch);
                    return;
                }
            }
        }
    }

    fn put_back(&self, batch: Vec<Event>) {
        let mut waiting = self.waiting();
        for event in batch.into_iter().rev() {
            if waiting.len() < MOST_WAITING {
                waiting.push_front(event);
            }
        }
    }

    async fn send(&self, batch: &[Event]) -> Result<(), Failed> {
        #[derive(Serialize)]
        struct Body<'a> {
            api_key: &'a str,
            batch: &'a [Event],
            sent_at: Date,
        }
        let mut tries = 1;
        loop {
            let body = Body {
                api_key: &self.key,
                batch,
                sent_at: Date::now(),
            };
            let answer = self.outbound.post_json(&self.url, &body);
            let failed = match tokio::time::timeout(ANSWER_WITHIN, answer).await {
                Ok(Ok((status, _))) if status.as_u16() < 400 => return Ok(()),
                Ok(Ok((status, _))) => Failed::Refused(status),
                Ok(Err(error)) => Failed::Unreachable(error),
                Err(_) => Failed::Unreachable("no answer".to_owned()),
            };
            if tries == TRIES {
                return Err(failed);
            }
            tries += 1;
            tokio::time::sleep(TRY_AGAIN_AFTER).await;
        }
    }
}
