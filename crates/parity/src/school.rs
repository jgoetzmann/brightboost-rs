//! Writes the timetable of a made-up school hour: who does what, when, and in what order. The people
//! are in `traffic/school.sql` and what they do is in `traffic/sessions.toml`. The same seed gives the
//! same hour.
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::Path,
};

use serde::Deserialize;

use crate::{
    Result,
    corpus::{self, Spec},
    ledger::{Ledger, Route},
};

/// Five classes of a small school, each as big as a full classroom.
const CLASSES: u64 = 5;
const PUPILS: u64 = 24;
/// Children, or learners, who are invited in the hour. Each can be once, and an hour asks for a few.
const NEWCOMERS: u64 = 10;
const COHORTS: u64 = 2;
const LEARNERS: u64 = 10;
/// Ten to twenty people are then busy at any moment, which is what two or three classes make.
const SESSIONS_PER_MINUTE: u64 = 5;
/// How long somebody looks at an answer before the next request.
const THINKS_MS: (u64, u64) = (300, 6000);
const MINUTE_MS: u64 = 60_000;
const PERCENT: u64 = 100;
/// The seeds of two hours of one run are this far apart; any odd number does.
const HOUR_STEP: u64 = 0x9e37_79b9_7f4a_7c15;

/// SplitMix64: small, and the same on every machine and in every version.
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// From `low` to `high`, both included.
    fn between(&mut self, low: u64, high: u64) -> u64 {
        low + self.next() % (high.saturating_sub(low) + 1)
    }

    fn one<'a, T>(&mut self, all: &'a [T]) -> Option<&'a T> {
        let last = u64::try_from(all.len()).ok()?.checked_sub(1)?;
        all.get(usize::try_from(self.between(0, last)).ok()?)
    }

    fn percent(&mut self, n: Option<u64>, otherwise: bool) -> bool {
        n.map_or(otherwise, |n| self.between(1, PERCENT) <= n)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Who {
    Pupil,
    Child,
    Teacher,
    Facilitator,
    Learner,
    GuestLearner,
    Admin,
    /// Somebody new each time.
    Visitor,
    CohortVisitor,
}

/// What a request does with something others use too. Two that read, or two that add, can go at the
/// same time and still be answered as if they had not; any other two go one after the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    Read,
    Add,
    Change,
}

/// Every write adds to it, and what counts the whole school reads it.
const EVERYTHING: &str = "everything";
/// The names, the list and the settings of a class or cohort.
const CLASS: &str = "class";
/// What its members made and finished.
const WORK: &str = "work";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Template {
    name: String,
    who: Who,
    /// Somebody of the same class or cohort who takes part.
    with: Option<Who>,
    weight: u64,
    #[serde(default)]
    once: bool,
    rounds: Option<(u64, u64)>,
    start: Vec<toml::Table>,
    #[serde(default)]
    round: Vec<toml::Table>,
    #[serde(default)]
    end: Vec<toml::Table>,
}

type Names = BTreeMap<String, String>;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct School {
    list: BTreeMap<String, Vec<Names>>,
    session: Vec<Template>,
}

/// What a step has on top of a step of the corpus.
#[derive(Debug, Default, Deserialize)]
struct Extra {
    sometimes: Option<u64>,
    again: Option<u64>,
    draw: Option<String>,
    #[serde(default)]
    one_of: Vec<Vec<toml::Table>>,
    #[serde(default)]
    access: BTreeMap<String, Access>,
}

const EXTRA: [&str; 5] = ["sometimes", "again", "draw", "one_of", "access"];

/// One request in the timetable.
#[derive(Debug, Clone)]
pub struct Turn {
    pub at_ms: u64,
    pub session: usize,
    pub spec: Spec,
    pub access: BTreeMap<String, Access>,
}

struct Person {
    id: String,
    group: String,
    names: Names,
}

fn person(who: Who, group: u64, n: u64) -> Person {
    let class = |id: String| (id, format!("tr-c{group}"), format!("TRCLS{group}"));
    let cohort = |id: String| (id, format!("tr-co{group}"), format!("TRCOH{group}"));
    let (id, course, code) = match who {
        Who::Pupil => class(format!("tr-p{group}-{n}")),
        Who::Child => class(format!("tr-h{group}-{n}")),
        Who::Teacher => class(format!("tr-t{group}")),
        Who::Facilitator => cohort(format!("tr-f{group}")),
        Who::Learner => cohort(format!("tr-l{group}-{n}")),
        Who::GuestLearner => cohort(format!("tr-g{group}-{n}")),
        Who::CohortVisitor => cohort(format!("tr-w{n}")),
        Who::Visitor => (format!("tr-v{n}"), "nowhere".into(), String::new()),
        Who::Admin => ("admin".into(), "nowhere".into(), String::new()),
    };
    let names = [
        ("me", id.clone()),
        ("email", format!("{id}@parity.example")),
        ("class", group.to_string()),
        ("course", course.clone()),
        ("code", code),
    ];
    Person {
        id,
        group: course,
        names: names.map(|(k, v)| (k.to_owned(), v)).into(),
    }
}

/// How many groups there are and how many of this kind in each.
fn size(who: Who) -> (u64, u64) {
    match who {
        Who::Pupil => (CLASSES, PUPILS),
        Who::Child => (CLASSES, NEWCOMERS),
        Who::Teacher => (CLASSES, 1),
        Who::Facilitator => (COHORTS, 1),
        Who::Learner => (COHORTS, LEARNERS),
        Who::GuestLearner => (COHORTS, NEWCOMERS),
        Who::Admin | Who::Visitor | Who::CohortVisitor => (1, 1),
    }
}

/// What a request does to the class and its work unless the step says otherwise.
fn usual(who: Who, method: &str) -> &'static [(&'static str, Access)] {
    use Access::{Add, Change, Read};
    let writes = method != "GET";
    match (who, writes) {
        (Who::Pupil | Who::Child | Who::Learner | Who::GuestLearner, false) => &[(CLASS, Read)],
        (Who::Pupil | Who::Child | Who::Learner | Who::GuestLearner, true) => {
            &[(CLASS, Read), (WORK, Add), (EVERYTHING, Add)]
        }
        (Who::Teacher | Who::Facilitator, false) => &[(CLASS, Read), (WORK, Read)],
        (Who::Teacher | Who::Facilitator, true) => {
            &[(CLASS, Change), (WORK, Change), (EVERYTHING, Add)]
        }
        (Who::Admin | Who::Visitor | Who::CohortVisitor, false) => &[],
        (Who::Admin | Who::Visitor | Who::CohortVisitor, true) => &[(EVERYTHING, Add)],
    }
}

/// One session while it is written.
struct Session<'a> {
    school: &'a School,
    dice: &'a mut Dice,
    names: Names,
    who: Who,
    people: Vec<String>,
    group: String,
    specs: Vec<(Spec, BTreeMap<String, Access>)>,
}

impl Session<'_> {
    /// Fills in what is drawn or known now, the innermost braces first. What only the server's
    /// answers tell stays as it is.
    fn text(&mut self, text: &str) -> Result<String> {
        let mut out = text.to_owned();
        let mut from = 0;
        while let Some(end) = out[from..].find("}}").map(|i| from + i) {
            let start = out[..end].rfind("{{").ok_or("}} without {{")?;
            let name = out[start + 2..end].to_owned();
            let value = if let Some(known) = self.names.get(&name) {
                known.clone()
            } else if let Some(range) = name.strip_prefix("int:") {
                let (low, high) = range.split_once(':').ok_or("int:LOW:HIGH")?;
                self.dice.between(low.parse()?, high.parse()?).to_string()
            } else if let Some(all) = name.strip_prefix("pick:") {
                let all: Vec<&str> = all.split('|').collect();
                (*self.dice.one(&all).ok_or("pick: from nothing")?).to_owned()
            } else if name == "uuid" {
                let (a, b) = (self.dice.next(), self.dice.next());
                let hex = format!("{a:016x}{b:016x}");
                format!(
                    "{}-{}-4{}-8{}-{}",
                    &hex[..8],
                    &hex[8..12],
                    &hex[13..16],
                    &hex[17..20],
                    &hex[20..]
                )
            } else {
                from = end + 2;
                continue;
            };
            out.replace_range(start..end + 2, &value);
            from = start;
        }
        Ok(out)
    }

    fn value(&mut self, value: &mut toml::Value) -> Result<()> {
        match value {
            toml::Value::String(s) => *s = self.text(s)?,
            toml::Value::Array(all) => {
                for one in all {
                    self.value(one)?;
                }
            }
            toml::Value::Table(t) => {
                for (_, one) in t.iter_mut() {
                    self.value(one)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn run(&mut self, steps: &[toml::Table]) -> Result<()> {
        steps.iter().try_for_each(|s| self.step(s))
    }

    fn step(&mut self, step: &toml::Table) -> Result<()> {
        let mut step = step.clone();
        let extra: toml::Table = EXTRA
            .iter()
            .filter_map(|k| Some(((*k).to_owned(), step.remove(*k)?)))
            .collect();
        let extra: Extra = extra.try_into()?;
        if !self.dice.percent(extra.sometimes, true) {
            return Ok(());
        }
        if let Some(list) = &extra.draw {
            let all = self.school.list.get(list).ok_or("draw: no such list")?;
            let one = self.dice.one(all).ok_or("draw: an empty list")?;
            self.names.extend(one.clone());
        }
        if let Some(steps) = self.dice.one(&extra.one_of) {
            return self.run(steps);
        }
        if step.is_empty() {
            return Ok(());
        }
        let mut step = toml::Value::Table(step);
        self.value(&mut step)?;
        let user = match self.who {
            Who::Admin => "admin",
            _ => "raw:Bearer {{token}}",
        };
        for spec in corpus::specs(step, user)? {
            let mut access: BTreeMap<String, Access> = self
                .people
                .iter()
                .map(|id| (format!("person {id}"), Access::Change))
                .collect();
            let usual = usual(self.who, &spec.method).iter();
            let all = usual
                .map(|(k, a)| (*k, *a))
                .chain(extra.access.iter().map(|(k, a)| (k.as_str(), *a)));
            for (key, how) in all {
                let shared = if [CLASS, WORK].contains(&key) {
                    format!("{key} of {}", self.group)
                } else {
                    key.to_owned()
                };
                access.insert(shared, how);
                // A read that writes on first use is counted like any other write.
                if how != Access::Read && key != EVERYTHING {
                    access.insert(EVERYTHING.into(), Access::Add);
                }
            }
            self.specs.push((spec.clone(), access.clone()));
            if self.dice.percent(extra.again, false) {
                let mut again = spec;
                again.save.clear();
                again.save_mail.clear();
                self.specs.push((again, access));
            }
        }
        Ok(())
    }
}

impl School {
    pub fn load(dir: &Path) -> Result<Self> {
        let file = dir.join("sessions.toml");
        let text =
            std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        Ok(toml::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))?)
    }

    /// The SQL that puts everybody in the database.
    pub fn people(dir: &Path) -> Result<String> {
        let mut sql = std::fs::read_to_string(dir.join("school.sql"))?;
        for (name, n) in [
            ("{classes}", CLASSES),
            ("{pupils}", PUPILS),
            ("{newcomers}", NEWCOMERS),
            ("{cohorts}", COHORTS),
            ("{learners}", LEARNERS),
        ] {
            sql = sql.replace(name, &n.to_string());
        }
        Ok(sql)
    }

    /// The requests of one hour, or of its first minutes, by the time they are due. Everybody's own
    /// are in order.
    pub fn hour(&self, seed: u64, hour: u64, minutes: u64) -> Result<Vec<Turn>> {
        let mut dice = Dice(seed.wrapping_add(hour.wrapping_mul(HOUR_STEP)));
        let mut done: BTreeSet<(String, String)> = BTreeSet::new();
        let mut turns = Vec::new();
        let count = usize::try_from(minutes * SESSIONS_PER_MINUTE)?;
        for number in 0..count {
            // One of each kind first, so that a short run has them all.
            let mut template = match self.session.get(number) {
                Some(first) => first,
                None => self.drawn(&mut dice)?,
            };
            let mut people = self.cast(template, number, &done, &mut dice);
            while people.is_empty() {
                template = self.drawn(&mut dice)?;
                people = self.cast(template, number, &done, &mut dice);
            }
            for one in &people {
                done.insert((template.name.clone(), one.id.clone()));
            }
            let mut names = people[0].names.clone();
            if let Some(other) = people.get(1) {
                names.insert("other".into(), other.id.clone());
            }
            let mut session = Session {
                school: self,
                dice: &mut dice,
                names,
                who: template.who,
                group: people[0].group.clone(),
                people: people.iter().map(|p| p.id.clone()).collect(),
                specs: Vec::new(),
            };
            let written = (|| {
                session.run(&template.start)?;
                let (low, high) = template.rounds.unwrap_or_default();
                for _ in 0..session.dice.between(low, high) {
                    session.run(&template.round)?;
                }
                session.run(&template.end)
            })();
            written.map_err(|e: Box<dyn std::error::Error + Send + Sync>| {
                format!("{}: {e}", template.name)
            })?;
            let specs = session.specs;
            let mut at_ms = dice.between(0, minutes * MINUTE_MS);
            for (mut spec, access) in specs {
                spec.label = format!("{} ({})", spec.label, template.name);
                turns.push(Turn {
                    at_ms,
                    session: number,
                    spec,
                    access,
                });
                at_ms += dice.between(THINKS_MS.0, THINKS_MS.1);
            }
        }
        turns.sort_by_key(|t| (t.at_ms, t.session));
        Ok(turns)
    }

    /// A kind of session by its weight.
    fn drawn(&self, dice: &mut Dice) -> Result<&Template> {
        let all: u64 = self.session.iter().map(|t| t.weight).sum();
        let mut n = dice.between(1, all);
        for one in &self.session {
            if n <= one.weight {
                return Ok(one);
            }
            n -= one.weight;
        }
        Err("no session has a weight".into())
    }

    /// Who does it: one person, or two of one class. Nobody, if everybody has done it once.
    fn cast(
        &self,
        template: &Template,
        number: usize,
        done: &BTreeSet<(String, String)>,
        dice: &mut Dice,
    ) -> Vec<Person> {
        if matches!(template.who, Who::Visitor | Who::CohortVisitor) {
            let cohort = dice.between(1, COHORTS);
            return vec![person(template.who, cohort, number as u64)];
        }
        let mut free = |who: Who, only: Option<u64>, once: bool| {
            let (groups, each) = size(who);
            let all: Vec<(u64, u64)> = (1..=groups)
                .filter(|g| only.is_none_or(|o| o == *g))
                .flat_map(|g| (1..=each).map(move |n| (g, n)))
                .filter(|(g, n)| {
                    !once || !done.contains(&(template.name.clone(), person(who, *g, *n).id))
                })
                .collect();
            dice.one(&all).copied()
        };
        // Two people: the second one is new, the first may do it again.
        let once = template.once && template.with.is_none();
        let Some((group, n)) = free(template.who, None, once) else {
            return Vec::new();
        };
        let mut people = vec![person(template.who, group, n)];
        if let Some(with) = template.with {
            match free(with, Some(group), true) {
                Some((group, n)) => people.push(person(with, group, n)),
                None => return Vec::new(),
            }
        }
        people
    }
}

fn apart(a: &Turn, b: &Turn) -> bool {
    a.access.iter().any(|(key, how)| {
        b.access
            .get(key)
            .is_some_and(|other| other != how || *how == Access::Change)
    })
}

/// The route a request goes to, as the ledger names it. `*` answers what a browser asks first.
pub fn endpoint(ledger: &Ledger, method: &str, target: &str) -> String {
    ledger
        .find(method, target)
        .map_or_else(|| format!("{method} *"), Route::key)
}

/// Groups the requests into waves. Those of one wave are sent at once: each is somebody else's, none
/// is due more than `reach_ms` after the first, and none changes what another one of them uses, so that
/// the order in which a server gets to them shows nowhere.
pub fn waves(turns: Vec<Turn>, clients: usize, reach_ms: u64) -> Vec<Vec<Turn>> {
    let mut waiting: VecDeque<Turn> = turns.into();
    let mut waves = Vec::new();
    while let Some(first) = waiting.pop_front() {
        let until = first.at_ms + reach_ms;
        let mut busy = BTreeSet::from([first.session]);
        let mut wave = vec![first];
        let mut i = 0;
        while let Some(next) = waiting.get(i)
            && next.at_ms <= until
            && wave.len() < clients
        {
            // Whoever has to wait waits with everything that comes after.
            let taken = busy.insert(next.session) && !wave.iter().any(|t| apart(t, next));
            if taken && let Some(next) = waiting.remove(i) {
                wave.push(next);
            } else {
                i += 1;
            }
        }
        waves.push(wave);
    }
    waves
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTES: u64 = 60;
    const CLIENTS: usize = 16;

    fn here(path: &str) -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join(path)
    }

    fn hour(seed: u64) -> Vec<Turn> {
        let school = School::load(&here("traffic")).unwrap();
        school.hour(seed, 0, MINUTES).unwrap()
    }

    fn shown(turns: &[Turn]) -> String {
        format!("{turns:?}")
    }

    #[test]
    fn a_seed_is_one_hour() {
        assert_eq!(shown(&hour(7)), shown(&hour(7)));
        assert_ne!(shown(&hour(7)), shown(&hour(8)));
    }

    #[test]
    fn an_hour_uses_every_endpoint() {
        let ledger = Ledger::load(&here("../..")).unwrap();
        for seed in 1..=3 {
            let used: BTreeSet<String> = hour(seed)
                .iter()
                .map(|t| endpoint(&ledger, &t.spec.method, &t.spec.path))
                .collect();
            let missing: Vec<String> = ledger
                .routes
                .iter()
                .map(Route::key)
                .filter(|k| !used.contains(k))
                .collect();
            assert!(missing.is_empty(), "seed {seed}: {}", missing.join("\n"));
        }
    }

    #[test]
    fn a_wave_keeps_everybodys_order_and_holds_nothing_that_clashes() {
        let turns = hour(1);
        let mut before: BTreeMap<usize, Vec<String>> = BTreeMap::new();
        for t in &turns {
            before
                .entry(t.session)
                .or_default()
                .push(t.spec.label.clone());
        }
        let count = turns.len();
        let waves = waves(turns, CLIENTS, MINUTE_MS);
        let mut after: BTreeMap<usize, Vec<String>> = BTreeMap::new();
        for wave in &waves {
            assert!(wave.len() <= CLIENTS);
            for (i, t) in wave.iter().enumerate() {
                assert!(
                    !wave[..i]
                        .iter()
                        .any(|o| apart(o, t) || o.session == t.session)
                );
                after
                    .entry(t.session)
                    .or_default()
                    .push(t.spec.label.clone());
            }
        }
        assert_eq!(before, after);
        assert!(waves.len() * 2 < count, "people hardly overlap");
    }
}
