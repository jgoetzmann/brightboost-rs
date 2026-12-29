//! `port/routes.toml`: every endpoint, who owns it, and which source it was ported from.
use std::{
    collections::BTreeMap,
    fmt::Write as _,
    path::{Path, PathBuf},
    process::Command,
};

use serde::{Deserialize, Serialize};

use crate::Result;

pub const LEDGER_FILE: &str = "port/routes.toml";
const ROUTER_SCRIPT: &str = "port/router.mjs";

/// The GET routes that write on first use (PLAN.md, Step 2). They wait for Step 3. The harness
/// proves the list: a step-2 route that changes a row fails its scenario.
pub const GETS_THAT_WRITE: [&str; 8] = [
    "/api/user/xp",
    "/api/avatar/me",
    "/api/experiments/:slug/variant",
    "/api/pathways/gamification/me",
    "/api/pathways/gamification/me/daily-goals",
    "/api/pathways/gamification/me/level",
    "/api/pathways/onboarding/me",
    "/api/pathways/facilitator/learners/:userId/gamification",
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Ledger {
    pub upstream: String,
    pub routes: Vec<Route>,
    pub limiters: Vec<Limiter>,
    /// Git blob hash of every source file a route depends on.
    pub blobs: BTreeMap<String, String>,
    /// For each route file, every repository file it loads.
    pub imports: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Route {
    pub method: String,
    pub path: String,
    pub step: u8,
    pub state: String,
    pub auth: String,
    pub limiters: Vec<String>,
    /// Most statements a successful request took on Node over the whole corpus.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub statements: Option<u32>,
    /// The corpus case that took them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measured_by: Option<String>,
    pub source: String,
    pub blob: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Limiter {
    pub name: String,
    pub limit: u32,
    pub window_s: u32,
    pub keyed: bool,
    pub skips_success: bool,
    pub source: String,
}

/// What `port/router.mjs` prints.
#[derive(Debug, Deserialize)]
pub struct LiveRouter {
    pub routes: Vec<LiveRoute>,
    pub limiters: Vec<Limiter>,
    pub imports: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LiveRoute {
    pub method: String,
    pub path: String,
    pub auth: String,
    pub limiters: Vec<String>,
    pub source: String,
}

impl Route {
    pub fn key(&self) -> String {
        format!("{} {}", self.method, self.path)
    }
}

impl Ledger {
    pub fn load(root: &Path) -> Result<Self> {
        let file = root.join(LEDGER_FILE);
        let text =
            std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        Ok(toml::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))?)
    }

    /// The route Express would pick: first match wins, case and a trailing slash are ignored,
    /// and HEAD runs the GET handler.
    pub fn find(&self, method: &str, target: &str) -> Option<&Route> {
        let path = target.split('?').next().unwrap_or(target);
        let method = if method == "HEAD" { "GET" } else { method };
        self.routes
            .iter()
            .find(|r| r.method == method && matches(&r.path, path))
    }

    /// Builds the ledger from the live router, keeping what was measured or decided before.
    pub fn from_live(live: &LiveRouter, old: Option<&Self>, root: &Path) -> Result<Self> {
        let mut blobs = BTreeMap::new();
        for file in live.imports.values().flatten() {
            if !blobs.contains_key(file) {
                blobs.insert(file.clone(), blob_hash(&root.join(file))?);
            }
        }
        let routes = live
            .routes
            .iter()
            .map(|r| {
                let known = old.and_then(|o| {
                    o.routes
                        .iter()
                        .find(|k| k.method == r.method && k.path == r.path)
                });
                let reads = r.method == "GET" && !GETS_THAT_WRITE.contains(&r.path.as_str());
                Route {
                    method: r.method.clone(),
                    path: r.path.clone(),
                    step: if reads { 2 } else { 3 },
                    state: known.map_or_else(|| "node".into(), |k| k.state.clone()),
                    auth: r.auth.clone(),
                    limiters: r.limiters.clone(),
                    statements: known.and_then(|k| k.statements),
                    measured_by: known.and_then(|k| k.measured_by.clone()),
                    blob: blobs.get(&r.source).cloned().unwrap_or_default(),
                    source: r.source.clone(),
                }
            })
            .collect();
        Ok(Self {
            upstream: old.map_or_else(|| "f3d473c".into(), |o| o.upstream.clone()),
            routes,
            limiters: live.limiters.clone(),
            blobs,
            imports: live.imports.clone(),
        })
    }

    /// One line per route, so that moving a route is a one-line change.
    pub fn render(&self) -> String {
        let q = |s: &str| format!("{s:?}");
        let list = |v: &[String]| {
            let items: Vec<_> = v.iter().map(|s| q(s)).collect();
            format!("[{}]", items.join(", "))
        };
        let mut o = String::from(HEADER);
        let _ = writeln!(o, "upstream = {}\n\nroutes = [", q(&self.upstream));
        for r in &self.routes {
            let _ = write!(
                o,
                "  {{ method = {}, path = {}, step = {}, state = {}, auth = {}, limiters = {}, ",
                q(&r.method),
                q(&r.path),
                r.step,
                q(&r.state),
                q(&r.auth),
                list(&r.limiters)
            );
            if let (Some(n), Some(by)) = (r.statements, &r.measured_by) {
                let _ = write!(o, "statements = {n}, measured_by = {}, ", q(by));
            }
            let _ = writeln!(o, "source = {}, blob = {} }},", q(&r.source), q(&r.blob));
        }
        o.push_str("]\n\nlimiters = [\n");
        for l in &self.limiters {
            let _ = writeln!(
                o,
                "  {{ name = {}, limit = {}, window_s = {}, keyed = {}, skips_success = {}, source = {} }},",
                q(&l.name),
                l.limit,
                l.window_s,
                l.keyed,
                l.skips_success,
                q(&l.source)
            );
        }
        o.push_str("]\n\n[blobs]\n");
        for (file, hash) in &self.blobs {
            let _ = writeln!(o, "{} = {}", q(file), q(hash));
        }
        o.push_str("\n[imports]\n");
        for (file, all) in &self.imports {
            let _ = writeln!(o, "{} = [", q(file));
            for f in all {
                let _ = writeln!(o, "  {},", q(f));
            }
            o.push_str("]\n");
        }
        o
    }

    /// Differences between the ledger and the running application, one line each.
    pub fn check_against(&self, live: &LiveRouter) -> Vec<String> {
        let mut out = Vec::new();
        for (i, l) in live.routes.iter().enumerate() {
            let key = format!("{} {}", l.method, l.path);
            match self.routes.iter().position(|r| r.key() == key) {
                None => out.push(format!(
                    "{key} is served but missing from the ledger ({})",
                    l.source
                )),
                Some(at) => {
                    let r = &self.routes[at];
                    if at != i {
                        out.push(format!(
                            "{key} is match number {i}, the ledger has it at {at}"
                        ));
                    }
                    if r.auth != l.auth {
                        out.push(format!("{key} requires `{}`, not `{}`", l.auth, r.auth));
                    }
                    if r.limiters != l.limiters {
                        out.push(format!(
                            "{key} has limiters {:?}, not {:?}",
                            l.limiters, r.limiters
                        ));
                    }
                    if r.source != l.source {
                        out.push(format!("{key} lives in {}, not {}", l.source, r.source));
                    }
                }
            }
        }
        for r in &self.routes {
            if !live
                .routes
                .iter()
                .any(|l| l.method == r.method && l.path == r.path)
            {
                out.push(format!("{} is in the ledger but not served", r.key()));
            }
        }
        if self.limiters != live.limiters {
            out.push("the limiter table differs from the running limiters".into());
        }
        if self.imports != live.imports {
            out.push("the import table differs from the loaded modules".into());
        }
        out
    }

    /// Source files that no longer have the recorded hash, each with the routes it can change.
    pub fn stale(&self, tree: &Path) -> Vec<(String, Vec<String>)> {
        self.blobs
            .iter()
            .filter(|(file, hash)| blob_hash(&tree.join(file)).ok().as_ref() != Some(*hash))
            .map(|(file, _)| {
                let routes = self
                    .routes
                    .iter()
                    .filter(|r| {
                        r.source == *file
                            || self
                                .imports
                                .get(&r.source)
                                .is_some_and(|i| i.contains(file))
                    })
                    .map(Route::key)
                    .collect();
                (file.clone(), routes)
            })
            .collect()
    }
}

const HEADER: &str = "\
# Every endpoint of the backend, in the order Express tries them.
#
# Written by `cargo bright ledger --write` from the live router, so nothing here is typed by hand
# except `state`: \"node\" or \"rust\", the server that owns the route.
#
# step         2: a GET that only reads. 3: everything else, and the 8 GETs that write on first use.
# auth         what the middleware demands: none, optional (a bad token is still refused), session,
#              teacher or student (an admin passes both), admin, staff (admin, re-read from the
#              database). A handler may refuse more; the corpus holds those cases.
# statements   the most SQL statements a request took on Node to be answered below 400 (BEGIN and COMMIT
#              count, the session check too), and the case that took them. A budget: never raised
#              without a reason in the pull request. Absent while the corpus only gets refusals
#              from the route.
# blob         git's hash of the source the route was ported from. `cargo bright sync` compares it,
#              and every file in [imports], with the tree.

";

/// Express's default matching: case-insensitive, one optional trailing slash, `:name` is one
/// non-empty segment.
pub fn matches(pattern: &str, path: &str) -> bool {
    if pattern == "*" {
        return true;
    }
    let trim = |p: &str| p.strip_suffix('/').unwrap_or(p).to_ascii_lowercase();
    let (pattern, path) = (trim(pattern), trim(path));
    let mut a = pattern.split('/');
    let mut b = path.split('/');
    loop {
        match (a.next(), b.next()) {
            (None, None) => return true,
            (Some(p), Some(s)) if p.starts_with(':') && !s.is_empty() => {}
            (Some(p), Some(s)) if p == s => {}
            _ => return false,
        }
    }
}

/// `git hash-object`, without needing git.
pub fn blob_hash(file: &Path) -> Result<String> {
    let data = std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(blob_hash_of(&data))
}

pub fn blob_hash_of(data: &[u8]) -> String {
    use aws_lc_rs::digest;
    let mut sha = digest::Context::new(&digest::SHA1_FOR_LEGACY_USE_ONLY);
    sha.update(format!("blob {}\0", data.len()).as_bytes());
    sha.update(data);
    hex(sha.finish().as_ref())
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// Asks the built backend under `node_root` for its router.
pub fn live_router(root: &Path, node_root: &Path) -> Result<LiveRouter> {
    let out = Command::new(node_binary()?)
        .arg(root.join(ROUTER_SCRIPT))
        .arg(node_root)
        .output()?;
    if !out.status.success() {
        return Err(format!(
            "{ROUTER_SCRIPT} failed; is the backend built under {}?\n{}",
            node_root.display(),
            String::from_utf8_lossy(&out.stderr)
        )
        .into());
    }
    Ok(serde_json::from_slice(&out.stdout)?)
}

/// The Node runtime: `BB_NODE`, or `node`. Production runs Node 20, and newer V8s word the
/// `JSON.parse` errors differently, which clients see in 400 bodies. So nothing else is accepted.
pub fn node_binary() -> Result<PathBuf> {
    let node = PathBuf::from(std::env::var("BB_NODE").unwrap_or_else(|_| "node".into()));
    let out = Command::new(&node)
        .arg("--version")
        .output()
        .map_err(|e| format!("{}: {e} (set BB_NODE to a Node 20 binary)", node.display()))?;
    let version = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    check_node_version(&version)?;
    Ok(node)
}

pub fn check_node_version(version: &str) -> Result<()> {
    if version.starts_with("v20.") {
        return Ok(());
    }
    Err(format!(
        "the reference must run on Node 20 (.nvmrc), and this is {version}. Set BB_NODE to a Node 20 binary"
    )
    .into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matching_follows_express() {
        assert!(matches("/api/users/:id", "/API/users/x/"));
        assert!(!matches("/api/users/:id", "/api/users/"));
        assert!(!matches("/api/users/:id", "/api/users/x/y"));
        assert!(!matches("/api/users/:id", "/api/users/x//"));
        assert!(matches("/", "/"));
    }

    #[test]
    fn only_node_20_is_accepted() {
        assert!(check_node_version("v20.20.2").is_ok());
        assert!(check_node_version("v22.24.0").is_err());
        assert!(check_node_version("v2.0.0").is_err());
    }

    /// A planted change in one shared file names every route that loads it, and no other.
    #[test]
    fn a_changed_source_names_its_routes() {
        let dir = std::env::temp_dir().join(format!("stale-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for file in ["a.ts", "b.ts", "shared.ts"] {
            std::fs::write(dir.join(file), file).unwrap();
        }
        let live = LiveRouter {
            routes: [("/a", "a.ts"), ("/b", "b.ts")]
                .map(|(path, source)| LiveRoute {
                    method: "GET".into(),
                    path: path.into(),
                    auth: "none".into(),
                    limiters: Vec::new(),
                    source: source.into(),
                })
                .into(),
            limiters: Vec::new(),
            imports: [("a.ts", vec!["a.ts", "shared.ts"]), ("b.ts", vec!["b.ts"])]
                .map(|(k, v)| (k.to_owned(), v.into_iter().map(str::to_owned).collect()))
                .into(),
        };
        let ledger = Ledger::from_live(&live, None, &dir).unwrap();
        assert!(ledger.stale(&dir).is_empty());
        std::fs::write(dir.join("shared.ts"), "changed").unwrap();
        std::fs::remove_file(dir.join("b.ts")).unwrap();
        let stale = ledger.stale(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            stale,
            [
                ("b.ts".to_owned(), vec!["GET /b".to_owned()]),
                ("shared.ts".to_owned(), vec!["GET /a".to_owned()]),
            ]
        );
    }

    #[test]
    fn blob_hash_is_gits() {
        let f = std::env::temp_dir().join(format!("blob-{}", std::process::id()));
        std::fs::write(&f, "hello\n").unwrap();
        assert_eq!(
            blob_hash(&f).unwrap(),
            "ce013625030ba8dba906f756967f9e9ca394464a"
        );
        std::fs::remove_file(f).unwrap();
    }
}
