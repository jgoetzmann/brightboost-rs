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

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};
    use tokio::net::TcpListener;

    use super::*;
    use crate::js;

    /// More than one pause between two tries, and less than events wait for company.
    const LATE: Duration = Duration::from_secs(6);

    async fn started() -> (TcpListener, Analytics) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
        let host = format!("http://{}/", listener.local_addr().expect("an address"));
        let outbound = Outbound::new().expect("a client");
        let analytics = Analytics::new(Some("key".to_owned()), &host, outbound);
        (listener, analytics)
    }

    fn track(analytics: &Analytics, users: std::ops::Range<usize>) {
        for user in users {
            let properties = Obj::from_iter([("moduleSlug", "m")]);
            analytics.track(&user.to_string(), "played", properties);
        }
    }

    /// The next request: its first line and its body.
    async fn heard(listener: &TcpListener, status: &str) -> (String, Js) {
        let read = async {
            let (client, _) = listener.accept().await.expect("a client");
            let mut client = BufReader::new(client);
            let (mut head, mut from) = (String::new(), 0);
            while client.read_line(&mut head).await.expect("a line") > 2 {
                from = head.len();
            }
            assert_eq!(&head[from..], "\r\n");
            let length = head
                .lines()
                .find_map(|line| line.strip_prefix("content-length: "));
            let mut body = vec![0; length.and_then(|n| n.parse().ok()).expect("a length")];
            client.read_exact(&mut body).await.expect("a body");
            let answer =
                format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            client.write_all(answer.as_bytes()).await.expect("answered");
            let body = js::parse(&String::from_utf8_lossy(&body)).expect("JSON");
            (head.lines().next().unwrap_or_default().to_owned(), body)
        };
        tokio::time::timeout(LATE, read).await.expect("a batch")
    }

    fn users(body: &Js) -> Vec<&str> {
        let events = body.get("batch").and_then(Js::as_arr).expect("events");
        let users = events.iter().map(|event| event.get("distinct_id"));
        users.filter_map(|user| user?.as_str()).collect()
    }

    #[tokio::test]
    async fn twenty_events_are_a_batch_and_a_thousand_may_wait() {
        let (listener, analytics) = started().await;
        track(&analytics, 0..SEND_AT);
        let (line, body) = heard(&listener, "200 OK").await;
        assert_eq!(line, "POST /batch/ HTTP/1.1");
        assert_eq!(body.get("api_key").and_then(Js::as_str), Some("key"));
        assert_eq!(users(&body).len(), 20);
        let first = &body.get("batch").and_then(Js::as_arr).expect("events")[0];
        let library = first.get("library").and_then(Js::as_str);
        assert_eq!(library, Some("posthog-node"));
        // PostHog must not work out where a child is.
        let properties = first.get("properties").map(js::stringify_string);
        let want = r#"{"moduleSlug":"m","$lib":"posthog-node","$lib_version":"5.21.2","$geoip_disable":true}"#;
        assert_eq!(properties.as_deref(), Some(want));

        // The oldest one makes room.
        track(&analytics, 0..MOST_WAITING + 1);
        for batch in 0..10 {
            let (_, body) = heard(&listener, "200 OK").await;
            let first = (batch * 100 + 1).to_string();
            assert_eq!((users(&body).len(), users(&body)[0]), (100, first.as_str()));
        }
    }

    #[tokio::test]
    async fn a_refused_batch_is_sent_again() {
        let (listener, analytics) = started().await;
        track(&analytics, 0..2);
        let server = async {
            let (_, first) = heard(&listener, "500 No").await;
            let (_, second) = heard(&listener, "200 OK").await;
            assert_eq!(users(&first), users(&second));
        };
        tokio::join!(analytics.flush(), server);
    }

    #[tokio::test(start_paused = true)]
    async fn events_that_nobody_took_wait_in_their_order() {
        let (listener, analytics) = started().await;
        drop(listener);
        track(&analytics, 0..3);
        analytics.flush().await;
        let sender = analytics.0.as_ref().expect("a sender");
        let waiting = sender.waiting();
        let users: Vec<_> = waiting.iter().map(|e| e.distinct_id.as_str()).collect();
        assert_eq!(users, ["0", "1", "2"]);
    }
}
