//! Runs the corpus on two servers in lockstep.
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use tokio::{sync::Semaphore, task::JoinSet, try_join};

use crate::{
    Result,
    canon::{APART, Canon},
    compare::{Difference, Differs, Facts, differing, facts, has, lines},
    corpus::{Action, Scenario, Spec, Together},
    ledger::Ledger,
    order::same_but_for_order,
    plant::{How, Plant, Rewriter},
    recorder::{Lose, Sent},
    server::{Env, Exchange, Plan, Side, Stopped, Target},
    world::World,
};

/// Longer than the server's own limits, so that a server that hangs is a finding, not a hang.
const REQUEST_LIMIT: Duration = Duration::from_secs(40);
/// Answers from this status on are refusals or failures.
const REFUSED: u16 = 400;
/// What an answer without a redirect or a refusal has.
const GRANTED: std::ops::Range<u16> = 200..300;
/// A refusal can overtake a read that was started beside the check. The bytes of that read are
/// already on their way to the proxy, and must not count for the next request.
const OVERTAKEN: Duration = Duration::from_millis(1);

/// One machine serves this many pairs without the server's 1.5 s limits being hit by chance.
pub const DEFAULT_JOBS: usize = 6;

/// Fails when an answer takes longer than any limit of the servers.
pub(crate) async fn in_time<T>(at: &str, sent: impl Future<Output = Result<T>>) -> Result<T> {
    tokio::time::timeout(REQUEST_LIMIT, sent)
        .await
        .map_err(|_| format!("{at}: no answer in {} s", REQUEST_LIMIT.as_secs()))?
}

#[derive(Clone)]
pub struct Options {
    pub left: Target,
    pub right: Target,
    pub jobs: usize,
    /// Where the left server writes its V8 coverage.
    pub coverage: Option<PathBuf>,
    /// Keep what the left server answers, for whoever writes a case.
    pub show: bool,
    /// Keep the JSON that the right server answers, for the client's types.
    pub json: bool,
}

#[derive(Default)]
pub struct Report {
    pub scenarios: usize,
    pub requests: usize,
    pub differences: Vec<Difference>,
    /// The most statements a successful request of each route took on the left, and which it was.
    pub statements: BTreeMap<String, (usize, String)>,
    /// Successful requests for which the right server took more statements than the left.
    pub dearer: Vec<String>,
    pub elapsed: Duration,
    /// Each request with its answer, if `Options::show` asks for them.
    pub answers: Vec<String>,
    /// Each JSON of a 2xx of the right server with its route, and a request that got it, if
    /// `Options::json` asks for them.
    pub json: BTreeMap<(String, String), String>,
    /// Seconds per scenario, for finding the slow ones.
    pub times: Vec<(Duration, String)>,
}

impl Report {
    fn add(&mut self, other: Self) {
        self.scenarios += other.scenarios;
        self.requests += other.requests;
        self.differences.extend(other.differences);
        self.dearer.extend(other.dearer);
        self.times.extend(other.times);
        self.answers.extend(other.answers);
        self.json.extend(other.json);
        for (route, (n, by)) in other.statements {
            let most = self.statements.entry(route).or_insert((n, by.clone()));
            // The name breaks ties, so the ledger does not depend on the order of the run.
            if n > most.0 || (n == most.0 && by < most.1) {
                *most = (n, by);
            }
        }
    }
}

pub(crate) struct Pair {
    pub left: Side,
    pub right: Side,
    plant: Option<&'static Plant>,
    /// Kept alive while the pair runs.
    _rewriters: Vec<Rewriter>,
}

impl Pair {
    pub async fn start(
        world: &Arc<World>,
        options: &Options,
        env: &Env,
        clock_only: bool,
        name: &str,
        plant: Option<&'static Plant>,
    ) -> Result<Self> {
        let lose = match plant.map(|p| p.how) {
            Some(How::Lose(what)) => what,
            _ => Lose::Nothing,
        };
        let name = name.replace(|c: char| !c.is_ascii_alphanumeric() && c != '-', "_");
        let left = Plan {
            target: &options.left,
            env,
            coverage: options.coverage.as_ref(),
            lose: Lose::Nothing,
            rewrite: None,
            clock_only,
            shuffled: false,
            name: format!("{name}.left"),
        };
        let right = Plan {
            target: &options.right,
            env,
            coverage: None,
            lose,
            rewrite: match plant.map(|p| p.how) {
                Some(How::Statement(from, to)) => Some((from, to)),
                _ => None,
            },
            clock_only,
            shuffled: true,
            name: format!("{name}.right"),
        };
        let (mut left, mut right) = try_join!(Side::start(world, left), Side::start(world, right),)
            .map_err(|e| format!("{name}: {e}"))?;
        let mut rewriters = Vec::new();
        let rewrites = match plant.map(|p| p.how) {
            Some(How::Answer(ours)) => vec![(&mut right, ours)],
            Some(How::Answers(node, ours)) => vec![(&mut left, node), (&mut right, ours)],
            _ => Vec::new(),
        };
        for (side, rewrite) in rewrites {
            let proxy = Rewriter::start(world.listen().await?, side.address().to_owned(), rewrite)?;
            side.reroute(proxy.address.clone());
            rewriters.push(proxy);
        }
        Ok(Self {
            left,
            right,
            plant,
            _rewriters: rewriters,
        })
    }

    pub async fn stop(self) -> Result<(Stopped, Stopped)> {
        try_join!(self.left.stop(), self.right.stop())
    }
}

/// One scenario while it runs.
pub(crate) struct Run<'a> {
    ledger: &'a Ledger,
    show: bool,
    json: bool,
    /// The left server is Node and the right one is not, so what is declared to differ must.
    pub ours: bool,
    /// A list that no query sorts may come in another order.
    pub loose: bool,
    scenario: &'a Scenario,
    pub report: Report,
}

impl<'a> Run<'a> {
    pub fn new(ledger: &'a Ledger, scenario: &'a Scenario) -> Self {
        Self {
            ledger,
            show: false,
            json: false,
            ours: false,
            loose: false,
            scenario,
            report: Report::default(),
        }
    }

    pub fn differs(&mut self, at: &str, (what, left, right): (String, String, String)) {
        self.report.differences.push(Difference {
            scenario: self.scenario.name.clone(),
            at: at.to_owned(),
            what,
            left,
            right,
        });
    }

    fn show(&mut self, at: &str, exchange: &Exchange) -> Result<()> {
        if self.show {
            let answer = String::from_utf8_lossy(&exchange.response.decoded()?).into_owned();
            let (name, status) = (&self.scenario.name, exchange.response.status);
            self.report
                .answers
                .push(format!("{name}, {at}\n    {status} {answer}"));
        }
        Ok(())
    }

    fn keep_json(&mut self, at: &str, spec: &Spec, exchange: &Exchange) -> Result<()> {
        let response = &exchange.response;
        let is_json = response
            .header("content-type")
            .is_some_and(|kind| kind.starts_with("application/json"));
        if !self.json || !is_json || !GRANTED.contains(&response.status) || spec.method == "HEAD" {
            return Ok(());
        }
        if let Some(route) = self.ledger.find(&spec.method, &spec.path) {
            let text = String::from_utf8(response.decoded()?)?;
            let at = format!("{}, {at}", self.scenario.name);
            self.report.json.entry((route.key(), text)).or_insert(at);
        }
        Ok(())
    }

    pub fn broken(&mut self, at: &str, what: String) {
        self.differs(at, (what, String::new(), String::new()));
    }

    /// The difference a step declares, if these two servers are to have it.
    fn declared<'s>(&self, differs: Option<&'s Differs>) -> Option<&'s Differs> {
        differs.filter(|_| self.ours)
    }

    /// One step of the scenario, which is number `i`.
    pub async fn act(&mut self, pair: &mut Pair, i: usize, action: &Action) -> Result<()> {
        let at = |s: &Spec| format!("step {i}: {}", s.label);
        tokio::time::sleep(APART).await;
        match action {
            Action::Request(spec) => self.one(pair, spec, &at(spec)).await?,
            Action::Together(all) => {
                self.together(pair, all, &format!("step {i}")).await?;
            }
            Action::Locked(table, spec) => {
                let lock = format!(r#"BEGIN; LOCK TABLE "{table}" IN ACCESS EXCLUSIVE MODE"#);
                for side in [&mut pair.left, &mut pair.right] {
                    let tracker = side.tracker.as_mut().ok_or("a lock needs a database")?;
                    tracker.execute(&lock).await?;
                }
                let left = pair.left.request(spec)?;
                let right = pair.right.request(spec)?;
                let answers = try_join!(pair.left.send(&left), pair.right.send(&right));
                for side in [&mut pair.left, &mut pair.right] {
                    if let Some(tracker) = side.tracker.as_mut() {
                        tracker.execute("ROLLBACK").await?;
                    }
                }
                let (l, r) = answers?;
                self.compare(pair, spec, &at(spec), (&left, l), (&right, r))
                    .await?;
            }
            Action::Sql(sql) => {
                try_join!(pair.left.prepare(sql), pair.right.prepare(sql))
                    .map_err(|e| format!("step {i}: {e}"))?;
            }
            Action::Holds(query) => {
                let (left, right) = try_join!(pair.left.holds(query), pair.right.holds(query))
                    .map_err(|e| format!("step {i}: {e}"))?;
                for (side, answer) in [("left", left), ("right", right)] {
                    if !answer {
                        let what = format!("holds: not true on the {side}: {}", query.trim());
                        self.broken(&format!("step {i}"), what);
                    }
                }
            }
            Action::Outside(modes) => {
                pair.left.outside(modes)?;
                // A planted difference: nothing goes wrong outside the right server.
                if !matches!(pair.plant.map(|p| p.how), Some(How::NoTrouble)) {
                    pair.right.outside(modes)?;
                }
            }
            Action::Reached(calls) => {
                for (service, calls) in calls {
                    for (side, name) in [(&pair.left, "left"), (&pair.right, "right")] {
                        let had = side.reached(service, *calls).await?;
                        if had != *calls {
                            let what = format!(
                                "the {name} server called {service} {had} times, not {calls}"
                            );
                            self.broken(&format!("step {i}"), what);
                        }
                    }
                }
            }
            Action::Database(mode) => {
                for side in [&pair.left, &pair.right] {
                    side.proxy
                        .as_ref()
                        .ok_or("no database to break")?
                        .set(mode)?;
                }
            }
        }
        Ok(())
    }

    async fn all(&mut self, pair: &mut Pair) -> Result<()> {
        for (i, action) in self.scenario.actions.iter().enumerate() {
            self.act(pair, i, action).await?;
        }
        if !self.scenario.own {
            let (left, right) = try_join!(pair.left.changed(), pair.right.changed())?;
            for (side, rows) in [("left", left), ("right", right)] {
                if let Some(first) = rows.first() {
                    let what = format!(
                        "rows: read-only requests changed {} on the {side}: {first}",
                        rows.len()
                    );
                    self.broken("the end", what);
                }
            }
        }
        Ok(())
    }

    async fn one(&mut self, pair: &mut Pair, spec: &Spec, at: &str) -> Result<()> {
        let left = pair.left.request(spec)?;
        let right = pair.right.request(spec)?;
        let sent = async { try_join!(pair.left.send(&left), pair.right.send(&right)) };
        let (l, r) = in_time(at, sent).await?;
        self.compare(pair, spec, at, (&left, l), (&right, r)).await
    }

    async fn compare(
        &mut self,
        pair: &mut Pair,
        spec: &Spec,
        at: &str,
        (left, l): (&crate::http::Request, Exchange),
        (right, r): (&crate::http::Request, Exchange),
    ) -> Result<()> {
        self.report.requests += 1;
        if l.response.status >= REFUSED {
            tokio::time::sleep(OVERTAKEN).await;
        }
        let ran = [&pair.left, &pair.right].map(|s| {
            s.proxy
                .as_ref()
                .map(crate::pgproxy::PgProxy::take)
                .unwrap_or_default()
        });
        let took = [ran[0].len(), ran[1].len()];
        self.show(
            &format!("{at} ({} and {} statements)", took[0], took[1]),
            &l,
        )?;
        self.keep_json(at, spec, &r)?;
        // A query that Node gave up on while its table was locked runs later, among another request's.
        let countable = !self
            .scenario
            .actions
            .iter()
            .any(|a| matches!(a, Action::Locked(..)));
        // A refusal has no budget: the port may start reading beside the session check, and what
        // that costs a refused caller does not matter.
        if countable && l.response.status < REFUSED {
            if let Some(route) = self.ledger.find(&spec.method, &spec.path) {
                let by = format!("{}: {}", self.scenario.name, spec.label);
                let mut one = Report::default();
                one.statements.insert(route.key(), (took[0], by));
                self.report.add(one);
            }
            if took[1] > took[0] {
                let [node, rust] = ran.each_ref().map(|all| {
                    let all: Vec<_> = all.iter().map(|s| start_of(s)).collect();
                    all.join("; ")
                });
                self.report.dearer.push(format!(
                    "{} {at}: {} statements, not {}: {rust}\n  where the left ran: {node}",
                    self.scenario.name, took[1], took[0],
                ));
            }
        }
        let status = l.response.status;
        match spec.expect {
            Some(want) if want == status => {}
            want => {
                let want = want.map_or_else(|| "nothing; add it".into(), |w| w.to_string());
                let body = String::from_utf8_lossy(&l.response.decoded()?).into_owned();
                let body: String = body.chars().take(400).collect();
                self.broken(
                    at,
                    format!("expected {want}, the left server answered {status} {body}"),
                );
            }
        }
        let mut l_facts = facts(left, &l, &mut pair.left.canon)?;
        let mut r_facts = facts(right, &r, &mut pair.right.canon)?;
        if let Some(differs) = self.declared(spec.differs.as_ref()) {
            for wrong in differs.settle(&mut l_facts, &mut r_facts) {
                self.differs(at, wrong);
            }
        }
        let route = self.ledger.find(&spec.method, &spec.path);
        let route = route.map(crate::ledger::Route::key).unwrap_or_default();
        for difference in differing(&l_facts, &r_facts) {
            if !self.loose || !only_order(&route, &difference.0, &l_facts, &r_facts) {
                self.differs(at, difference);
            }
        }
        if self.scenario.own {
            self.rows(pair, at).await?;
        }
        let saved = try_join!(
            pair.left.save(spec, &l.response),
            pair.right.save(spec, &r.response)
        );
        saved.map(|_| ()).map_err(|e| format!("{at}: {e}").into())
    }

    /// Spoils the right database if that is the planted difference.
    async fn spoil(pair: &mut Pair) -> Result<()> {
        if let Some(How::Rows(sql)) = pair.plant.map(|p| p.how)
            && let Some(tracker) = pair.right.tracker.as_mut()
        {
            tracker.execute(sql).await?;
        }
        Ok(())
    }

    async fn rows(&mut self, pair: &mut Pair, at: &str) -> Result<()> {
        Self::spoil(pair).await?;
        let (left, right) = try_join!(pair.left.changed(), pair.right.changed())?;
        if let Some(difference) = lines("rows", &left, &right) {
            self.differs(at, difference);
        }
        Ok(())
    }

    /// Which of several simultaneous requests wins is chance, so the answers are compared as a
    /// set: sorted by what is not random in them.
    async fn together(&mut self, pair: &mut Pair, all: &Together, at: &str) -> Result<()> {
        let specs = &all.specs;
        let build = |side: &mut Side| {
            specs
                .iter()
                .map(|s| side.request(s))
                .collect::<Result<Vec<_>>>()
        };
        let left = build(&mut pair.left)?;
        let right = build(&mut pair.right)?;
        let (l, r) = if let Some(hold) = &all.hold {
            let sent = async {
                try_join!(
                    pair.left.send_queued(&left, hold, all),
                    pair.right.send_queued(&right, hold, all)
                )
            };
            let ((l, queued), (r, _)) = in_time(at, sent).await?;
            // The right server may take its locks elsewhere; then its answers show whether that
            // is right. On the left it means that the case does not do what it says.
            if !queued {
                self.broken(
                    at,
                    "a request did not wait for the lock that is held".into(),
                );
            }
            (l, r)
        } else {
            let sent = async {
                try_join!(
                    pair.left.send_together(&left),
                    pair.right.send_together(&right)
                )
            };
            in_time(at, sent).await?
        };
        self.report.requests += specs.len();
        for (spec, answer) in specs.iter().zip(&l) {
            self.show(&format!("{at}: {}", spec.label), answer)?;
        }
        for (spec, answer) in specs.iter().zip(&r) {
            self.keep_json(&format!("{at}: {}", spec.label), spec, answer)?;
        }
        let declared = self.declared(all.differs.as_ref());
        for (side, answers) in [("left", &l), ("right", &r)] {
            let mut want = all.statuses.clone();
            if let Some(differs) = declared.filter(|_| side == "right") {
                differs.replace_status(&mut want)?;
            }
            let mut got: BTreeMap<u16, usize> = BTreeMap::new();
            for e in answers {
                *got.entry(e.response.status).or_default() += 1;
            }
            // Only the left one is held to the corpus; the right one is compared with the left.
            let ours = side == "left" || all.chance;
            if ours && got != want {
                self.broken(
                    at,
                    format!("expected statuses {want:?}, the {side} server answered {got:?}"),
                );
            }
        }
        for side in [&pair.left, &pair.right] {
            // Not a count of any one route.
            side.proxy.as_ref().map(crate::pgproxy::PgProxy::take);
        }
        if let Some(differs) = declared {
            let left = (&left, &l, &pair.left.canon, &differs.node);
            let right = (&right, &r, &pair.right.canon, &differs.rust);
            for (side, (requests, answers, canon, stated)) in [("left", left), ("right", right)] {
                let mut found = false;
                for (request, answer) in requests.iter().zip(answers) {
                    found |= has(&facts(request, answer, &mut canon.unnumbered())?, stated);
                }
                if !found {
                    self.broken(
                        at,
                        format!("not as declared on the {side}: no answer has {stated:?}"),
                    );
                }
            }
        }
        if all.chance {
            Self::spoil(pair).await?;
            try_join!(pair.left.rebase(), pair.right.rebase())?;
            return Ok(());
        }
        let (l, l_left) = as_set(&left, &l, &mut pair.left.canon)?;
        let (r, r_left) = as_set(&right, &r, &mut pair.right.canon)?;
        if let Some(difference) = lines(COUNTDOWN, &l_left, &r_left) {
            self.differs(at, difference);
        }
        for (i, (l, r)) in l.iter().zip(&r).enumerate() {
            for difference in differing(l, r) {
                self.differs(&format!("{at}, answer {i} in sorted order"), difference);
            }
        }
        self.rows(pair, at).await
    }

    /// Compares what the two servers sent out and how they ended.
    pub fn finish(&mut self, left: Stopped, right: Stopped) {
        const AT: &str = "after the server stopped";
        if left.status != right.status {
            self.differs(
                AT,
                (
                    "exit status".into(),
                    left.status.clone(),
                    right.status.clone(),
                ),
            );
        }
        if let Some(difference) = lines("rows", &left.rows, &right.rows) {
            self.differs(AT, difference);
        }
        let (mut left, mut right) = (left, right);
        for kind in ["mail", "slack", "posthog", "http"] {
            let l = rendered(&left.sent, kind, &mut left.canon);
            let r = rendered(&right.sent, kind, &mut right.canon);
            if let Some(difference) = lines(kind, &l, &r) {
                self.differs(AT, difference);
            }
        }
    }
}

/// Whether two bodies are the same but for lists that no query sorts.
pub(crate) fn only_order(route: &str, what: &str, left: &Facts, right: &Facts) -> bool {
    match (left.get(what), right.get(what)) {
        (Some(l), Some(r)) if what == "body" => same_but_for_order(route, l, r).is_ok(),
        _ => false,
    }
}

/// What a limiter says is left. The request that arrives first gets the highest number, and it
/// need not be the one that wins, so of simultaneous requests the numbers are a set of their own.
const COUNTDOWN: &str = "header ratelimit-remaining";

/// Enough of a statement to tell which it is.
fn start_of(statement: &str) -> String {
    const SHOWN: usize = 60;
    let words: Vec<_> = statement.split_whitespace().collect();
    words.join(" ").chars().take(SHOWN).collect()
}

fn as_set(
    requests: &[crate::http::Request],
    answers: &[Exchange],
    canon: &mut Canon,
) -> Result<(Vec<Facts>, Vec<String>)> {
    let mut all = Vec::new();
    for (request, answer) in requests.iter().zip(answers) {
        let mut scratch = canon.unnumbered();
        let mut key = facts(request, answer, &mut scratch)?;
        key.remove(COUNTDOWN);
        all.push((format!("{key:?}"), request, answer));
    }
    all.sort_by(|a, b| a.0.cmp(&b.0));
    let mut countdown = Vec::new();
    let mut sorted = Vec::new();
    for (_, request, answer) in all {
        let mut one = facts(request, answer, canon)?;
        countdown.extend(one.remove(COUNTDOWN));
        sorted.push(one);
    }
    countdown.sort();
    Ok((sorted, countdown))
}

fn rendered(sent: &[Sent], kind: &str, canon: &mut Canon) -> Vec<String> {
    let mut unnumbered = canon.unnumbered();
    let mut all: Vec<(String, &Sent)> = sent
        .iter()
        .filter(|s| s.kind() == kind)
        .map(|s| (s.render(&mut unnumbered), s))
        .collect();
    all.sort_by(|a, b| a.0.cmp(&b.0));
    all.into_iter().map(|(_, s)| s.render(canon)).collect()
}

/// An address no other scenario has, so limiters do not add up across scenarios.
pub(crate) fn address(index: usize) -> String {
    format!(
        "10.{}.{}.{}",
        index >> 16 & 255,
        index >> 8 & 255,
        index & 255
    )
}

async fn scenario(
    pair: &mut Pair,
    ledger: &Ledger,
    scenario: &Scenario,
    index: usize,
    options: &Options,
) -> Report {
    let started = Instant::now();
    pair.left.begin(address(index), !scenario.own);
    pair.right.begin(address(index), !scenario.own);
    for side in [&pair.left, &pair.right] {
        // The connections opened while starting.
        side.proxy.as_ref().map(crate::pgproxy::PgProxy::take);
    }
    // In a planted run, the plant plays our part.
    let ours = options.right != Target::Node || pair.plant.is_some();
    let mut run = Run {
        ledger,
        show: options.show,
        json: options.json,
        ours: ours && options.left == Target::Node,
        loose: false,
        scenario,
        report: Report {
            scenarios: 1,
            ..Report::default()
        },
    };
    if let Err(e) = run.all(pair).await {
        run.broken("the harness could not go on", e.to_string());
    }
    run.report
        .times
        .push((started.elapsed(), scenario.name.clone()));
    run.report
}

async fn own_pair(
    world: Arc<World>,
    options: Options,
    ledger: Arc<Ledger>,
    one: Scenario,
    index: usize,
    plant: Option<&'static Plant>,
) -> Report {
    let failed = |what: String| {
        let mut report = Report::default();
        report.differences.push(Difference {
            scenario: one.name.clone(),
            at: "the harness could not go on".into(),
            what,
            left: String::new(),
            right: String::new(),
        });
        report
    };
    let mut pair = match Pair::start(
        &world,
        &options,
        &Env::from(&one),
        !one.own,
        &one.name,
        plant,
    )
    .await
    {
        Ok(pair) => pair,
        Err(e) => return failed(e.to_string()),
    };
    let mut report = scenario(&mut pair, &ledger, &one, index, &options).await;
    match pair.stop().await {
        Err(e) => report.add(failed(e.to_string())),
        Ok((left, right)) => {
            let mut run = Run {
                ledger: &ledger,
                show: false,
                json: false,
                ours: false,
                loose: false,
                scenario: &one,
                report: Report::default(),
            };
            run.finish(left, right);
            report.add(run.report);
        }
    }
    report
}

/// The read-only scenarios of one lane, one after another on the same two servers.
async fn lane(
    world: Arc<World>,
    options: Options,
    ledger: Arc<Ledger>,
    all: Vec<(usize, Scenario)>,
    number: usize,
) -> Report {
    // Stands for the lane in messages about its start and end.
    let whole = Scenario {
        name: format!("read-only lane {number}"),
        own: false,
        env: BTreeMap::new(),
        unset: Vec::new(),
        actions: Vec::new(),
    };
    let mut run = Run {
        ledger: &ledger,
        show: false,
        json: false,
        ours: false,
        loose: false,
        scenario: &whole,
        report: Report::default(),
    };
    let started = Pair::start(&world, &options, &Env::default(), true, &whole.name, None).await;
    let mut pair = match started {
        Ok(pair) => pair,
        Err(e) => {
            run.broken("start", e.to_string());
            return run.report;
        }
    };
    for (index, one) in &all {
        let report = scenario(&mut pair, &ledger, one, *index, &options).await;
        run.report.add(report);
    }
    match pair.stop().await {
        Ok((left, right)) => run.finish(left, right),
        Err(e) => run.broken("stop", e.to_string()),
    }
    run.report
}

pub async fn corpus(
    world: &Arc<World>,
    ledger: &Arc<Ledger>,
    scenarios: Vec<Scenario>,
    options: &Options,
) -> Result<Report> {
    let started = Instant::now();
    let remote = [&options.left, &options.right]
        .iter()
        .any(|t| matches!(t, Target::Url(_)));
    let (own, shared): (Vec<_>, Vec<_>) =
        scenarios.into_iter().enumerate().partition(|(_, s)| s.own);
    let mut lanes = vec![Vec::new(); options.jobs.min(shared.len())];
    for (i, one) in shared.into_iter().enumerate() {
        let count = lanes.len();
        lanes[i % count].push(one);
    }
    let gate = Arc::new(Semaphore::new(options.jobs));
    let mut tasks = JoinSet::new();
    for (number, all) in lanes.into_iter().enumerate() {
        let (world, options, ledger) = (world.clone(), options.clone(), ledger.clone());
        let gate = gate.clone();
        tasks.spawn(async move {
            let _permit = gate.acquire_owned().await;
            lane(world, options, ledger, all, number).await
        });
    }
    if remote && !own.is_empty() {
        println!(
            "{} scenarios need a server and database of their own and are skipped for a URL",
            own.len()
        );
    } else {
        for (index, one) in own {
            let (world, options, ledger) = (world.clone(), options.clone(), ledger.clone());
            let gate = gate.clone();
            tasks.spawn(async move {
                let _permit = gate.acquire_owned().await;
                own_pair(world, options, ledger, one, index, None).await
            });
        }
    }
    let mut report = Report::default();
    while let Some(done) = tasks.join_next().await {
        report.add(done?);
    }
    report
        .differences
        .sort_by(|a, b| (&a.scenario, &a.at).cmp(&(&b.scenario, &b.at)));
    report.elapsed = started.elapsed();
    Ok(report)
}

/// Runs each planted difference alone. `Err` lists the plants that were missed or that made
/// something else differ.
pub async fn planted(
    world: &Arc<World>,
    ledger: &Arc<Ledger>,
    scenarios: &[Scenario],
    options: &Options,
    plants: &'static [Plant],
) -> Result<Vec<(&'static str, std::result::Result<String, String>)>> {
    let gate = Arc::new(Semaphore::new(options.jobs));
    let mut tasks = JoinSet::new();
    for (i, plant) in plants.iter().enumerate() {
        let one = scenarios
            .iter()
            .find(|s| s.name == plant.scenario)
            .cloned()
            .ok_or_else(|| format!("no scenario {}", plant.scenario))?;
        let (world, options, ledger) = (world.clone(), options.clone(), ledger.clone());
        let gate = gate.clone();
        tasks.spawn(async move {
            let _permit = gate.acquire_owned().await;
            let report = own_pair(world, options, ledger, one, i, Some(plant)).await;
            (i, plant, report)
        });
    }
    let mut out = Vec::new();
    while let Some(done) = tasks.join_next().await {
        let (i, plant, report) = done?;
        let found = &report.differences;
        let stray: Vec<String> = found
            .iter()
            .filter(|d| !plant.found_as.iter().any(|f| d.what.starts_with(f)))
            .map(ToString::to_string)
            .collect();
        let missing = plant
            .found_as
            .iter()
            .find(|f| !found.iter().any(|d| d.what.starts_with(**f)));
        let verdict = match (found.first(), missing) {
            _ if !stray.is_empty() => {
                let stray = stray.join("\n");
                Err(format!("something else was reported:\n{stray}"))
            }
            (Some(first), None) => Ok(first.to_string()),
            (_, missing) => Err(format!("not reported: {}", missing.unwrap_or(&"anything"))),
        };
        out.push((i, plant.name, verdict));
    }
    out.sort_by_key(|(i, _, _)| *i);
    Ok(out.into_iter().map(|(_, n, v)| (n, v)).collect())
}
