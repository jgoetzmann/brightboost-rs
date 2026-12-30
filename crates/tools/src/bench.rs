//! `cargo bright bench`: the same requests to Node and to Rust, one server at a time, each on its own
//! copy of the corpus database. CPU is the server process's own, so the load generator and Postgres
//! do not count.
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use brightboost_parity::{
    Result,
    corpus::{self, Action, Spec},
    http::{Client, Request},
    ledger::Ledger,
    world::{SESSION_SECRET, World},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    process::{Child, Command},
};

use crate::{args::Args, parity, root};

pub const OPTIONS: &[&str] = &[
    "rust-bin",
    "seconds",
    "rounds",
    "clients",
    "delay-ms",
    "every",
    "gate",
    "plant",
    "node-root",
    "node-ref",
    "pg",
    "template",
    "prefix",
    "ports",
];

/// Reads that cover every shape the server has: cached, one row, many rows, sums and nested trees.
const CASES: [(&str, &str, &str); 12] = [
    ("modules", "student", "/api/modules"),
    ("module", "student", "/api/module/k2-stem-maze-maps"),
    ("progress", "s01", "/api/progress"),
    ("sign-in load", "s01", "/api/get-progress"),
    (
        "progress map",
        "student",
        "/api/progress/student-123?module=k2-stem-maze-maps",
    ),
    ("specialty", "s01", "/api/avatar/specialty-status"),
    ("profile", "student", "/api/profile"),
    ("stats", "s01", "/api/student/stats"),
    ("impact", "teacher", "/api/teacher/reports/impact"),
    ("courses", "teacher", "/api/teacher/courses"),
    ("assignments", "s01", "/api/student/assignments"),
    ("pathways home", "learner", "/api/pathways/student/home"),
];
/// The step of the plan that ports the reads.
const READS: u8 = 2;
/// Before counting starts: Node compiles its hot paths, both fill their caches and pools.
const WARM_UP: Duration = Duration::from_millis(700);
/// A round ends when this many requests of each client are answered, however long that takes: far from
/// the database, a page that asks thirty questions one after another answers nobody within a second.
const LEAST_ANSWERS: usize = 3;
/// By then a server that still has not answered has a fault of another kind.
const ROUND_LIMIT: Duration = Duration::from_secs(60);
const LOOK_AGAIN: Duration = Duration::from_millis(50);
const START_LIMIT: Duration = Duration::from_secs(30);
/// Linux reports process time in hundredths of a second.
const TICKS_PER_SECOND: f64 = 100.0;
/// The app-wide limiter allows 1,000 requests an address, so every request takes the next address.
const ADDRESSES: u32 = 1 << 16;

pub struct Server {
    pub child: Child,
    pub address: String,
}

#[derive(Clone, Copy, Debug)]
struct Sample {
    per_second: f64,
    cpu_us: f64,
    p50_us: f64,
    p99_us: f64,
}

/// How many times less CPU than Node: one number for all cases, and others for the cases named.
struct Gate {
    least: f64,
    named: BTreeMap<String, f64>,
}

impl Gate {
    /// `15,/health=11`.
    fn parse(text: &str, cases: &[(String, String, String)]) -> Result<Self> {
        let (least, named) = text.split_once(',').unwrap_or((text, ""));
        let mut out = Self {
            least: least.parse()?,
            named: BTreeMap::new(),
        };
        for one in named.split(',').filter(|one| !one.is_empty()) {
            let (name, least) = one.split_once('=').ok_or("--gate is N,NAME=N,…")?;
            if !cases.iter().any(|(case, ..)| case == name) {
                return Err(format!("--gate names {name}, which is no case").into());
            }
            out.named.insert(name.to_owned(), least.parse()?);
        }
        Ok(out)
    }

    /// Nothing, or in words what is wrong with the case.
    fn missed(&self, name: &str, node: Sample, rust: Sample) -> Option<String> {
        let least = self.named.get(name).unwrap_or(&self.least);
        let cpu = node.cpu_us < least * rust.cpu_us;
        let slower = rust.p50_us > node.p50_us;
        let what = match (cpu, slower) {
            (false, false) => return None,
            (true, false) => format!("under {least}x"),
            (false, true) => "slower at the median".to_owned(),
            (true, true) => format!("under {least}x, slower at the median"),
        };
        Some(format!("{name}: {what}"))
    }
}

pub fn number(args: &Args, name: &str, default: f64) -> Result<f64> {
    Ok(args.get(name).map_or(Ok(default), str::parse)?)
}

/// Seconds of processor time the process has used.
pub fn cpu_seconds(pid: u32) -> Result<f64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat"))?;
    let after_name = stat.rsplit(')').next().unwrap_or_default();
    // `utime` and `stime` are fields 14 and 15; the name is field 2.
    let ticks: f64 = after_name
        .split_whitespace()
        .skip(11)
        .take(2)
        .filter_map(|field| field.parse::<f64>().ok())
        .sum();
    Ok(ticks / TICKS_PER_SECOND)
}

/// Forwards to Postgres, holding every piece back by half a round trip.
async fn distance(to: String, half: Duration) -> Result<u16> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let port = listener.local_addr()?.port();
    tokio::spawn(async move {
        while let Ok((near, _)) = listener.accept().await {
            let Ok(far) = TcpStream::connect(&to).await else {
                continue;
            };
            let _ = (near.set_nodelay(true), far.set_nodelay(true));
            let (near, far) = (near.into_split(), far.into_split());
            tokio::spawn(carry(near.0, far.1, half));
            tokio::spawn(carry(far.0, near.1, half));
        }
    });
    Ok(port)
}

async fn carry(
    mut from: tokio::net::tcp::OwnedReadHalf,
    mut to: tokio::net::tcp::OwnedWriteHalf,
    half: Duration,
) {
    let (send, mut queue) = tokio::sync::mpsc::unbounded_channel::<(Instant, Vec<u8>)>();
    tokio::spawn(async move {
        while let Some((due, bytes)) = queue.recv().await {
            tokio::time::sleep_until(due.into()).await;
            if to.write_all(&bytes).await.is_err() {
                return;
            }
        }
    });
    let mut buffer = vec![0; 64 * 1024];
    while let Ok(n @ 1..) = from.read(&mut buffer).await {
        if send
            .send((Instant::now() + half, buffer[..n].to_vec()))
            .is_err()
        {
            return;
        }
    }
}

pub async fn start(
    world: &World,
    rust: Option<&Path>,
    port: u16,
    database: &str,
    delay: f64,
) -> Result<Server> {
    let postgres = &world.settings.postgres;
    let url = if delay > 0.0 {
        let half = Duration::from_secs_f64(delay / 2000.0);
        let near = distance(postgres.address().to_owned(), half).await?;
        postgres.url_through(near, database)
    } else {
        postgres.url(database)
    };
    let mut command = match rust {
        Some(binary) => Command::new(binary),
        None => {
            let mut node = Command::new(&world.node);
            node.arg("dist/src/server.js")
                .current_dir(world.settings.node_root.join("backend"));
            node
        }
    };
    let child = command
        .env("NODE_ENV", "production")
        .env("SESSION_SECRET", SESSION_SECRET)
        .env("PORT", port.to_string())
        .env("DATABASE_URL", &url)
        .env("DIRECT_URL", &url)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let address = format!("127.0.0.1:{port}");
    let started = Instant::now();
    let probe = get("/health", None);
    while !Client::new(&address)
        .send(&probe)
        .await
        .is_ok_and(|r| r.status == 200)
    {
        if started.elapsed() > START_LIMIT {
            return Err(format!("no answer on {address}").into());
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    Ok(Server { child, address })
}

fn get(target: &str, authorization: Option<&str>) -> Request {
    let mut headers = vec![
        ("Host".to_owned(), "bench.test".to_owned()),
        ("Accept-Encoding".to_owned(), "gzip, br".to_owned()),
        ("X-Forwarded-For".to_owned(), String::new()),
    ];
    if let Some(token) = authorization {
        headers.push(("Authorization".to_owned(), token.to_owned()));
    }
    Request {
        method: "GET".to_owned(),
        target: target.to_owned(),
        headers,
        body: None,
    }
}

async fn load(
    server: &Server,
    request: &Request,
    clients: u32,
    time: Duration,
    next: &Arc<AtomicU32>,
) -> Result<Sample> {
    let pid = server.child.id().ok_or("the server stopped")?;
    let (counting, stop) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    let answered = Arc::new(AtomicUsize::new(0));
    let mut running = Vec::new();
    for _ in 0..clients {
        let mut client = Client::new(&server.address);
        let (mut request, next) = (request.clone(), next.clone());
        let (counting, stop, answered) = (counting.clone(), stop.clone(), answered.clone());
        running.push(tokio::spawn(async move {
            let mut times = Vec::new();
            while !stop.load(Ordering::Relaxed) {
                let n = next.fetch_add(1, Ordering::Relaxed) % ADDRESSES;
                request.headers[2].1 = format!("10.1.{}.{}", n >> 8, n & 255);
                let sent = Instant::now();
                let status = client.send(&request).await?.status;
                if status != 200 {
                    return Err(format!("{} answered {status}", request.target).into());
                }
                if counting.load(Ordering::Relaxed) {
                    times.push(sent.elapsed());
                    answered.fetch_add(1, Ordering::Relaxed);
                }
            }
            Ok::<_, Box<dyn std::error::Error + Send + Sync>>(times)
        }));
    }
    tokio::time::sleep(WARM_UP).await;
    let (cpu, from) = (cpu_seconds(pid)?, Instant::now());
    counting.store(true, Ordering::Relaxed);
    tokio::time::sleep(time).await;
    let least = clients as usize * LEAST_ANSWERS;
    while answered.load(Ordering::Relaxed) < least && from.elapsed() < ROUND_LIMIT {
        tokio::time::sleep(LOOK_AGAIN).await;
    }
    counting.store(false, Ordering::Relaxed);
    let (cpu, elapsed) = (cpu_seconds(pid)? - cpu, from.elapsed());
    stop.store(true, Ordering::Relaxed);
    let mut times = Vec::new();
    for client in running {
        times.extend(client.await??);
    }
    times.sort_unstable();
    let count = times.len();
    if count == 0 {
        return Err("no request finished".into());
    }
    let at = |share: f64| times[((count - 1) as f64 * share) as usize].as_secs_f64() * 1e6;
    Ok(Sample {
        per_second: count as f64 / elapsed.as_secs_f64(),
        cpu_us: cpu * 1e6 / count as f64,
        p50_us: at(0.5),
        p99_us: at(0.99),
    })
}

/// One request for each ported read: of those the corpus sends to the untouched database, the one with
/// the longest answer. Routes that let an account ask only so often are left out, and named; any other
/// read without a request is an error, or a changed case would take it out of the measurement unseen.
async fn every(world: &World, node: &Server) -> Result<Vec<(String, String, String)>> {
    let ledger = Ledger::load(&root()?)?;
    let scenarios = corpus::load(&root()?, &ledger)?;
    let mut client = Client::new(&node.address);
    let mut found = Vec::new();
    for route in ledger
        .routes
        .iter()
        .filter(|r| r.method == "GET" && r.step == READS)
    {
        if route.limiters.iter().any(|l| l != "apiLimiter") {
            println!("not measured, it has its own limiter: {}", route.path);
            continue;
        }
        let untouched = scenarios
            .iter()
            .filter(|s| s.env.is_empty() && s.unset.is_empty())
            .flat_map(|s| {
                let reads = s.actions.iter().map_while(|a| match a {
                    Action::Request(spec) if spec.method == "GET" => Some(spec),
                    _ => None,
                });
                reads.collect::<Vec<&Spec>>()
            });
        let mut longest: Option<(usize, &Spec)> = None;
        for spec in untouched {
            let plain = spec.headers.is_empty() && spec.without.is_empty();
            let same = ledger
                .find(&spec.method, &spec.path)
                .is_some_and(|r| r.key() == route.key());
            if !(plain && same && spec.expect == Some(200)) {
                continue;
            }
            let mut request = get(&spec.path, world.authorization(&spec.user)?.as_deref());
            request.headers[2].1 = "10.2.0.1".to_owned();
            let answer = client.send(&request).await?;
            if answer.status == 200 && longest.is_none_or(|(size, _)| answer.body.len() > size) {
                longest = Some((answer.body.len(), spec));
            }
        }
        let Some((_, spec)) = longest else {
            return Err(format!("no case can measure {}", route.path).into());
        };
        found.push((route.path.clone(), spec.user.clone(), spec.path.clone()));
    }
    Ok(found)
}

/// The median of each figure.
fn middle(samples: &[Sample]) -> Sample {
    let of = |figure: fn(&Sample) -> f64| {
        let mut all: Vec<f64> = samples.iter().map(figure).collect();
        all.sort_by(f64::total_cmp);
        all[all.len() / 2]
    };
    Sample {
        per_second: of(|s| s.per_second),
        cpu_us: of(|s| s.cpu_us),
        p50_us: of(|s| s.p50_us),
        p99_us: of(|s| s.p99_us),
    }
}

pub fn server_binary(args: &Args) -> Result<PathBuf> {
    let binary = args.or_env(
        "rust-bin",
        "BB_RUST_BIN",
        "target/release/brightboost-server",
    );
    Ok(std::fs::canonicalize(&binary).map_err(|e| format!("the Rust server {binary}: {e}"))?)
}

pub fn bench(args: &Args) -> Result<bool> {
    let binary = server_binary(args)?;
    let time = Duration::from_secs_f64(number(args, "seconds", 1.0)?);
    let rounds = number(args, "rounds", 1.0)? as usize;
    let clients = number(args, "clients", 64.0)? as u32;
    let delay = number(args, "delay-ms", 0.0)?;
    // Node's own handlers stand in for ours, as slow as they are.
    let plant = args.has("plant");
    let settings = parity::settings(args)?;
    parity::runtime()?.block_on(async {
        let (settings, _postgres) = settings;
        let world = World::build(settings).await?;
        let first = *world.settings.ports.start();
        let (left, right) = (world.clone_database(false).await?, world.clone_database(false).await?);
        let node = start(&world, None, first, &left, delay).await?;
        let rust = start(&world, Some(&binary), first + 1, &right, delay).await?;
        println!(
            "{clients} clients, {rounds} rounds of {} s, {delay} ms to the database\n\
             {:52} {:>9} {:>9} {:>6}  {:>9} {:>9} {:>6}  {:>9} {:>9} {:>9} {:>9}",
            time.as_secs_f64(),
            "", "node cpu", "rust cpu", "gain", "node/s", "rust/s", "gain", "node p50", "rust p50",
            "node p99", "rust p99"
        );
        let next = Arc::new(AtomicU32::new(0));
        let cases = if args.has("every") {
            every(&world, &node).await?
        } else {
            let own = |(name, user, target): (&str, &str, &str)| {
                (name.to_owned(), user.to_owned(), target.to_owned())
            };
            CASES.map(own).to_vec()
        };
        let gate = args.get("gate").map(|text| Gate::parse(text, &cases)).transpose()?;
        let (mut missed, mut measured) = (Vec::new(), 0);
        for (name, user, target) in &cases {
            if !args.words.is_empty() && !args.words.iter().any(|w| name.contains(w.as_str())) {
                continue;
            }
            let request = get(target, world.authorization(user)?.as_deref());
            measured += 1;
            let (mut on_node, mut on_rust) = (Vec::new(), Vec::new());
            for _ in 0..rounds.max(1) {
                on_node.push(load(&node, &request, clients, time, &next).await?);
                on_rust.push(load(if plant { &node } else { &rust }, &request, clients, time, &next).await?);
            }
            let (n, r) = (middle(&on_node), middle(&on_rust));
            missed.extend(gate.as_ref().and_then(|gate| gate.missed(name, n, r)));
            println!(
                "{name:52} {:7.0}us {:7.0}us {:5.1}x  {:9.0} {:9.0} {:5.1}x  {:7.0}us {:7.0}us {:7.0}us {:7.0}us",
                n.cpu_us,
                r.cpu_us,
                n.cpu_us / r.cpu_us,
                n.per_second,
                r.per_second,
                r.per_second / n.per_second,
                n.p50_us,
                r.p50_us,
                n.p99_us,
                r.p99_us
            );
        }
        drop((node, rust));
        world.drop_database(&left).await?;
        world.drop_database(&right).await?;
        world.close().await?;
        if gate.is_some() {
            println!("{} of {measured} miss their gate", missed.len());
            missed.iter().for_each(|what| println!("{what}"));
        }
        if measured == 0 {
            return Err("no case has that name".into());
        }
        Ok(missed.is_empty())
    })
}

#[cfg(test)]
mod tests {
    use std::{
        process::Stdio,
        sync::{Arc, atomic::AtomicU32},
        time::Duration,
    };

    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    use super::{Gate, Sample, Server, get, load};

    fn sample(cpu_us: f64, p50_us: f64) -> Sample {
        Sample {
            per_second: 1.0,
            cpu_us,
            p50_us,
            p99_us: p50_us,
        }
    }

    #[test]
    fn a_case_answers_to_its_own_number_or_to_the_one_of_all() {
        let cases = ["/health", "/slow"].map(|n| (n.to_owned(), String::new(), String::new()));
        let gate = Gate::parse("15,/health=11", &cases).expect("a gate");
        let node = sample(150.0, 100.0);
        let missed = |name, cpu, p50| gate.missed(name, node, sample(cpu, p50));
        assert_eq!(missed("/slow", 10.0, 100.0), None);
        assert_eq!(
            missed("/slow", 10.1, 100.0).as_deref(),
            Some("/slow: under 15x")
        );
        assert_eq!(missed("/health", 13.0, 100.0), None);
        assert!(missed("/health", 14.0, 100.0).is_some());
        assert_eq!(
            missed("/slow", 1.0, 100.1).as_deref(),
            Some("/slow: slower at the median")
        );
        for wrong in ["", "x", "15,/health", "15,/healt=11", "15,/health=x"] {
            assert!(Gate::parse(wrong, &cases).is_err(), "{wrong}");
        }
    }
    /// Slower than the round it is measured in: 300 ms for an answer, 10 ms for a round.
    #[tokio::test]
    async fn a_round_waits_for_a_slow_server() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
        let address = listener.local_addr().expect("an address").to_string();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut asked = [0; 1024];
                    while socket.read(&mut asked).await.is_ok_and(|n| n > 0) {
                        tokio::time::sleep(Duration::from_millis(300)).await;
                        let answer = b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n";
                        if socket.write_all(answer).await.is_err() {
                            break;
                        }
                    }
                });
            }
        });
        let child = tokio::process::Command::new("sleep")
            .arg("60")
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .expect("a process whose CPU is read");
        let server = Server { child, address };
        let next = Arc::new(AtomicU32::new(0));
        let time = Duration::from_millis(10);
        let sample = load(&server, &get("/", None), 2, time, &next)
            .await
            .expect("a sample");
        assert!(sample.p50_us >= 300_000.0, "{sample:?}");
    }
}
