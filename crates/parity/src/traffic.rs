//! Sends generated classroom traffic to two servers and compares every answer, every row and
//! everything that leaves them.
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use tokio::try_join;

use crate::{
    Result,
    compare::{Difference, Facts, differing, facts, lines},
    corpus::Scenario,
    ledger::Ledger,
    plant::{How, Plant},
    run::{self, Pair, Run},
    school::{School, Turn, endpoint, waves},
    server::{Env, Target},
    world::{CRATE_DIR, World, now_ms},
};

/// The people and their sessions.
pub const DIR: &str = "traffic";
/// Each hour starts with new servers on a new database, so that a run of any length has pupils who
/// have not done everything yet, and holds no more than an hour in memory.
const HOUR: u64 = 60;
/// Without a pace, how much later than the first request of a wave another one may be due. In it a
/// person makes about twenty requests, of which one goes into the wave.
const REACH_MS: u64 = 60_000;
/// With a pace, how long a request may be held back to go with others, in real time. It is less than
/// anybody notices and long enough for requests to meet.
const TICK_MS: u64 = 250;
/// Lists that no query sorts, by endpoint and place in the answer. Postgres gives them as they lie on
/// the disk, and where a row lies depends on which of several writers came first. The rows in them are
/// compared, their order is not.
const UNSORTED: &[(&str, &str)] = &[
    ("GET /api/get-progress", "/progress"),
    ("GET /api/pathways/student/milestones", ""),
    ("GET /api/progress", ""),
    ("GET /api/teacher/reports/impact", "/completionByModule"),
];
/// Two waves are this far apart, so that a time is in the window of one of them only.
const APART: Duration = Duration::from_millis(3);
/// A wave that straddled midnight could be yesterday on one server and today on the other.
const MIDNIGHT_MS: i64 = 5000;
const DAY_MS: i64 = 86_400_000;
/// What follows a difference is mostly its consequence.
const ENOUGH_DIFFERENCES: usize = 20;
/// Answers from this status on are refusals or failures.
const REFUSED: u16 = 400;
const TOO_MANY: u16 = 429;
const BROKEN: u16 = 500;
/// Teams, and home logins without an adult, are not built yet, and say so.
const NOT_BUILT: u16 = 501;

/// A bug for a run that must fail: playing a game again takes a play away. No single request shows it,
/// only somebody who comes back.
pub const PLANT: Plant = Plant {
    name: "a second play that counts backwards",
    scenario: "traffic",
    how: How::Statement(r#""playCount" + "#, r#""playCount" - "#),
    found_as: &["body", "rows"],
};

#[derive(Clone)]
pub struct Options {
    pub left: Target,
    pub right: Target,
    pub seed: u64,
    pub minutes: u64,
    /// The most requests in the air at once.
    pub clients: usize,
    /// How many times faster than the clock the school runs; as fast as it is answered without.
    pub pace: Option<u64>,
    pub plant: Option<&'static Plant>,
}

#[derive(Default)]
pub struct Traffic {
    pub requests: usize,
    pub sessions: usize,
    pub waves: usize,
    pub differences: Vec<Difference>,
    /// How often each endpoint gave each status.
    pub endpoints: BTreeMap<String, BTreeMap<u16, usize>>,
    /// How often a list that no query sorts came in two orders.
    pub reordered: usize,
    /// The memory of this process after each hour, in megabytes.
    pub memory: Vec<u64>,
    pub elapsed: Duration,
}

impl fmt::Display for Traffic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (route, statuses) in &self.endpoints {
            let all: usize = statuses.values().sum();
            let each: Vec<String> = statuses.iter().map(|(s, n)| format!("{s}: {n}")).collect();
            writeln!(f, "{all:6}  {route}  {}", each.join(", "))?;
        }
        for one in self.differences.iter().take(ENOUGH_DIFFERENCES) {
            writeln!(f, "{one}\n")?;
        }
        let memory: Vec<String> = self.memory.iter().map(u64::to_string).collect();
        writeln!(f, "memory after each hour, in MB: {}", memory.join(" "))?;
        writeln!(
            f,
            "lists without an order that came in two: {}",
            self.reordered
        )?;
        write!(
            f,
            "{} sessions, {} requests to each server in {} waves, {} endpoints, {} differences, {:.1} s",
            self.sessions,
            self.requests,
            self.waves,
            self.endpoints.len(),
            self.differences.len(),
            self.elapsed.as_secs_f64()
        )
    }
}

/// What the sessions on one side have been told so far, by session.
type Told = BTreeMap<usize, BTreeMap<String, String>>;

/// An hour while it runs.
struct Hour<'a, 'r> {
    pair: &'a mut Pair,
    run: Run<'r>,
    ledger: &'a Ledger,
    told: (Told, Told),
    /// Sessions that were refused something they needed, and end there.
    ended: BTreeSet<usize>,
    /// Clients so far. Each request comes from an address of its own, because whether two are in one
    /// window of a limiter would depend on the time; the corpus is there for the limiters.
    addresses: usize,
    out: &'a mut Traffic,
}

impl Hour<'_, '_> {
    async fn wave(&mut self, wave: &[Turn]) -> Result<()> {
        let wave: Vec<&Turn> = wave
            .iter()
            .filter(|t| !self.ended.contains(&t.session))
            .collect();
        let Some(first) = wave.first() else {
            return Ok(());
        };
        let mut left = Vec::new();
        let mut right = Vec::new();
        for turn in &wave {
            self.addresses += 1;
            let ip = run::address(self.addresses);
            for (side, told, requests) in [
                (&mut self.pair.left, &mut self.told.0, &mut left),
                (&mut self.pair.right, &mut self.told.1, &mut right),
            ] {
                side.ip.clone_from(&ip);
                side.saved = told.remove(&turn.session).unwrap_or_default();
                let request = side.request(&turn.spec);
                told.insert(turn.session, std::mem::take(&mut side.saved));
                requests.push(request.map_err(|e| format!("{}: {e}", turn.spec.label))?);
            }
        }
        let sent = async {
            try_join!(
                self.pair.left.send_together(&left),
                self.pair.right.send_together(&right)
            )
        };
        let (l, r) = run::in_time(&first.spec.label, sent).await?;
        for side in [&self.pair.left, &self.pair.right] {
            // The statements; they are not counted here, and would pile up.
            side.proxy.as_ref().map(crate::pgproxy::PgProxy::take);
        }
        for (i, turn) in wave.iter().enumerate() {
            let at = format!("request {}: {}", self.out.requests + 1, turn.spec.label);
            self.out.requests += 1;
            let status = l[i].response.status;
            let route = endpoint(self.ledger, &left[i].method, &left[i].target);
            *self
                .out
                .endpoints
                .entry(route.clone())
                .or_default()
                .entry(status)
                .or_default() += 1;
            if status == TOO_MANY || (status >= BROKEN && status != NOT_BUILT) {
                let body = String::from_utf8_lossy(&l[i].response.decoded()?).into_owned();
                self.run
                    .broken(&at, format!("the left server answered {status} {body}"));
            }
            let l_facts = facts(&left[i], &l[i], &mut self.pair.left.canon)?;
            let r_facts = facts(&right[i], &r[i], &mut self.pair.right.canon)?;
            for (what, l, r) in differing(&l_facts, &r_facts) {
                if what == "body" && same_but_for_order(&route, &l_facts, &r_facts) {
                    self.out.reordered += 1;
                } else {
                    self.run.differs(&at, (what, l, r));
                }
            }
            let needed = !turn.spec.save.is_empty() || !turn.spec.save_mail.is_empty();
            if needed && status >= REFUSED {
                self.ended.insert(turn.session);
                continue;
            }
            for (side, told, answer) in [
                (&mut self.pair.left, &mut self.told.0, &l[i]),
                (&mut self.pair.right, &mut self.told.1, &r[i]),
            ] {
                side.saved = told.remove(&turn.session).unwrap_or_default();
                let saved = side.save(&turn.spec, &answer.response).await;
                told.insert(turn.session, std::mem::take(&mut side.saved));
                saved.map_err(|e| format!("{at}: {e}"))?;
            }
        }
        Ok(())
    }

    async fn all(&mut self, waves: &[Vec<Turn>], pace: Option<u64>) -> Result<()> {
        let started = Instant::now();
        for wave in waves {
            tokio::time::sleep(APART).await;
            if let Some(pace) = pace {
                let due = wave.last().map_or(0, |t| t.at_ms) / pace;
                tokio::time::sleep_until((started + Duration::from_millis(due)).into()).await;
            }
            let left = DAY_MS - now_ms() % DAY_MS;
            if left < MIDNIGHT_MS {
                let wait = u64::try_from(left)?;
                tokio::time::sleep(Duration::from_millis(wait) + APART).await;
            }
            self.wave(wave).await?;
            self.out.waves += 1;
            // After every wave, so that a new row has its name before a list shows it.
            let at = format!("the rows after request {}", self.out.requests);
            self.rows(&at).await?;
            if self.run.report.differences.len() >= ENOUGH_DIFFERENCES {
                return Err("there are enough differences to look at".into());
            }
        }
        Ok(())
    }

    async fn rows(&mut self, at: &str) -> Result<()> {
        let (left, right) = try_join!(self.pair.left.changed(), self.pair.right.changed())?;
        if let Some(difference) = lines("rows", &left, &right) {
            self.run.differs(at, difference);
        }
        Ok(())
    }
}

/// Whether two bodies are one when the lists of `UNSORTED` are sorted.
fn same_but_for_order(route: &str, left: &Facts, right: &Facts) -> bool {
    let sorted = |facts: &Facts| {
        let mut body: serde_json::Value = serde_json::from_str(facts.get("body")?).ok()?;
        for (_, place) in UNSORTED.iter().filter(|(r, _)| *r == route) {
            body.pointer_mut(place)?
                .as_array_mut()?
                .sort_by_cached_key(ToString::to_string);
        }
        Some(body)
    };
    UNSORTED.iter().any(|(r, _)| *r == route)
        && sorted(left).is_some_and(|l| Some(l) == sorted(right))
}

/// The resident memory of this process, where the system tells.
fn memory() -> u64 {
    const PAGES_PER_MB: u64 = 256;
    std::fs::read_to_string("/proc/self/statm")
        .ok()
        .and_then(|s| s.split(' ').nth(1)?.parse::<u64>().ok())
        .map_or(0, |pages| pages / PAGES_PER_MB)
}

pub fn dir(root: &Path) -> std::path::PathBuf {
    root.join(CRATE_DIR).join(DIR)
}

/// Runs the school for as long as asked, or until the servers differ.
pub async fn traffic(
    world: &Arc<World>,
    ledger: &Ledger,
    school: &School,
    options: &Options,
) -> Result<Traffic> {
    let started = Instant::now();
    let mut out = Traffic::default();
    let mut left = options.minutes;
    let mut hour = 0;
    while left > 0 && out.differences.is_empty() {
        let minutes = left.min(HOUR);
        left -= minutes;
        let turns = school.hour(options.seed, hour, minutes)?;
        let reach = options.pace.map_or(REACH_MS, |pace| pace * TICK_MS);
        out.sessions += turns.iter().map(|t| t.session + 1).max().unwrap_or(0);
        let waves = waves(turns, options.clients, reach);
        let whole = Scenario::named(format!("traffic, hour {}", hour + 1));
        let mut pair = Pair::start(
            world,
            &run::Options {
                left: options.left.clone(),
                right: options.right.clone(),
                jobs: 1,
                coverage: None,
                show: false,
            },
            &Env::default(),
            false,
            &whole.name,
            options.plant,
        )
        .await?;
        let mut one = Hour {
            pair: &mut pair,
            run: Run::new(ledger, &whole),
            ledger,
            told: Default::default(),
            ended: BTreeSet::new(),
            addresses: 0,
            out: &mut out,
        };
        if let Err(e) = one.all(&waves, options.pace).await {
            one.run.broken("the hour could not go on", e.to_string());
        }
        let mut run = one.run;
        let (l, r) = pair.stop().await?;
        run.finish(l, r);
        out.differences.extend(run.report.differences);
        out.memory.push(memory());
        hour += 1;
    }
    out.elapsed = started.elapsed();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_named_list_may_be_in_another_order() {
        let body = |text: &str| Facts::from([("body".to_owned(), text.to_owned())]);
        let same = |route: &str, l: &str, r: &str| same_but_for_order(route, &body(l), &body(r));
        let (one, two) = (
            r#"{"user":[1,2],"progress":[{"id":1},{"id":2}]}"#,
            r#"{"user":[1,2],"progress":[{"id":2},{"id":1}]}"#,
        );
        assert!(same("GET /api/get-progress", one, two));
        assert!(
            !same("GET /api/creations", one, two),
            "a list with an order"
        );
        let other_list = one.replace("[1,2]", "[2,1]");
        assert!(!same("GET /api/get-progress", one, &other_list));
        let other_row = one.replace(r#"{"id":2}"#, r#"{"id":3}"#);
        assert!(!same("GET /api/get-progress", one, &other_row));
    }
}
