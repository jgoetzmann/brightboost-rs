//! The corpus: requests as data. `README.md` documents the format.
use std::{collections::BTreeMap, path::Path};

use serde::Deserialize;

use crate::{
    Result, auth,
    compare::{self, DIFFERENCES_FILE, Differs},
    ledger::Ledger,
    world::CRATE_DIR,
};

/// Users, tokens and ids by name, shared by every file.
pub const NAMES_FILE: &str = "_names.toml";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Names {
    pub users: BTreeMap<String, User>,
    pub vars: BTreeMap<String, Lookup>,
}

/// A literal, or a query against the template that returns one text.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum Lookup {
    Literal(String),
    Query { sql: String },
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct User {
    pub id: Lookup,
    pub role: String,
    /// The `auth` claim; without it the token is one from before the claim existed.
    pub auth: Option<String>,
    #[serde(default)]
    pub sv: i64,
    /// The token is one from before sessions had versions: no `sv` claim.
    #[serde(default)]
    pub no_sv: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    scenario: Vec<RawScenario>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawScenario {
    name: String,
    #[serde(default)]
    own: bool,
    #[serde(default)]
    env: BTreeMap<String, String>,
    #[serde(default)]
    unset: Vec<String>,
    #[serde(rename = "as")]
    user: Option<String>,
    step: Vec<RawStep>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum OneOrMany {
    One(String),
    Many(Vec<String>),
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawStep {
    get: Option<OneOrMany>,
    post: Option<OneOrMany>,
    put: Option<OneOrMany>,
    patch: Option<OneOrMany>,
    delete: Option<OneOrMany>,
    head: Option<OneOrMany>,
    options: Option<OneOrMany>,
    #[serde(rename = "as")]
    user: Option<toml::Value>,
    expect: Option<u16>,
    json: Option<toml::Value>,
    body: Option<String>,
    /// `["text", n]`: the text n times, for bodies too long to write out.
    body_of: Option<(String, usize)>,
    body_base64: Option<String>,
    content_type: Option<String>,
    /// The same request once with each change to `json`: tables merge, `"<absent>"` removes a key.
    #[serde(default)]
    but: Vec<toml::Table>,
    /// The same request once with each of these texts as its body.
    #[serde(default)]
    bodies: Vec<String>,
    #[serde(default)]
    headers: Vec<(String, String)>,
    /// Another client address, `10.200.0.<from>`, for limiters that count by address.
    from: Option<u8>,
    #[serde(default)]
    without: Vec<String>,
    #[serde(default)]
    save: BTreeMap<String, String>,
    #[serde(default)]
    save_mail: BTreeMap<String, String>,
    #[serde(default)]
    save_header: BTreeMap<String, String>,
    repeat: Option<usize>,
    parallel: Option<usize>,
    /// For requests sent at once: how many of each status, because which one wins is chance.
    #[serde(default)]
    statuses: BTreeMap<String, usize>,
    #[serde(default)]
    together: Vec<RawStep>,
    sql: Option<String>,
    db: Option<String>,
    /// Holds an exclusive lock on this table while the request runs.
    lock: Option<String>,
    /// For requests sent at once: a statement whose locks are held until all of them wait. They are
    /// sent one by one, each when the one before waits, so the order in which they win is known.
    hold: Option<String>,
    /// What `hold` did is committed instead of undone: another client got there first.
    #[serde(default)]
    keep: bool,
    /// For requests sent at once: who wins changes the answers and rows, so neither is compared.
    #[serde(default)]
    chance: bool,
    /// With `hold`: the clients hang up while they wait. Nobody reads an answer, so only what the
    /// servers do all the same is compared.
    #[serde(default)]
    gone: bool,
    /// A query that must return true on both databases.
    holds: Option<String>,
    /// What the mail server, Slack and the analytics host do from now on.
    outside: Option<BTreeMap<String, String>>,
    /// How often each of them has been called since the start. Waits until it is so.
    reached: Option<BTreeMap<String, usize>>,
    /// Rust answers something else on purpose.
    differs: Option<Differs>,
}

#[derive(Debug, Clone)]
pub struct Scenario {
    /// `file/name`, unique.
    pub name: String,
    /// Runs on a fresh clone and a fresh server. Otherwise it shares both with other read-only
    /// scenarios, and the harness fails it if it changes a row.
    pub own: bool,
    pub env: BTreeMap<String, String>,
    pub unset: Vec<String>,
    pub actions: Vec<Action>,
}

#[derive(Debug, Clone)]
pub enum Action {
    Request(Spec),
    Together(Together),
    Locked(String, Spec),
    Sql(String),
    Holds(String),
    Database(String),
    Outside(BTreeMap<String, String>),
    Reached(BTreeMap<String, usize>),
}

/// Requests that overlap.
#[derive(Debug, Clone)]
pub struct Together {
    pub specs: Vec<Spec>,
    pub statuses: BTreeMap<u16, usize>,
    pub hold: Option<String>,
    pub keep: bool,
    pub chance: bool,
    pub gone: bool,
    /// One of the answers differs on purpose.
    pub differs: Option<Differs>,
}

impl Scenario {
    /// Stands for something that is not in the corpus, in a report.
    pub fn named(name: String) -> Self {
        Self {
            name,
            own: true,
            env: BTreeMap::new(),
            unset: Vec::new(),
            actions: Vec::new(),
        }
    }
}

impl Action {
    fn differs(&self) -> Option<&Differs> {
        match self {
            Self::Request(one) | Self::Locked(_, one) => one.differs.as_ref(),
            Self::Together(all) => all.differs.as_ref(),
            Self::Sql(_)
            | Self::Holds(_)
            | Self::Database(_)
            | Self::Outside(_)
            | Self::Reached(_) => None,
        }
    }

    /// The requests in it, as a report names them.
    pub fn labels(&self) -> impl Iterator<Item = &str> {
        let specs: &[Spec] = match self {
            Self::Request(one) | Self::Locked(_, one) => std::slice::from_ref(one),
            Self::Together(all) => &all.specs,
            Self::Sql(_)
            | Self::Holds(_)
            | Self::Database(_)
            | Self::Outside(_)
            | Self::Reached(_) => &[],
        };
        specs.iter().map(|s| s.label.as_str())
    }
}

#[derive(Debug, Clone)]
pub struct Spec {
    pub label: String,
    pub method: String,
    pub path: String,
    pub user: String,
    pub expect: Option<u16>,
    pub headers: Vec<(String, String)>,
    pub without: Vec<String>,
    pub body: Option<Vec<u8>>,
    pub save: BTreeMap<String, String>,
    pub save_mail: BTreeMap<String, String>,
    pub save_header: BTreeMap<String, String>,
    pub differs: Option<Differs>,
}

pub const GUEST: &str = "guest";
/// How much of a body the name of a request shows.
const LABEL_CHARS: usize = 60;

impl RawStep {
    fn requests(&self) -> Vec<(&'static str, String)> {
        [
            ("GET", &self.get),
            ("POST", &self.post),
            ("PUT", &self.put),
            ("PATCH", &self.patch),
            ("DELETE", &self.delete),
            ("HEAD", &self.head),
            ("OPTIONS", &self.options),
        ]
        .into_iter()
        .flat_map(|(method, paths)| {
            let paths = match paths {
                None => Vec::new(),
                Some(OneOrMany::One(p)) => vec![p.clone()],
                Some(OneOrMany::Many(all)) => all.clone(),
            };
            paths.into_iter().map(move |p| (method, p))
        })
        .collect()
    }

    /// Each body the step sends, with what tells it from the others.
    fn bodies(&self) -> Result<Vec<(String, Option<Vec<u8>>)>> {
        let short = |text: &str| {
            let start: String = text.chars().take(LABEL_CHARS).collect();
            start.replace(char::is_control, " ")
        };
        if !self.bodies.is_empty() {
            let each = self.bodies.iter();
            return Ok(each
                .map(|b| (format!(" with {}", short(b)), Some(b.clone().into_bytes())))
                .collect());
        }
        if self.but.is_empty() {
            return Ok(vec![(String::new(), self.body()?)]);
        }
        let Some(toml::Value::Table(base)) = &self.json else {
            return Err("`but` changes the table in `json`".into());
        };
        let each = self.but.iter().map(|change| {
            let mut whole = base.clone();
            merge(&mut whole, change);
            let (mut text, mut difference) = (String::new(), String::new());
            write_json(&toml::Value::Table(whole), &mut text)?;
            write_json(&toml::Value::Table(change.clone()), &mut difference)?;
            Ok((
                format!(" but {}", short(&difference)),
                Some(text.into_bytes()),
            ))
        });
        each.collect()
    }

    fn body(&self) -> Result<Option<Vec<u8>>> {
        use base64::{Engine as _, prelude::BASE64_STANDARD};
        Ok(if let Some(v) = &self.json {
            let mut text = String::new();
            write_json(v, &mut text)?;
            Some(text.into_bytes())
        } else if let Some((unit, times)) = &self.body_of {
            Some(unit.repeat(*times).into_bytes())
        } else if let Some(b) = &self.body_base64 {
            Some(BASE64_STANDARD.decode(b)?)
        } else {
            self.body.clone().map(String::into_bytes)
        })
    }

    /// Every request this step stands for: paths times users.
    fn specs(&self, default_user: &str) -> Result<Vec<Spec>> {
        let users: Vec<(String, Option<u16>)> = match &self.user {
            None => vec![(default_user.to_owned(), self.expect)],
            Some(toml::Value::String(u)) => vec![(u.clone(), self.expect)],
            Some(toml::Value::Table(t)) => t
                .iter()
                .map(|(u, status)| {
                    let status = status
                        .as_integer()
                        .and_then(|n| u16::try_from(n).ok())
                        .ok_or_else(|| format!("{u}: a status is expected"))?;
                    Ok((u.clone(), Some(status)))
                })
                .collect::<Result<_>>()?,
            Some(other) => return Err(format!("`as` cannot be {other}").into()),
        };
        let bodies = self.bodies()?;
        let mut headers = self.headers.clone();
        if let Some(n) = self.from {
            headers.push(("X-Forwarded-For".into(), format!("10.200.0.{n}")));
        }
        if bodies.iter().any(|(_, b)| b.is_some())
            && !headers
                .iter()
                .any(|(n, _)| n.eq_ignore_ascii_case("content-type"))
        {
            let kind = self.content_type.as_deref().unwrap_or("application/json");
            if kind != "none" {
                headers.push(("Content-Type".into(), kind.into()));
            }
        }
        let mut out = Vec::new();
        for (method, path) in self.requests() {
            for (difference, body) in &bodies {
                for (user, expect) in &users {
                    out.push(Spec {
                        label: format!("{method} {path} as {user}{difference}"),
                        method: method.into(),
                        path: path.clone(),
                        user: user.clone(),
                        expect: *expect,
                        headers: headers.clone(),
                        without: self.without.clone(),
                        body: body.clone(),
                        save: self.save.clone(),
                        save_mail: self.save_mail.clone(),
                        save_header: self.save_header.clone(),
                        differs: self.differs.clone(),
                    });
                }
            }
        }
        Ok(out)
    }

    fn actions(&self, default_user: &str) -> Result<Vec<Action>> {
        // Only the outcomes of a race are looked at one by one. In a step that cannot hold it, a
        // declared difference would be passed over in silence.
        let at_once = !self.together.is_empty() || self.parallel.is_some();
        let nowhere = if at_once {
            !self.chance
        } else {
            self.requests().is_empty()
        };
        let inside = self.together.iter().any(|step| step.differs.is_some());
        if inside || (self.differs.is_some() && nowhere) {
            return Err("`differs` belongs to a request, or to a whole step with `chance`".into());
        }
        if let Some(sql) = &self.sql {
            return Ok(vec![Action::Sql(sql.clone())]);
        }
        if let Some(sql) = &self.holds {
            return Ok(vec![Action::Holds(sql.clone())]);
        }
        if let Some(mode) = &self.db {
            return Ok(vec![Action::Database(mode.clone())]);
        }
        if let Some(modes) = &self.outside {
            return Ok(vec![Action::Outside(modes.clone())]);
        }
        if let Some(calls) = &self.reached {
            return Ok(vec![Action::Reached(calls.clone())]);
        }
        let statuses: BTreeMap<u16, usize> = self
            .statuses
            .iter()
            .map(|(k, n)| Ok((k.parse()?, *n)))
            .collect::<Result<_>>()?;
        if self.gone && (self.hold.is_none() || self.chance || !statuses.is_empty()) {
            return Err(
                format!("`gone` needs `hold`, and nobody to read a status: {self:?}").into(),
            );
        }
        let together = |specs| Together {
            specs,
            statuses: statuses.clone(),
            hold: self.hold.clone(),
            keep: self.keep,
            chance: self.chance,
            gone: self.gone,
            differs: self.differs.clone(),
        };
        if !self.together.is_empty() {
            let mut all = Vec::new();
            for step in &self.together {
                let specs = step.specs(default_user)?;
                all.extend(repeated(specs, step.repeat.unwrap_or(1)));
            }
            return Ok(vec![Action::Together(together(all))]);
        }
        let specs = self.specs(default_user)?;
        if specs.is_empty() {
            return Err(format!("a step does nothing: {self:?}").into());
        }
        if let Some(n) = self.parallel {
            return Ok(vec![Action::Together(together(repeated(specs, n)))]);
        }
        let all = repeated(specs, self.repeat.unwrap_or(1));
        Ok(match &self.lock {
            Some(table) => all
                .into_iter()
                .map(|s| Action::Locked(table.clone(), s))
                .collect(),
            None => all.into_iter().map(Action::Request).collect(),
        })
    }
}

/// The requests of one step that is not in the corpus.
pub fn specs(step: toml::Value, user: &str) -> Result<Vec<Spec>> {
    let step: RawStep = step.try_into()?;
    step.specs(user)
}

fn repeated(specs: Vec<Spec>, times: usize) -> Vec<Spec> {
    (0..times).flat_map(|_| specs.clone()).collect()
}

/// Puts the keys of `change` into `into`. A key it already has keeps its place.
fn merge(into: &mut toml::Table, change: &toml::Table) {
    for (key, value) in change {
        match (into.get_mut(key), value) {
            (_, toml::Value::String(s)) if s == "<absent>" => {
                into.remove(key);
            }
            (Some(toml::Value::Table(old)), toml::Value::Table(new)) => merge(old, new),
            (Some(old), new) => *old = new.clone(),
            (None, new) => {
                into.insert(key.clone(), new.clone());
            }
        }
    }
}

/// TOML to JSON text, in the order written.
fn write_json(value: &toml::Value, out: &mut String) -> Result<()> {
    match value {
        toml::Value::Table(t) => {
            out.push('{');
            for (i, (k, v)) in t.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(k)?);
                out.push(':');
                write_json(v, out)?;
            }
            out.push('}');
        }
        toml::Value::Array(a) => {
            out.push('[');
            for (i, v) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_json(v, out)?;
            }
            out.push(']');
        }
        // TOML has no null.
        toml::Value::String(s) if s == "<null>" => out.push_str("null"),
        // Numbers TOML cannot write, such as 1e400.
        toml::Value::String(s) if s.starts_with("<raw:") && s.ends_with('>') => {
            out.push_str(&s["<raw:".len()..s.len() - 1]);
        }
        toml::Value::String(s) => out.push_str(&serde_json::to_string(s)?),
        toml::Value::Integer(n) => out.push_str(&n.to_string()),
        toml::Value::Float(n) => out.push_str(&serde_json::to_string(n)?),
        toml::Value::Boolean(b) => out.push_str(&b.to_string()),
        toml::Value::Datetime(d) => return Err(format!("write {d} as a string").into()),
    }
    Ok(())
}

fn spec_reads(spec: &Spec, ledger: &Ledger) -> bool {
    match spec.method.as_str() {
        "GET" | "HEAD" => ledger
            .find(&spec.method, &spec.path)
            .is_none_or(|r| r.step == 2),
        "OPTIONS" => true,
        _ => false,
    }
}

pub fn load_names(dir: &Path) -> Result<Names> {
    let file = dir.join(NAMES_FILE);
    let text = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(toml::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))?)
}

/// Every scenario: the written ones, then the generated ones: ended sessions and refusals.
pub fn load(root: &Path, ledger: &Ledger) -> Result<Vec<Scenario>> {
    let mut files: Vec<_> = std::fs::read_dir(root.join(CRATE_DIR).join("corpus"))?
        .collect::<std::io::Result<Vec<_>>>()?
        .into_iter()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "toml") && !p.ends_with(NAMES_FILE))
        .collect();
    files.sort();
    let page = std::fs::read_to_string(root.join(DIFFERENCES_FILE))?;
    let entries = compare::entries(&page);
    let mut out: Vec<Scenario> = Vec::new();
    for file in files {
        let stem = file.file_stem().unwrap_or_default().to_string_lossy();
        let text = std::fs::read_to_string(&file)?;
        let parsed: File = toml::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))?;
        for raw in parsed.scenario {
            let name = format!("{stem}/{}", raw.name);
            let user = raw.user.as_deref().unwrap_or(GUEST);
            let mut actions = Vec::new();
            for step in &raw.step {
                actions.extend(step.actions(user).map_err(|e| format!("{name}: {e}"))?);
            }
            let mut differs = false;
            for declared in actions.iter().filter_map(Action::differs) {
                declared
                    .check(&entries)
                    .map_err(|e| format!("{name}: {e}"))?;
                differs = true;
            }
            let reads = raw.env.is_empty()
                && raw.unset.is_empty()
                && actions
                    .iter()
                    .all(|a| matches!(a, Action::Request(s) if spec_reads(s, ledger)));
            if out.iter().any(|s| s.name == name) {
                return Err(format!("two scenarios are called {name}").into());
            }
            out.push(Scenario {
                // Of two servers given as URLs, nobody knows which answer is whose.
                own: raw.own || !reads || differs,
                name,
                env: raw.env,
                unset: raw.unset,
                actions,
            });
        }
    }
    out.extend(auth::ended(&out, ledger));
    out.extend(auth::refusals(ledger));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_keeps_the_written_order_and_kinds() {
        let v: toml::Value =
            toml::from_str("v = { z = 1, a = 1.0, n = \"<null>\", l = [true, \"x\"] }").unwrap();
        let mut s = String::new();
        write_json(&v["v"], &mut s).unwrap();
        assert_eq!(s, r#"{"z":1,"a":1.0,"n":null,"l":[true,"x"]}"#);
    }

    /// A route that is not here could answer an ended session and nobody would see.
    #[test]
    fn every_guarded_read_is_tried_with_an_ended_session() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let ledger = Ledger::load(&root).unwrap();
        let all = load(&root, &ledger).unwrap();
        let tried: Vec<String> = all
            .iter()
            .filter(|s| s.name.starts_with("ended sessions/"))
            .flat_map(|s| &s.actions)
            .filter_map(|action| match action {
                Action::Request(spec) if spec.expect == Some(403) => {
                    ledger.find(&spec.method, &spec.path).map(|r| r.key())
                }
                _ => None,
            })
            .collect();
        let missing: Vec<String> = ledger
            .routes
            .iter()
            .filter(|r| r.method == "GET" && !matches!(r.auth.as_str(), "none" | "optional"))
            .map(|r| r.key())
            .filter(|key| !tried.contains(key))
            .collect();
        assert_eq!(missing, Vec::<String>::new());
    }

    #[test]
    fn a_step_is_paths_times_users() {
        let step: RawStep =
            toml::from_str("get = [\"/a\", \"/b\"]\nas = { x = 200, y = 403 }").unwrap();
        let specs = step.specs(GUEST).unwrap();
        assert_eq!(specs.len(), 4);
        assert_eq!((specs[1].user.as_str(), specs[1].expect), ("y", Some(403)));
    }

    #[test]
    fn a_step_can_change_its_body() {
        let step: RawStep = toml::from_str(
            r#"post = "/a"
            json = { x = 1, y = { z = 2, w = 3 }, v = 4 }
            but = [{ y = { z = "<raw:1e400>" } }, { x = "<absent>", u = "<null>" }]"#,
        )
        .unwrap();
        let specs = step.specs(GUEST).unwrap();
        let body = |i: usize| String::from_utf8(specs[i].body.clone().unwrap()).unwrap();
        assert_eq!(body(0), r#"{"x":1,"y":{"z":1e400,"w":3},"v":4}"#);
        assert_eq!(body(1), r#"{"y":{"z":2,"w":3},"v":4,"u":null}"#);
        assert_eq!(specs[0].label, r#"POST /a as guest but {"y":{"z":1e400}}"#);
    }

    #[test]
    fn a_difference_is_declared_only_where_it_is_looked_for() {
        let good = |step: &str| {
            let differs =
                r#"differs = { entry = "x", node = { status = "1" }, rust = { status = "2" } }"#;
            let step: RawStep = toml::from_str(&step.replace("DIFFERS", differs)).unwrap();
            step.actions(GUEST).is_ok()
        };
        assert!(good("get = \"/a\"\nDIFFERS"));
        assert!(good(
            "together = [{ get = \"/a\" }]\nchance = true\nDIFFERS"
        ));
        assert!(!good("together = [{ get = \"/a\" }]\nDIFFERS"));
        assert!(!good("get = \"/a\"\nparallel = 2\nDIFFERS"));
        assert!(!good(
            "together = [{ get = \"/a\", DIFFERS }]\nchance = true"
        ));
        assert!(!good("sql = \"SELECT 1\"\nDIFFERS"));
    }

    #[test]
    fn unknown_keys_are_refused() {
        assert!(toml::from_str::<RawStep>("gte = \"/a\"").is_err());
    }
}
