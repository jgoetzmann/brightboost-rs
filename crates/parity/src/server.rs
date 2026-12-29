//! One server under test with everything it can touch: its database, its mail, its clock window.
use std::{collections::BTreeMap, path::PathBuf, process::Stdio, sync::Arc, time::Duration};

use tokio::process::{Child, Command};

use crate::{
    Result,
    canon::Canon,
    corpus::{Scenario, Spec, Together},
    http::{Client, Request, Response},
    pgproxy::PgProxy,
    pooler::Pooler,
    recorder::{Lose, Recorder, SLACK_PATH, Sent},
    rows::Tracker,
    world::{CRATE_DIR, SESSION_SECRET, World, now_ms},
};

/// Tells a server that its connection is a pooler's in transaction mode.
const BY_POOLER: &str = "&pgbouncer=true";
const START_LIMIT: Duration = Duration::from_secs(30);
const STOP_LIMIT: Duration = Duration::from_secs(20);
const POLL: Duration = Duration::from_millis(5);

/// How long a mail that is sent after the answer may take.
const MAIL_LIMIT: Duration = Duration::from_secs(10);

const GREETING_LIMIT: Duration = Duration::from_secs(3);
/// How long the others may take to reach a lock that is held once the first one waits there. It is
/// below the five seconds after which Prisma gives the first one's transaction up.
const QUEUE_LIMIT: Duration = Duration::from_secs(4);
/// A server hears within a millisecond that its client hung up. It must know before the lock is free.
const HEARD: Duration = Duration::from_millis(100);
/// A server that nobody waits for has finished when its connections did nothing for so long. The
/// longest pause between two statements of a request is one password hash, a tenth of a second.
const QUIET_MS: i32 = 300;

/// What a server left behind.
pub struct Stopped {
    pub status: String,
    /// Rows written after the last answer.
    pub rows: Vec<String>,
    pub sent: Vec<Sent>,
    pub canon: Canon,
}

/// What to start on one side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Node,
    /// The Rust server. Routes it does not own yet go to a Node started beside it, on the same
    /// database, whose address it gets as `NODE_UPSTREAM`.
    Rust(PathBuf),
    /// A server somebody else runs. It cannot be given a database, so only the shared read-only
    /// scenarios are compared and rows are not.
    Url(String),
}

/// Server settings of a scenario on top of the production ones.
#[derive(Debug, Clone, Default)]
pub struct Env {
    pub set: BTreeMap<String, String>,
    pub unset: Vec<String>,
}

impl From<&Scenario> for Env {
    fn from(s: &Scenario) -> Self {
        Self {
            set: s.env.clone(),
            unset: s.unset.clone(),
        }
    }
}

struct Process {
    child: Child,
    port: u16,
}

pub struct Side {
    world: Arc<World>,
    address: String,
    client: Client,
    pub database: Option<String>,
    pub tracker: Option<Tracker>,
    pub proxy: Option<PgProxy>,
    /// Kept because it stops when it is dropped.
    _pooler: Option<Pooler>,
    pub recorder: Option<Recorder>,
    /// What the recorder heard so far.
    heard: Vec<Sent>,
    /// While the server started: values it reads off the clock once.
    boot: (i64, i64),
    pub canon: Canon,
    pub saved: BTreeMap<String, String>,
    pub ip: String,
    processes: Vec<Process>,
    ports: Vec<u16>,
    pub log: PathBuf,
}

pub struct Exchange {
    pub response: Response,
    pub from_ms: i64,
    pub to_ms: i64,
}

/// The settings a server runs with, given its port, the mail server's and that of the HTTP
/// recorder. Names are the ones production uses, and nothing here is a real key.
pub fn production(ports: (u16, u16, u16), database: String) -> BTreeMap<String, String> {
    let (http, smtp, sink) = ports;
    [
        ("NODE_ENV", "production".to_owned()),
        ("TZ", "UTC".into()),
        ("PORT", http.to_string()),
        ("DATABASE_URL", database.clone()),
        ("DIRECT_URL", database),
        ("SESSION_SECRET", SESSION_SECRET.into()),
        ("FRONTEND_URL", "https://parity.example".into()),
        (
            "FRONTEND_ORIGINS",
            "https://one.example, https://two.example ,".into(),
        ),
        ("SMTP_HOST", "127.0.0.1".into()),
        ("SMTP_PORT", smtp.to_string()),
        ("SMTP_USER", "parity".into()),
        ("SMTP_PASS", "parity".into()),
        (
            "SLACK_WEBHOOK_URL",
            format!("http://127.0.0.1:{sink}{SLACK_PATH}"),
        ),
        ("POSTHOG_KEY", "phc_parity".into()),
        ("POSTHOG_HOST", format!("http://127.0.0.1:{sink}")),
        ("RAILWAY_GIT_COMMIT_SHA", "0123456789abcdef".into()),
        ("DONATION_CAMPAIGN_ID", "spring".into()),
        ("DONATION_SYNC_START", "2026-01-01T00:00:00Z".into()),
        (
            "DONATION_SYNC_TOKEN",
            "parity-donation-sync-token-0123456789".into(),
        ),
        (
            "DONATION_CHECKOUT_URL",
            "https://give.example/spring?x=1".into(),
        ),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect()
}

/// How one side of a pair is set up.
pub struct Plan<'a> {
    pub target: &'a Target,
    pub env: &'a Env,
    pub coverage: Option<&'a PathBuf>,
    /// What the recorder forgets, for a planted difference.
    pub lose: Lose,
    /// A piece of SQL the server sends and what Postgres gets instead, for a planted difference.
    pub rewrite: Option<(&'static str, &'static str)>,
    pub clock_only: bool,
    /// Use the database whose rows are stored in another order.
    pub shuffled: bool,
    pub name: String,
}

impl Side {
    pub async fn start(world: &Arc<World>, plan: Plan<'_>) -> Result<Self> {
        let Plan {
            target,
            env,
            coverage,
            lose,
            rewrite,
            clock_only,
            shuffled,
            name,
        } = plan;
        let canon = Canon::new(world.known.clone(), SESSION_SECRET, clock_only);
        let log = world.logs.join(format!("{name}.log"));
        if let Target::Url(url) = target {
            let address = url
                .trim_start_matches("http://")
                .trim_end_matches('/')
                .to_owned();
            return Ok(Self {
                world: world.clone(),
                client: Client::new(&address),
                address,
                database: None,
                tracker: None,
                proxy: None,
                _pooler: None,
                recorder: None,
                heard: Vec::new(),
                boot: (0, 0),
                canon,
                saved: BTreeMap::new(),
                ip: String::new(),
                processes: Vec::new(),
                ports: Vec::new(),
                log,
            });
        }
        let pg = &world.settings.postgres;
        let database = world.clone_database(shuffled).await?;
        let tracker = Tracker::open(&pg.url(&database), &world.template).await?;
        let pooler = if world.settings.pooler {
            let listener = world.listen().await?;
            Some(Pooler::start(listener, pg.address().to_owned())?)
        } else {
            None
        };
        let upstream = pooler.as_ref().map_or_else(
            || pg.address().to_owned(),
            |pooler| format!("127.0.0.1:{}", pooler.port),
        );
        let proxy = PgProxy::start(world.listen().await?, upstream, rewrite)?;
        let recorder = Recorder::start(world.listen().await?, world.listen().await?, lose)?;
        let mut ports = vec![proxy.port, recorder.smtp_port, recorder.http_port];
        ports.extend(pooler.as_ref().map(|pooler| pooler.port));
        let mut port = async || -> Result<u16> {
            let port = world.listen().await?.local_addr()?.port();
            ports.push(port);
            Ok(port)
        };
        let own = port().await?;
        let mut vars = production(
            (own, recorder.smtp_port, recorder.http_port),
            pg.url_through(proxy.port, &database) + if pooler.is_some() { BY_POOLER } else { "" },
        );
        vars.extend(env.set.clone());
        vars.retain(|k, _| !env.unset.contains(k));
        let greets = vars.contains_key("SLACK_WEBHOOK_URL")
            && vars.get("NODE_ENV").is_some_and(|v| v == "production");
        let mut processes = Vec::new();
        match target {
            Target::Node => {
                processes.push(node(world, vars, own, coverage, &log)?);
            }
            Target::Rust(binary) => {
                let beside = port().await?;
                let mut node_vars = vars.clone();
                node_vars.insert("PORT".into(), beside.to_string());
                // The recorder must hear about one deployment, not two.
                node_vars.remove("SLACK_WEBHOOK_URL");
                processes.push(node(world, node_vars, beside, None, &log)?);
                vars.insert("NODE_UPSTREAM".into(), format!("http://127.0.0.1:{beside}"));
                processes.push(spawn(Command::new(binary), vars, own, &log)?);
            }
            Target::Url(_) => {}
        }
        let address = format!("127.0.0.1:{own}");
        let mut side = Self {
            world: world.clone(),
            client: Client::new(&address),
            address,
            database: Some(database),
            tracker: Some(tracker),
            proxy: Some(proxy),
            _pooler: pooler,
            recorder: Some(recorder),
            heard: Vec::new(),
            boot: (now_ms(), 0),
            canon,
            saved: BTreeMap::new(),
            ip: String::new(),
            processes,
            ports,
            log,
        };
        side.wait_until_ready().await?;
        if greets {
            side.wait_for_greeting().await;
        }
        side.boot.1 = now_ms();
        side.canon.window(side.boot.0, side.boot.1);
        Ok(side)
    }

    async fn wait_until_ready(&mut self) -> Result<()> {
        let started = tokio::time::Instant::now();
        let probe = Request {
            method: "GET".into(),
            target: "/health".into(),
            headers: vec![("Host".into(), "parity.test".into())],
            body: None,
        };
        for i in 0..self.processes.len() {
            let address = format!("127.0.0.1:{}", self.processes[i].port);
            loop {
                if Client::new(&address)
                    .send(&probe)
                    .await
                    .is_ok_and(|r| r.status == 200)
                {
                    break;
                }
                if let Some(status) = self.processes[i].child.try_wait()? {
                    return Err(format!(
                        "the server stopped while starting ({status}); see {}",
                        self.log.display()
                    )
                    .into());
                }
                if started.elapsed() > START_LIMIT {
                    return Err(format!("not ready in time; see {}", self.log.display()).into());
                }
                tokio::time::sleep(POLL).await;
            }
        }
        Ok(())
    }

    /// The server tells Slack that it started without waiting for the answer; stopping it before
    /// that message is out would make its loss a matter of chance.
    async fn wait_for_greeting(&mut self) {
        let started = tokio::time::Instant::now();
        while self.heard.is_empty() && started.elapsed() < GREETING_LIMIT {
            self.hear();
            tokio::time::sleep(POLL).await;
        }
    }

    /// Starts a new scenario on a server that is already running.
    pub fn begin(&mut self, ip: String, clock_only: bool) {
        self.canon = Canon::new(self.world.known.clone(), SESSION_SECRET, clock_only);
        self.canon.window(self.boot.0, self.boot.1);
        self.saved.clear();
        self.ip = ip;
    }

    /// Sends through a planted difference instead of straight to the server.
    pub fn reroute(&mut self, address: String) {
        self.client = Client::new(address);
    }

    pub fn address(&self) -> &str {
        &self.address
    }

    pub fn request(&mut self, spec: &Spec) -> Result<Request> {
        let fill = |t: &str| self.world.fill(t, &self.saved);
        let mut headers = vec![
            ("Host".to_owned(), "parity.test".to_owned()),
            ("Origin".into(), "https://brightboost.org".into()),
            ("Accept".into(), "application/json, text/plain, */*".into()),
            ("Accept-Encoding".into(), "gzip, deflate, br, zstd".into()),
            ("X-Forwarded-For".into(), self.ip.clone()),
        ];
        // `token` runs the scenario as whoever it saved a token for.
        let user = fill(&spec.user)?;
        if let Some(raw) = user.strip_prefix("raw:") {
            headers.push(("Authorization".into(), raw.to_owned()));
        } else if let Some(value) = self.world.authorization(&user)? {
            headers.push(("Authorization".into(), value));
        }
        let given: Vec<(String, String)> = spec
            .headers
            .iter()
            .map(|(n, v)| Ok((n.clone(), fill(v)?)))
            .collect::<Result<_>>()?;
        headers.retain(|(n, _)| {
            !spec.without.iter().any(|w| w.eq_ignore_ascii_case(n))
                && !given.iter().any(|(g, _)| g.eq_ignore_ascii_case(n))
        });
        headers.extend(given);
        let body = match &spec.body {
            None => None,
            Some(bytes) => Some(match std::str::from_utf8(bytes) {
                Ok(text) => fill(text)?.into_bytes(),
                Err(_) => bytes.clone(),
            }),
        };
        let request = Request {
            method: spec.method.clone(),
            target: fill(&spec.path)?,
            headers,
            body,
        };
        self.canon.sent(&request.target);
        if let Some(body) = &request.body {
            let text = String::from_utf8_lossy(body).into_owned();
            self.canon.sent(&text);
        }
        Ok(request)
    }

    pub async fn send(&mut self, request: &Request) -> Result<Exchange> {
        let from_ms = now_ms();
        let response = self
            .client
            .send(request)
            .await
            .map_err(|e| format!("{} {}: {e}", request.method, request.target))?;
        let to_ms = now_ms();
        self.canon.window(from_ms, to_ms);
        Ok(Exchange {
            response,
            from_ms,
            to_ms,
        })
    }

    /// Sends all at once, each on its own connection.
    pub async fn send_together(&mut self, requests: &[Request]) -> Result<Vec<Exchange>> {
        let from_ms = now_ms();
        let mut set = tokio::task::JoinSet::new();
        for (i, request) in requests.iter().enumerate() {
            let (address, request) = (self.client.address().to_owned(), request.clone());
            set.spawn(async move {
                let answer = Client::new(address).send(&request).await;
                (i, answer.map_err(|e| e.to_string()))
            });
        }
        let mut answers = Vec::new();
        while let Some(joined) = set.join_next().await {
            let (i, answer) = joined?;
            answers.push((i, answer?));
        }
        answers.sort_by_key(|(i, _)| *i);
        let to_ms = now_ms();
        self.canon.window(from_ms, to_ms);
        Ok(answers
            .into_iter()
            .map(|(_, response)| Exchange {
                response,
                from_ms,
                to_ms,
            })
            .collect())
    }

    /// Sends the requests while a statement holds its locks and lets go once all of them wait in
    /// Postgres. In order, each is sent as soon as the one before waits; otherwise all at once.
    /// Returns whether each of them did wait. If their clients are `gone` by then, there is no answer.
    pub async fn send_queued(
        &mut self,
        requests: &[Request],
        hold: &str,
        all: &Together,
    ) -> Result<(Vec<Exchange>, bool)> {
        let in_order = !all.chance;
        let hold = self.world.fill(hold, &self.saved)?;
        let database = self.database.clone().ok_or("this server has no database")?;
        let tracker = self.tracker.as_mut().ok_or("this server has no database")?;
        let from_ms = now_ms();
        tracker.execute(&format!("BEGIN; {hold}")).await?;
        let mut answers: Vec<tokio::task::JoinHandle<_>> = Vec::new();
        let mut queued = true;
        let mut first = None;
        for (i, request) in requests.iter().enumerate() {
            let (address, request) = (self.client.address().to_owned(), request.clone());
            answers.push(tokio::spawn(async move {
                let answer = Client::new(address).send(&request).await;
                answer.map_err(|e| e.to_string())
            }));
            if !in_order && answers.len() < requests.len() {
                continue;
            }
            let watched = if in_order {
                &answers[i..]
            } else {
                &answers[..]
            };
            let answered = || watched.iter().any(|answer| answer.is_finished());
            while !answered() {
                let waiting = tracker.waiting(&database).await?;
                if waiting > i {
                    break;
                }
                first = first.or((waiting > 0).then(tokio::time::Instant::now));
                if first.is_some_and(|first| first.elapsed() > QUEUE_LIMIT) {
                    queued = false;
                    break;
                }
                tokio::time::sleep(POLL).await;
            }
            queued &= !answered();
        }
        if all.gone {
            for answer in answers.drain(..) {
                answer.abort();
                // Its connection is closed once the task is gone.
                queued &= answer.await.is_err_and(|e| e.is_cancelled());
            }
            tokio::time::sleep(HEARD).await;
        }
        let end = if all.keep { "COMMIT" } else { "ROLLBACK" };
        tracker.execute(end).await?;
        if all.gone {
            while !tracker.quiet(&database, QUIET_MS).await? {
                tokio::time::sleep(POLL).await;
            }
        }
        let mut responses = Vec::new();
        for answer in answers {
            responses.push(answer.await??);
        }
        let to_ms = now_ms();
        self.canon.window(from_ms, to_ms);
        let exchange = |response| Exchange {
            response,
            from_ms,
            to_ms,
        };
        Ok((responses.into_iter().map(exchange).collect(), queued))
    }

    /// Whether a query returns true.
    pub async fn holds(&mut self, query: &str) -> Result<bool> {
        let query = self.world.fill(query, &self.saved)?;
        let tracker = self.tracker.as_mut().ok_or("this server has no database")?;
        tracker.truth(&query).await
    }

    /// Changes how the mail server, Slack or the analytics host behave.
    pub fn outside(&self, modes: &BTreeMap<String, String>) -> Result<()> {
        let recorder = self.recorder.as_ref().ok_or("no recorder to break")?;
        modes
            .iter()
            .try_for_each(|(who, how)| recorder.set(who, how))
    }

    /// Waits until a service outside has been called this often, and returns how often it was.
    pub async fn reached(&self, service: &str, calls: usize) -> Result<usize> {
        let recorder = self.recorder.as_ref().ok_or("no recorder to ask")?;
        let started = tokio::time::Instant::now();
        while recorder.calls(service)? < calls && started.elapsed() < MAIL_LIMIT {
            tokio::time::sleep(POLL).await;
        }
        recorder.calls(service)
    }

    /// Forgets what changed since the last call.
    pub async fn rebase(&mut self) -> Result<()> {
        match &mut self.tracker {
            Some(tracker) => tracker.rebase().await,
            None => Ok(()),
        }
    }

    fn hear(&mut self) {
        if let Some(recorder) = &self.recorder {
            self.heard.extend(recorder.take());
        }
    }

    /// Waits for a mail that matches and returns the first group.
    async fn mail(&mut self, pattern: &str) -> Result<String> {
        let pattern = regex::Regex::new(pattern)?;
        let started = tokio::time::Instant::now();
        loop {
            self.hear();
            let found = self.heard.iter().rev().find_map(|s| {
                let text = s.plain()?;
                Some(pattern.captures(&text)?.get(1)?.as_str().to_owned())
            });
            match found {
                Some(v) => return Ok(v),
                None if started.elapsed() > MAIL_LIMIT => {
                    return Err(format!("no mail matches {pattern}").into());
                }
                None => tokio::time::sleep(POLL).await,
            }
        }
    }

    /// Keeps what later requests refer to. Every saved value gets its name here, so sending it
    /// back does not turn it into a literal.
    pub async fn save(&mut self, spec: &Spec, response: &Response) -> Result<()> {
        let mut found = Vec::new();
        if !spec.save.is_empty() {
            let body: serde_json::Value = serde_json::from_slice(&response.decoded()?)?;
            for (name, pointer) in &spec.save {
                let value = body
                    .pointer(pointer)
                    .ok_or_else(|| format!("nothing at {pointer} to save as {name}"))?;
                let text = value
                    .as_str()
                    .map_or_else(|| value.to_string(), str::to_owned);
                found.push((name.clone(), text));
            }
        }
        for (name, header) in &spec.save_header {
            let value = response
                .header(header)
                .ok_or_else(|| format!("no header {header} to save as {name}"))?;
            found.push((name.clone(), value.to_owned()));
        }
        for (name, pattern) in &spec.save_mail {
            found.push((name.clone(), self.mail(pattern).await?));
        }
        for (name, value) in found {
            let _ = self.canon.text(&value);
            self.saved.insert(name, value);
        }
        Ok(())
    }

    /// Runs SQL that is part of the scenario; what it changes is the new baseline.
    pub async fn prepare(&mut self, sql: &str) -> Result<()> {
        let sql = self.world.fill(sql, &self.saved)?;
        self.canon.sent(&sql);
        let from = now_ms();
        let tracker = self.tracker.as_mut().ok_or("this server has no database")?;
        tracker.execute(&sql).await?;
        tracker.rebase().await?;
        self.canon.window(from, now_ms());
        Ok(())
    }

    /// The rows changed since the last call.
    pub async fn changed(&mut self) -> Result<Vec<String>> {
        match &mut self.tracker {
            Some(tracker) => tracker.changed(&mut self.canon).await,
            None => Ok(Vec::new()),
        }
    }

    /// Asks the server to stop, as the platform does, and returns how it ended and what it sent
    /// out over its life.
    pub async fn stop(mut self) -> Result<Stopped> {
        if let Some(proxy) = &self.proxy {
            proxy.set("ok")?;
        }
        let mut ended = Vec::new();
        for process in self.processes.iter_mut().rev() {
            if let Some(pid) = process.child.id() {
                Command::new("kill")
                    .args(["-TERM", &pid.to_string()])
                    .status()
                    .await?;
            }
            let status = tokio::time::timeout(STOP_LIMIT, process.child.wait()).await;
            ended.push(match status {
                Ok(status) => status?.to_string(),
                Err(_) => {
                    process.child.kill().await?;
                    "still running".into()
                }
            });
        }
        self.hear();
        let sent = std::mem::take(&mut self.heard);
        self.canon.window(self.boot.0, now_ms());
        let rows = self.changed().await?;
        if let Some(tracker) = self.tracker.take() {
            tracker.close().await?;
        }
        if let Some(database) = &self.database {
            self.world.drop_database(database).await?;
        }
        self.recorder = None;
        self.proxy = None;
        for port in &self.ports {
            self.world.release(*port);
        }
        // Only the server under test; a Node beside it is scaffolding.
        Ok(Stopped {
            status: ended.first().cloned().unwrap_or_default(),
            rows,
            sent,
            canon: self.canon,
        })
    }
}

fn node(
    world: &World,
    mut vars: BTreeMap<String, String>,
    port: u16,
    coverage: Option<&PathBuf>,
    log: &PathBuf,
) -> Result<Process> {
    let backend = world.settings.node_root.join("backend");
    let mut command = Command::new(&world.node);
    if let Some(dir) = coverage {
        let root = &world.settings.node_root;
        vars.insert("NODE_V8_COVERAGE".into(), dir.display().to_string());
        vars.insert("PARITY_COVERAGE_ROOT".into(), root.display().to_string());
        let hook = world
            .settings
            .root
            .join(CRATE_DIR)
            .join("branches/hook.cjs");
        command.arg("-r").arg(hook);
    }
    command.arg("dist/src/server.js").current_dir(backend);
    spawn(command, vars, port, log)
}

fn spawn(
    mut command: Command,
    vars: BTreeMap<String, String>,
    port: u16,
    log: &PathBuf,
) -> Result<Process> {
    let file = std::fs::File::options()
        .create(true)
        .append(true)
        .open(log)?;
    let child = command
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HOME", std::env::var("HOME").unwrap_or_default())
        .envs(vars)
        .stdin(Stdio::null())
        .stdout(file.try_clone()?)
        .stderr(file)
        .kill_on_drop(true)
        .spawn()?;
    Ok(Process { child, port })
}
