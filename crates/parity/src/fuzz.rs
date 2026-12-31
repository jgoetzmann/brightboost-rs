//! Compares two servers on requests that nobody wrote down: those of the corpus, each with one or two
//! things changed. The changes are in `mutate.rs`.
//!
//! A case is a scenario up to one of its requests, and then that request, changed. Afterwards both
//! databases are put back, so a case finds what the scenario left and nothing of another case. Its
//! number and the seed decide everything about it.
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::{Arc, LazyLock, Mutex, PoisonError},
    time::{Duration, Instant},
};

use regex::Regex;
use serde_json::Value;
use tokio::{join, task::JoinSet, try_join};

use crate::{
    Result,
    canon::APART,
    compare::{Difference, Facts, differing, etag, facts, lines},
    corpus::{Action, Names, Scenario, Spec},
    dice::Dice,
    http::{Request, header},
    ledger::{Ledger, Route},
    mutate::{Donors, Mutant, first_of_equals, mutate},
    pgproxy::PgProxy,
    recorder::Sent,
    run::{self, Pair, Run},
    server::{Env, Side, Target},
    world::World,
};

/// Cases for one pair of servers. Some limits count by account, and each address or table that grows
/// makes the next case slower.
const CASES_A_PAIR: usize = 60;
/// A mail leaves after the answer. This long after, one that only one server sent is a difference.
const LETTERS_LIMIT: Duration = Duration::from_secs(2);
const POLL: Duration = Duration::from_millis(5);
/// Of a hundred cases, how many change a request that is answered. A refusal hides what comes after it.
const ANSWERED: u64 = 85;
const REFUSED: u16 = 400;
const BROKEN: u16 = 500;
const NO_ANSWER: &str = "an answer";
/// The session check is one statement, so more of them mean that a handler ran.
const SESSION_CHECK: usize = 1;

#[derive(Clone)]
pub struct Options {
    pub run: run::Options,
    pub seed: u64,
    /// The numbers of the cases.
    pub cases: Vec<u64>,
    /// Whether the right server gets a bug that only odd requests show: of two fields with one name
    /// the first counts.
    pub plant: bool,
}

/// A difference, and how to see it again.
pub struct Found {
    pub case: u64,
    pub difference: Difference,
    /// Cases that agree in this have most likely one cause.
    pub alike: String,
}

/// What became of the changes of one kind.
#[derive(Default, Clone, Copy)]
pub struct Fate {
    pub all: usize,
    pub answered: usize,
    /// Refused after a handler had asked the database something.
    pub refused_late: usize,
    pub failed: usize,
}

#[derive(Default)]
pub struct Report {
    pub cases: usize,
    pub found: Vec<Found>,
    pub kinds: BTreeMap<&'static str, Fate>,
    /// By endpoint: the cases, and how many were answered.
    pub routes: BTreeMap<String, (usize, usize)>,
    /// Endpoints the filter leaves, that no case went to.
    pub untouched: Vec<String>,
    /// Differences that `port/differences.md` explains, by entry.
    pub explained: BTreeMap<String, usize>,
    /// Cases whose scenario did not get as far as their request.
    pub missed: Vec<String>,
    /// Cases in which the planted bug changed what the right server was asked.
    pub planted: BTreeSet<u64>,
    /// Each case, if `Options::run.show` asks for them.
    pub shown: Vec<String>,
    pub elapsed: Duration,
}

impl Report {
    fn add(&mut self, other: Self) {
        self.cases += other.cases;
        self.found.extend(other.found);
        self.missed.extend(other.missed);
        self.planted.extend(other.planted);
        self.shown.extend(other.shown);
        for (kind, fate) in other.kinds {
            let all = self.kinds.entry(kind).or_default();
            all.all += fate.all;
            all.answered += fate.answered;
            all.refused_late += fate.refused_late;
            all.failed += fate.failed;
        }
        for (route, (all, answered)) in other.routes {
            let sum = self.routes.entry(route).or_default();
            *sum = (sum.0 + all, sum.1 + answered);
        }
        for (entry, n) in other.explained {
            *self.explained.entry(entry).or_default() += n;
        }
    }
}

struct Case {
    number: u64,
    /// The place of the request in its scenario.
    action: usize,
    mutant: Mutant,
}

/// The cases of one scenario, in the order of their requests.
struct Visit {
    scenario: Scenario,
    cases: Vec<Case>,
}

impl Visit {
    /// Whether other scenarios can use its servers after it.
    fn shares(&self) -> bool {
        let plain = |action: &Action| {
            matches!(
                action,
                Action::Request(_) | Action::Together(_) | Action::Holds(_) | Action::Sql(_)
            )
        };
        self.scenario.env.is_empty()
            && self.scenario.unset.is_empty()
            && self.scenario.actions.iter().all(plain)
    }
}

/// A request of the corpus with its scenario and its place in that.
type Place = (usize, usize, Spec);

/// Which requests to change, and into what. Every endpoint gets as many cases, however often the corpus
/// asks it.
fn plan(
    scenarios: Vec<Scenario>,
    all: &[Scenario],
    names: &Names,
    ledger: &Ledger,
    options: &Options,
) -> Vec<Visit> {
    let specs = |scenarios: &[Scenario]| -> Vec<Place> {
        let mut out = Vec::new();
        for (i, one) in scenarios.iter().enumerate() {
            // Those are made from the ledger, for callers that get nowhere.
            if one.name.starts_with("refusals/") || one.name.starts_with("ended sessions/") {
                continue;
            }
            for (at, action) in one.actions.iter().enumerate() {
                // Without a table, whether that or a row that is not there comes first hangs on how
                // the reads are put together, and no database is like that. The corpus says what
                // the client hears then.
                if matches!(action, Action::Sql(sql) if sql.contains("ALTER ")) {
                    break;
                }
                if let Action::Request(spec) = action {
                    out.push((i, at, spec.clone()));
                }
            }
        }
        out
    };
    let everywhere = specs(all);
    let donors = Donors::new(everywhere.iter().map(|(_, _, spec)| spec), names, ledger);
    let mut answered: BTreeMap<String, [Vec<Place>; 2]> = BTreeMap::new();
    for (i, at, spec) in specs(&scenarios) {
        let route = ledger
            .find(&spec.method, &spec.path)
            .map_or_else(String::new, Route::key);
        let refused = spec.expect.is_some_and(|status| status >= REFUSED);
        answered.entry(route).or_default()[usize::from(refused)].push((i, at, spec));
    }
    let routes: Vec<_> = answered.into_values().collect();
    let mut cases: BTreeMap<usize, Vec<Case>> = BTreeMap::new();
    for &number in &options.cases {
        let mut dice = Dice(options.seed);
        dice = Dice(dice.next() ^ number.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let Some([good, bad]) = dice.one(&routes) else {
            continue;
        };
        let from = if bad.is_empty() || (!good.is_empty() && dice.percent(Some(ANSWERED), true)) {
            good
        } else {
            bad
        };
        let Some((scenario, action, spec)) = dice.one(from) else {
            continue;
        };
        let mutant = mutate(&mut dice, &donors, ledger, spec);
        let case = Case {
            number,
            action: *action,
            mutant,
        };
        cases.entry(*scenario).or_default().push(case);
    }
    let mut visits = Vec::new();
    for (i, mut scenario) in scenarios.into_iter().enumerate() {
        if let Some(mut cases) = cases.remove(&i) {
            cases.sort_by_key(|case| case.action);
            // So that its rows are compared too.
            scenario.own = true;
            visits.push(Visit { scenario, cases });
        }
    }
    visits
}

/// Two servers and what they were like before anybody asked them anything.
struct Bench {
    pair: Pair,
    start: Moment,
    cases: usize,
    /// Something differed, so what they do when they end says nothing new.
    differed: bool,
}

/// What both sides go back to.
struct Moment {
    rows: [crate::rows::Mark; 2],
    names: [crate::canon::Names; 2],
    saved: [BTreeMap<String, String>; 2],
    ip: [String; 2],
}

impl Moment {
    fn of(pair: &Pair) -> Result<Self> {
        let rows = |side: &Side| Ok::<_, &str>(side.tracker.as_ref().ok_or("no database")?.mark());
        let both = [&pair.left, &pair.right];
        Ok(Self {
            rows: [rows(both[0])?, rows(both[1])?],
            names: both.map(|side| side.canon.mark()),
            saved: both.map(|side| side.saved.clone()),
            ip: both.map(|side| side.ip.clone()),
        })
    }

    async fn restore(&self, pair: &mut Pair) -> Result<()> {
        for (i, side) in [&mut pair.left, &mut pair.right].into_iter().enumerate() {
            side.canon.back(&self.names[i]);
            side.saved.clone_from(&self.saved[i]);
            side.ip.clone_from(&self.ip[i]);
        }
        let (Some(left), Some(right)) = (&mut pair.left.tracker, &mut pair.right.tracker) else {
            return Ok(());
        };
        let (mut touched, more) =
            try_join!(left.touched(&self.rows[0]), right.touched(&self.rows[1]))?;
        touched.extend(more);
        try_join!(
            left.back(&self.rows[0], &touched),
            right.back(&self.rows[1], &touched)
        )?;
        Ok(())
    }
}

struct Worker {
    world: Arc<World>,
    ledger: Arc<Ledger>,
    options: Options,
    report: Report,
}

/// What came of one case.
struct Outcome {
    differences: Vec<(String, String, String)>,
    status: Option<u16>,
    statements: usize,
    /// Neither server may have survived it.
    fatal: bool,
    /// On purpose only one of them did what was asked, so only one counted it for its limits.
    parted: bool,
    /// The entry of `port/differences.md` that says why they differ.
    explained: Option<String>,
    planted: bool,
}

impl Worker {
    async fn bench(&self, visit: &Visit) -> Result<Bench> {
        let env = Env::from(&visit.scenario);
        let name = &visit.scenario.name;
        let pair = Pair::start(&self.world, &self.options.run, &env, false, name, None).await?;
        let start = Moment::of(&pair)?;
        Ok(Bench {
            pair,
            start,
            cases: 0,
            differed: false,
        })
    }

    /// Ends the servers, and compares what they only send then.
    async fn end(&mut self, mut bench: Bench, cases: &[u64]) {
        // Prisma cannot part from a database it never reached, and Node then ends with an error. A
        // case that fails before its first query would look as if it had caused that.
        let ready = Request {
            method: "GET".into(),
            target: "/api/ready".into(),
            headers: vec![("Host".into(), "parity.test".into())],
            body: None,
        };
        let Pair { left, right, .. } = &mut bench.pair;
        // Whether they still answer is what the comparison below says.
        let _ = join!(left.send(&ready), right.send(&ready));
        let whole = Scenario::named("what was sent late".into());
        let mut run = Run::new(&self.ledger, &whole);
        match bench.pair.stop().await {
            Ok((l, r)) => run.finish(l, r),
            Err(e) => run.broken("the end", e.to_string()),
        }
        if bench.differed {
            return;
        }
        for mut difference in run.report.differences {
            difference.at = format!("one of the cases {cases:?}, {}", difference.at);
            self.report.found.push(Found {
                case: cases.last().copied().unwrap_or_default(),
                alike: format!("at the end: {}", difference.what),
                difference,
            });
        }
    }

    async fn work(mut self, queue: Arc<Mutex<VecDeque<Visit>>>) -> Report {
        let mut shared: Option<Bench> = None;
        let mut done = Vec::new();
        loop {
            let next = queue
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .pop_front();
            let Some(visit) = next else { break };
            let shares = visit.shares();
            if !shares && let Some(old) = shared.take() {
                self.end(old, &std::mem::take(&mut done)).await;
            }
            let mut left = visit.cases.iter().peekable();
            while left.peek().is_some() {
                let mut bench = match shared.take() {
                    Some(bench) => bench,
                    None => match self.bench(&visit).await {
                        Ok(bench) => bench,
                        Err(e) => {
                            let what = format!("{}: {e}", visit.scenario.name);
                            self.report
                                .missed
                                .extend(left.by_ref().map(|_| what.clone()));
                            break;
                        }
                    },
                };
                let before = self.report.found.len();
                let (fresh, waiting) = (bench.cases == 0, left.len());
                let usable = match self.visit(&mut bench, &visit, &mut left, &mut done).await {
                    Ok(usable) => usable,
                    // Earlier cases may have spent what a limit allows an account, or left a page in
                    // the memory of the servers. New ones know nothing of that.
                    Err(_) if !fresh || left.len() < waiting => false,
                    Err(e) => {
                        let what = format!("{}: {e}", visit.scenario.name);
                        self.report
                            .missed
                            .extend(left.by_ref().map(|_| what.clone()));
                        false
                    }
                };
                bench.differed |= !usable || self.report.found.len() > before;
                if usable && shares && bench.cases < CASES_A_PAIR {
                    shared = Some(bench);
                } else {
                    self.end(bench, &std::mem::take(&mut done)).await;
                }
            }
        }
        if let Some(bench) = shared {
            self.end(bench, &done).await;
        }
        self.report
    }

    /// Walks through a scenario and puts each case where its request is. Stops early, with cases left,
    /// when the servers cannot be used any more, which `false` says.
    async fn visit(
        &mut self,
        bench: &mut Bench,
        visit: &Visit,
        left: &mut std::iter::Peekable<std::slice::Iter<'_, Case>>,
        done: &mut Vec<u64>,
    ) -> Result<bool> {
        let ledger = self.ledger.clone();
        let mut run = Run::new(&ledger, &visit.scenario);
        run.ours = self.options.run.right != self.options.run.left;
        run.loose = true;
        let first = visit.cases.first().map_or(0, |case| case.number);
        for side in [&mut bench.pair.left, &mut bench.pair.right] {
            side.ip = address(first, 1);
        }
        for (i, action) in visit.scenario.actions.iter().enumerate() {
            let moment = Moment::of(&bench.pair)?;
            while let Some(case) = left.next_if(|case| case.action == i) {
                bench.cases += 1;
                done.push(case.number);
                let outcome = self.case(&mut bench.pair, &visit.scenario, case).await?;
                let over = outcome.fatal || outcome.parted;
                self.note(visit, case, outcome);
                if over {
                    return Ok(false);
                }
                moment.restore(&mut bench.pair).await?;
            }
            if left.peek().is_none() {
                break;
            }
            run.act(&mut bench.pair, i, action).await?;
            // What a scenario expects to be true can depend on what was asked before it. Only what the
            // two servers do not agree on counts here.
            // A case that comes from an address of the scenario spends from its budget.
            let differs = |d: &&Difference| {
                (!d.left.is_empty() || !d.right.is_empty()) && !d.what.ends_with(REMAINING)
            };
            if let Some(first) = run.report.differences.iter().find(differs) {
                return Err(
                    format!("the servers differ before anything is changed: {first}").into(),
                );
            }
        }
        if visit.shares() {
            bench.start.restore(&mut bench.pair).await?;
        }
        Ok(true)
    }

    async fn case(&self, pair: &mut Pair, scenario: &Scenario, case: &Case) -> Result<Outcome> {
        let Mutant {
            spec,
            before,
            after,
            ..
        } = &case.mutant;
        if let Some(sql) = before {
            try_join!(pair.left.prepare(sql), pair.right.prepare(sql))?;
        }
        // What the scenario set off before is not this case's.
        letters(pair).await;
        tokio::time::sleep(APART).await;
        for side in [&mut pair.left, &mut pair.right] {
            side.ip = address(case.number, 0);
            side.proxy.as_ref().map(PgProxy::take);
        }
        let (mut left, mut right) = (pair.left.request(spec)?, pair.right.request(spec)?);
        if let Some(after) = after {
            after(&mut left);
            after(&mut right);
        }
        for request in [&mut left, &mut right] {
            move_away(request, case.number);
        }
        let planted = self.options.plant.then(|| {
            let body = right.body.as_deref()?;
            first_of_equals(std::str::from_utf8(body).ok()?)
        });
        let planted = planted.flatten();
        let is_planted = planted.is_some();
        right.body = planted.map(String::into_bytes).or(right.body);
        let at = &spec.label;
        let (l, r) = join!(
            run::in_time(at, pair.left.send(&left)),
            run::in_time(at, pair.right.send(&right))
        );
        let statements = pair
            .left
            .proxy
            .as_ref()
            .map_or(0, |proxy| proxy.take().len());
        let status = l.as_ref().ok().map(|l| l.response.status);
        let fatal = l.is_err() || r.is_err();
        let mut heard = Vec::new();
        for (side, request, answer) in [(&mut pair.left, &left, l), (&mut pair.right, &right, r)] {
            heard.push(match answer {
                Ok(answer) => facts(request, &answer, &mut side.canon).unwrap_or_else(|e| {
                    Facts::from([("an answer that can be read".into(), e.to_string())])
                }),
                Err(e) => Facts::from([(NO_ANSWER.to_owned(), e.to_string())]),
            });
        }
        for (side, facts) in [&pair.left, &pair.right].into_iter().zip(&mut heard) {
            for text in facts.values_mut() {
                named(&side.saved, text);
            }
        }
        // Express answers at a doubled slash too, where one router hands over to another.
        let route = self.ledger.find(&spec.method, &spec.path).or_else(|| {
            let path = spec.path.replacen("//", "/", 1);
            self.ledger.find(&spec.method, &path)
        });
        let route = route.map(Route::key);
        let mut differences = differing(&heard[0], &heard[1]);
        differences.retain(|(what, ..)| {
            !run::only_order(
                route.as_deref().unwrap_or_default(),
                what,
                &heard[0],
                &heard[1],
            )
        });
        if differences.len() == 1 && differences[0].0 == "header etag" && !fatal {
            // The hash of a text that is not here, and that can hold new ids: ask for the text.
            tokio::time::sleep(APART).await;
            let (l, r) = try_join!(whole(&mut pair.left, &left), whole(&mut pair.right, &right))?;
            let told = |i: usize| heard[i].get("header etag");
            let right = [told(0) == Some(&l.0), told(1) == Some(&r.0)];
            // A text with the time in it is another each time it is asked for.
            if right == [true, true] || (right == [false, false] && l.1 == r.1) {
                differences.clear();
            }
        }
        if fatal {
            // How a connection breaks is worded by chance.
            if heard.iter().all(|facts| facts.contains_key(NO_ANSWER)) {
                differences.clear();
            }
        } else {
            let (mut l, mut r) = try_join!(pair.left.changed(), pair.right.changed())?;
            for (side, rows) in [(&pair.left, &mut l), (&pair.right, &mut r)] {
                rows.iter_mut().for_each(|row| named(&side.saved, row));
            }
            if drawn(route.as_deref().unwrap_or_default(), [&l, &r], &heard) {
                differences.clear();
            } else {
                differences.extend(lines("rows", &l, &r));
            }
            let (l, r) = letters(pair).await;
            differences.extend(lines("mail and messages", &l, &r));
        }
        let ours = self.options.run.right != Target::Node;
        let explained = (!differences.is_empty())
            .then(|| on_purpose(scenario, spec, &left, &heard[0], &heard[1]))
            .flatten()
            // Two Node servers differ in nothing on purpose, but one leaves this to Postgres.
            .filter(|entry| ours || entry == TIES);
        if explained.is_some() {
            differences.clear();
        }
        // An earlier case can have spent from a budget on one side only, because of the plant.
        if self.options.plant && differences.iter().all(|(what, ..)| what == REMAINING) {
            differences.clear();
        }
        Ok(Outcome {
            differences,
            status,
            statements,
            fatal,
            parted: explained.is_some() && heard[0].get("status") != heard[1].get("status"),
            explained,
            planted: is_planted,
        })
    }

    fn note(&mut self, visit: &Visit, case: &Case, outcome: Outcome) {
        let Outcome {
            differences,
            status,
            statements,
            explained,
            planted,
            ..
        } = outcome;
        self.report.planted.extend(planted.then_some(case.number));
        if let Some(entry) = explained {
            *self.report.explained.entry(entry).or_default() += 1;
        }
        self.report.cases += 1;
        let Mutant { spec, changes, .. } = &case.mutant;
        let Some(Action::Request(origin)) = visit.scenario.actions.get(case.action) else {
            return;
        };
        let route = self.ledger.find(&origin.method, &origin.path);
        let route = route.map_or_else(|| "an unknown path".to_owned(), Route::key);
        let answered = status.is_some_and(|status| status < REFUSED);
        let failed = status.is_none_or(|status| status >= BROKEN);
        for change in changes {
            let fate = self.report.kinds.entry(change.kind).or_default();
            fate.all += 1;
            fate.answered += usize::from(answered);
            fate.refused_late += usize::from(!answered && !failed && statements > SESSION_CHECK);
            fate.failed += usize::from(failed);
        }
        let of_route = self.report.routes.entry(route.clone()).or_default();
        *of_route = (of_route.0 + 1, of_route.1 + usize::from(answered));
        let notes: Vec<_> = changes
            .iter()
            .map(|c| format!("{}: {}", c.kind, c.note))
            .collect();
        let body = spec
            .body
            .as_ref()
            .map(|b| String::from_utf8_lossy(b).into_owned());
        let body: String = body.unwrap_or_default().chars().take(1500).collect();
        let at = format!(
            "case {}, instead of step {} ({})\n  {}\n  {} {} as {} {body}",
            case.number,
            case.action,
            origin.label,
            notes.join("\n  "),
            spec.method,
            spec.path,
            spec.user,
        );
        let status = status.map_or("no answer".to_owned(), |s| s.to_string());
        if self.options.run.show {
            self.report
                .shown
                .push(format!("{status} {}: {at}", visit.scenario.name));
        }
        let what: Vec<_> = differences
            .iter()
            .map(|(what, _, _)| what.split(',').next().unwrap_or(what))
            .collect();
        let alike = format!("{route}: {}", what.join(", "));
        for (what, left, right) in differences {
            let difference = Difference {
                scenario: visit.scenario.name.clone(),
                at: at.clone(),
                what,
                left,
                right,
            };
            self.report.found.push(Found {
                case: case.number,
                difference,
                alike: alike.clone(),
            });
        }
    }
}

const CHARSETS: &str = "A JSON body in UTF-7, UTF-16 or UTF-32";
const TARGETS: &str = "A request target with characters no URL may hold";
const DEEP: &str = "JSON nested deeper than 128";
const DIGITS: &str = "A number of more than 16 digits inside stored JSON";
const MAPPED: &str = "An IPv4 client is counted by its address, however it is written";
const SHELF: &str = "One damaged machine no longer hides the shelf";
const SESSION_OBJECT: &str = "A training session given as an object, for a reflection";
const REMAINING: &str = "header ratelimit-remaining";
const TIES: &str = "XP events and badges of one moment are listed latest id first";

/// The class with a damaged machine, in `fixtures/20_school.sql`.
const DAMAGED: &str = "px-small";

/// The entries that a rule of [`on_purpose`] is for.
pub const EXPLAINED: [&str; 8] = [
    CHARSETS,
    TARGETS,
    DEEP,
    DIGITS,
    MAPPED,
    SHELF,
    TIES,
    SESSION_OBJECT,
];

/// The entry of `port/differences.md` that says why these two answers differ. Each rule looks at what
/// was sent and at what both servers answered, and is for nothing else.
fn on_purpose(
    scenario: &Scenario,
    spec: &Spec,
    sent: &Request,
    left: &Facts,
    right: &Facts,
) -> Option<String> {
    let of = |facts: &Facts, name: &str| facts.get(name).cloned().unwrap_or_default();
    let (node, rust) = (of(left, "status"), of(right, "status"));
    let kind = header(&sent.headers, "content-type")
        .unwrap_or_default()
        .to_ascii_lowercase();
    if ["utf-7", "utf-16", "utf-32"]
        .iter()
        .any(|name| kind.contains(name))
        && rust == "415"
        && of(right, "body").contains("unsupported charset")
    {
        return Some(CHARSETS.into());
    }
    // RFC 3986 has no place for these.
    let odd = |b: u8| !b.is_ascii_graphic() || b"\"<>\\^`{|}".contains(&b);
    if sent.target.bytes().any(odd) && rust == "400" && of(right, "body").is_empty() {
        return Some(TARGETS.into());
    }
    let mut depth = 0_usize;
    let mut deepest = 0;
    for b in sent.body.iter().flatten() {
        match b {
            b'[' | b'{' => depth += 1,
            b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
        deepest = deepest.max(depth);
    }
    if deepest > DEPTH && node == "500" {
        return Some(DEEP.into());
    }
    if by_mapped_address(scenario, sent, left, right) {
        return Some(MAPPED.into());
    }
    if of_damaged_shelf(scenario, sent, left, right) {
        return Some(SHELF.into());
    }
    if of_session_object(sent, left, right) {
        return Some(SESSION_OBJECT.into());
    }
    if sent.target.contains("/gamification") && node == rust {
        let shown = untied(&of(left, "body"));
        if shown.is_some() && shown == untied(&of(right, "body")) {
            return Some(TIES.into());
        }
    }
    let long = LONG_NUMBER
        .replace_all(&of(left, "body"), "<long>")
        .into_owned();
    if long.contains("<long>") && long == LONG_NUMBER.replace_all(&of(right, "body"), "<long>") {
        return Some(DIGITS.into());
    }
    let declared = spec.differs.as_ref()?;
    let (mut left, mut right) = (left.clone(), right.clone());
    let exact = declared.settle(&mut left, &mut right).is_empty() && left == right;
    exact.then(|| declared.entry.clone())
}

/// Whether a reflection names its session by an object that fits none of the caller's: Node looks for it
/// and says so, and Rust says that it cannot store that.
fn of_session_object(sent: &Request, left: &Facts, right: &Facts) -> bool {
    let is = |facts: &Facts, status: &str, error: &str| {
        facts.get("status").is_some_and(|is| is == status)
            && facts.get("body").is_some_and(|body| body.contains(error))
    };
    let body: Option<Value> = sent
        .body
        .as_deref()
        .and_then(|body| serde_json::from_slice(body).ok());
    let session = body.as_ref().and_then(|body| body.get("pdSessionId"));
    session
        .and_then(Value::as_object)
        .is_some_and(|object| !object.is_empty())
        && is(left, "404", "PD session not found")
        && is(right, "500", "Failed to create reflection")
}

/// Whether Node failed at the damaged machine in a list, and Rust left that one out. The fixtures have it in
/// one class, which a case can ask for from any scenario; a scenario that puts one elsewhere says so.
fn of_damaged_shelf(scenario: &Scenario, sent: &Request, left: &Facts, right: &Facts) -> bool {
    let is = |facts: &Facts, status: &str| facts.get("status").is_some_and(|s| s == status);
    let target = sent.target.to_ascii_lowercase();
    let (path, query) = target.split_once('?').unwrap_or((&target, ""));
    let listed = right.get("body").is_some_and(|body| match &*sent.method {
        "GET" => body.starts_with(r#"{"machines":["#),
        "HEAD" => body.is_empty(),
        _ => false,
    });
    path.trim_end_matches('/').ends_with("/great-work/machines")
        && (query.contains(DAMAGED) || declares(scenario, SHELF))
        && is(left, "500")
        && is(right, "200")
        && listed
}

/// Whether only the budgets differ, and Node counted this client with all whose address is an IPv4 one in
/// IPv6's notation.
fn by_mapped_address(scenario: &Scenario, sent: &Request, left: &Facts, right: &Facts) -> bool {
    let addresses: Vec<_> = sent
        .headers
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("x-forwarded-for"))
        .flat_map(|(_, value)| value.split(','))
        .map(|address| address.trim().to_ascii_lowercase())
        .filter(|address| !address.is_empty())
        .collect();
    let mapped = addresses.iter().any(|a| a.contains("::ffff:"));
    // Without an address the client is who connected, and where the machine has IPv6, Node writes that
    // one so too. How much the others spent depends on which cases these servers had before, but it is
    // never less than this client did.
    let left_of = |facts: &Facts| facts.get(REMAINING)?.parse::<u32>().ok();
    let connected = addresses.is_empty()
        && matches!((left_of(left), left_of(right)), (Some(node), Some(rust)) if node < rust);
    (mapped || connected || declares(scenario, MAPPED))
        && differing(left, right)
            .iter()
            .all(|(what, ..)| what == REMAINING)
}

/// Whether each server drew lots for a newcomer to an experiment, and only their draws differ.
fn drawn(route: &str, rows: [&Vec<String>; 2], heard: &[Facts]) -> bool {
    let any = |text: &str| text.replace(r#""variant":"control""#, r#""variant":"variant""#);
    let [left, right] = [0, 1].map(|i| {
        let facts = heard.get(i)?;
        let row = rows[i].first().filter(|_| rows[i].len() == 1)?;
        let told = (facts.get("status")?, any(facts.get("body")?), any(row));
        row.starts_with("+ ExperimentAssignment ").then_some(told)
    });
    route == "GET /api/experiments/:slug/variant" && left.is_some() && left == right
}

/// Whether a step of the scenario is a case of this entry, so that what it did can still show.
fn declares(scenario: &Scenario, entry: &str) -> bool {
    scenario.actions.iter().any(|action| match action {
        Action::Request(spec) => spec.differs.as_ref().is_some_and(|d| d.entry == entry),
        _ => false,
    })
}

/// An answer with XP events in which those of one moment are only their moment: which of them a list
/// begins with, and which it has no more room for, is not decided by Node.
fn untied(body: &str) -> Option<Value> {
    let mut whole: Value = serde_json::from_str(body).ok()?;
    let events = match &mut whole {
        Value::Object(fields) => {
            let name = ["recentEvents", "events"]
                .into_iter()
                .find(|name| fields.contains_key(*name));
            name.and_then(|name| fields.get_mut(name))
                .map(std::mem::take)
        }
        Value::Array(_) => Some(std::mem::take(&mut whole)),
        _ => None,
    };
    let Value::Array(events) = events? else {
        return None;
    };
    let moment = |event: &Value| event.get("createdAt").cloned();
    let all: Vec<_> = events.iter().map(moment).collect();
    // The rest of the last moment can be beyond the end.
    let alone = |event: &Value| {
        let at = moment(event);
        Some(&at) != all.last() && all.iter().filter(|one| **one == at).count() == 1
    };
    let events = events.into_iter().map(|event| {
        let shown = if alone(&event) {
            Some(event)
        } else {
            moment(&event)
        };
        shown.unwrap_or_default()
    });
    Some(Value::from(vec![whole, events.collect()]))
}

/// Prisma reads JSON nested so deep, and no deeper.
const DEPTH: usize = 128;
static LONG_NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"-?\d[\d.]{16,}(e[+-]?\d+)?").expect("a constant pattern"));

/// An address for a case, or for the scenario around it, that no other has.
fn address(case: u64, place: u64) -> String {
    let index = usize::try_from(case * 2 + place).unwrap_or(0) % (1 << 24);
    run::address(index)
}

/// What the addresses that the corpus names itself start with.
const NAMED: &str = "10.200.0.";

/// Gives a case its own addresses for those of the corpus. Servers that saw many scenarios have counted
/// those already, and on purpose not both in the same way.
fn move_away(request: &mut Request, case: u64) {
    let [.., a, b, c] = case.to_be_bytes();
    let own = format!("{}.{b}.{c}.", 11 + a % 100);
    for (name, value) in &mut request.headers {
        if name.eq_ignore_ascii_case("x-forwarded-for") {
            *value = value.replace(NAMED, &own);
        }
    }
}

/// What the request would get as a `GET` without a condition, with the `ETag` that belongs to it.
async fn whole(side: &mut Side, request: &Request) -> Result<(String, Option<String>)> {
    let mut whole = request.clone();
    whole.method = "GET".into();
    whole
        .headers
        .retain(|(name, _)| !name.eq_ignore_ascii_case("if-none-match"));
    let answer = side.send(&whole).await?;
    let hash = etag(&answer.response.decoded()?);
    let text = facts(&whole, &answer, &mut side.canon)?.remove("body");
    Ok((hash, text))
}

/// Writes the name of a saved value for it. A server can quote one so that nothing tells it from the
/// text around it, and it is not the same on both.
fn named(saved: &BTreeMap<String, String>, text: &mut String) {
    /// Shorter ones stand for themselves, and occur by chance.
    const SHORTEST: usize = 6;
    for (name, value) in saved {
        if value.len() >= SHORTEST && text.contains(value.as_str()) {
            *text = text.replace(value.as_str(), &format!("<saved {name}>"));
        }
    }
}

/// What each server sent out, once both sent as much or one had enough time to.
async fn letters(pair: &mut Pair) -> (Vec<String>, Vec<String>) {
    let started = Instant::now();
    let now = |side: &mut Side| -> usize {
        side.letters()
            .iter()
            .filter(|sent| sent.kind() != "posthog")
            .count()
    };
    while now(&mut pair.left) != now(&mut pair.right) && started.elapsed() < LETTERS_LIMIT {
        tokio::time::sleep(POLL).await;
    }
    let take = |side: &mut Side| {
        let heard = side.letters();
        let (late, now): (Vec<Sent>, Vec<Sent>) = std::mem::take(heard)
            .into_iter()
            .partition(|sent| sent.kind() == "posthog");
        *heard = late;
        let mut texts: Vec<_> = now
            .iter()
            .map(|sent| sent.render(&mut side.canon.unnumbered()))
            .collect();
        texts.sort();
        texts
    };
    (take(&mut pair.left), take(&mut pair.right))
}

/// Runs the cases on `scenarios`, taking names and values from `all` of them.
pub async fn fuzz(
    world: &Arc<World>,
    ledger: &Arc<Ledger>,
    scenarios: Vec<Scenario>,
    all: &[Scenario],
    names: &Names,
    options: &Options,
) -> Result<Report> {
    let started = Instant::now();
    let mut visits = plan(scenarios, all, names, ledger, options);
    // The ones that need servers of their own first, so that the others keep theirs.
    visits.sort_by_key(Visit::shares);
    let queue = Arc::new(Mutex::new(VecDeque::from(visits)));
    let mut workers = JoinSet::new();
    for _ in 0..options.run.jobs {
        let worker = Worker {
            world: world.clone(),
            ledger: ledger.clone(),
            options: options.clone(),
            report: Report::default(),
        };
        workers.spawn(worker.work(queue.clone()));
    }
    let mut report = Report::default();
    while let Some(done) = workers.join_next().await {
        report.add(done?);
    }
    let touched: BTreeSet<&String> = report.routes.keys().collect();
    report.untouched = ledger
        .routes
        .iter()
        .map(Route::key)
        .filter(|key| !touched.contains(key))
        .collect();
    report.found.sort_by_key(|found| found.case);
    report.elapsed = started.elapsed();
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compare::{DIFFERENCES_FILE, entries};

    #[test]
    fn every_rule_is_for_an_entry() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let page = std::fs::read_to_string(root.join(DIFFERENCES_FILE)).unwrap();
        let known = entries(&page);
        for entry in EXPLAINED {
            assert!(known.iter().any(|title| title == entry), "{entry}");
        }
    }

    #[test]
    fn the_damaged_machine_may_be_asked_for_from_anywhere() {
        let explained = |method: &str, target: &str, statuses: [&str; 2], body: &str| {
            let sent = Request {
                method: method.into(),
                target: target.into(),
                headers: Vec::new(),
                body: None,
            };
            let facts = |status: &str, body: &str| {
                Facts::from([
                    ("status".into(), status.into()),
                    ("body".into(), body.into()),
                ])
            };
            let [node, rust] = statuses;
            let shelf = Scenario::named("greatWorkMachines/shelf".into());
            of_damaged_shelf(&shelf, &sent, &facts(node, "{}"), &facts(rust, body))
        };
        let (apart, list) = (["500", "200"], r#"{"machines":[]}"#);
        // Case 4287 of seed 95.
        let twice = "/API/great-work/machines/?courseId=px-full&courseId=px-small";
        assert!(explained("GET", twice, apart, list));
        assert!(explained("HEAD", twice, apart, ""));
        // Nothing is damaged there.
        let whole = "/api/great-work/machines?courseId=px-full";
        assert!(!explained("GET", whole, apart, list));
        // The machine itself, and other answers.
        let one = "/api/great-work/machines/3?courseId=px-small";
        assert!(!explained("GET", one, apart, list));
        assert!(!explained("GET", twice, ["200", "500"], list));
        assert!(!explained("GET", twice, apart, "{}"));
    }

    #[test]
    fn a_session_given_as_an_object_is_explained_and_nothing_else() {
        let explained = |body: &str, statuses: [&str; 2]| {
            let sent = Request {
                method: "POST".into(),
                target: "/api/teacher/pd-reflections".into(),
                headers: Vec::new(),
                body: Some(body.as_bytes().to_vec()),
            };
            let facts = |status: &str, error: &str| {
                Facts::from([
                    ("status".into(), status.into()),
                    ("body".into(), format!(r#"{{"error":"{error}"}}"#)),
                ])
            };
            let left = facts(statuses[0], "PD session not found");
            let right = facts(statuses[1], "Failed to create reflection");
            of_session_object(&sent, &left, &right)
        };
        let apart = ["404", "500"];
        // Case 6569 of seed 137.
        assert!(explained(r#"{"pdSessionId":{"equals":"nope"}}"#, apart));
        assert!(!explained(r#"{"pdSessionId":{}}"#, apart));
        assert!(!explained(r#"{"pdSessionId":"nope"}"#, apart));
        assert!(!explained(r#"{"pdSessionId":["nope"]}"#, apart));
        assert!(!explained(
            r#"{"pdSessionId":{"equals":"nope"}}"#,
            ["500", "404"]
        ));
    }

    #[test]
    fn a_client_without_an_address_may_have_less_left_on_node() {
        let explained = |address: &str, node: &str, rust: &str, body: &str| {
            let sent = Request {
                method: "GET".into(),
                target: "/api/ready".into(),
                headers: vec![("X-Forwarded-For".into(), address.into())],
                body: None,
            };
            let facts = |left: &str, body: &str| {
                Facts::from([
                    (REMAINING.into(), left.into()),
                    ("body".into(), body.into()),
                ])
            };
            let whole = Scenario::named("limits".into());
            by_mapped_address(&whole, &sent, &facts(node, "{}"), &facts(rust, body))
        };
        // As GitHub's machine had it, after two requests from mapped addresses.
        assert!(explained(", ,", "997", "999", "{}"));
        assert!(explained("::ffff:203.0.113.7", "997", "999", "{}"));
        // Rust forgot to count.
        assert!(!explained("203.0.113.9", "997", "999", "{}"));
        assert!(!explained(", , 203.0.113.9", "997", "999", "{}"));
        // Rust counted this client with others.
        assert!(!explained(", ,", "999", "997", "{}"));
        // Something else differs too.
        assert!(!explained(", ,", "997", "999", "[]"));
    }
}
