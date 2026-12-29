//! `cargo bright undo`: the undo of the cutover, rehearsed under load.
//!
//! Many learners finish activities at a Rust server. A third of the way the last Node server takes its
//! place, on the same database, and later a second Rust server the place of Node. Then nobody may have
//! been turned away, and every ledger must add up.
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use brightboost_parity::{
    Result,
    http::{Client, Request},
    world::{World, now_ms},
};
use serde_json::{Value, json};
use sqlx::{AssertSqlSafe, Connection as _, PgConnection};
use tokio::{process::Command, sync::watch, time::timeout};

use crate::{
    args::Args,
    bench::{Server, cpu_seconds, number, server_binary, start},
    finishes::{ACTIVITIES, Finish, Told, setup, storm, wrong},
    parity,
};

pub const OPTIONS: &[&str] = &[
    "rust-bin",
    "count",
    "clients",
    "plant",
    "node-root",
    "node-ref",
    "pg",
    "template",
    "prefix",
    "ports",
];

/// Node needs about 7 ms for a finish and none for one that it does not see. Between them lies what
/// says who did the work.
const NODE_WORKS: f64 = 0.001;
/// The server's own limit is 8 seconds.
const STOP_LIMIT: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(2);
const SHOWN: usize = 20;

fn post(target: &str, body: &Value) -> Request {
    let headers = [("Host", "bench.test"), ("Content-Type", "application/json")];
    Request {
        method: "POST".to_owned(),
        target: target.to_owned(),
        headers: headers
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
            .to_vec(),
        body: Some(body.to_string().into_bytes()),
    }
}

/// Signs a teacher and a learner in at one server, and asks the other who they are.
async fn sign_in(at: &str, then: &str) -> Result<()> {
    let teacher = json!({ "email": "owner@parity.example", "password": "Password1" });
    let learner = json!({ "courseId": "px-small", "studentId": "px-pin", "pin": "1234" });
    for (target, body, id) in [
        ("/api/login", teacher, "px-owner"),
        ("/api/auth/class-login", learner, "px-pin"),
    ] {
        let answer = Client::new(at).send(&post(target, &body)).await?;
        let session: Value = serde_json::from_slice(&answer.body)?;
        let token = session["token"]
            .as_str()
            .ok_or_else(|| format!("{target} answered {}", answer.status))?;
        let who = Request {
            method: "GET".to_owned(),
            target: "/api/get-progress".to_owned(),
            headers: vec![
                ("Host".to_owned(), "bench.test".to_owned()),
                ("Authorization".to_owned(), format!("Bearer {token}")),
            ],
            body: None,
        };
        let answer = Client::new(then).send(&who).await?;
        let known: Value = serde_json::from_slice(&answer.body)?;
        if known["user"]["id"] != id {
            return Err(format!(
                "{id} signed in at {at}, and {then} answered {}: {known}",
                answer.status
            )
            .into());
        }
    }
    Ok(())
}

/// Sends the storm to whichever server is in front.
async fn send(
    storm: Arc<Vec<Finish>>,
    next: Arc<AtomicUsize>,
    told: Arc<Told>,
    front: watch::Receiver<String>,
) -> Result<()> {
    let now_s = now_ms() / 1000;
    let mut client = Client::new(front.borrow().clone());
    loop {
        let n = next.fetch_add(1, Ordering::Relaxed);
        let Some(finish) = storm.get(n) else {
            return Ok(());
        };
        let request = finish.request(n, now_s);
        let answer = loop {
            if client.address() != *front.borrow() {
                client = Client::new(front.borrow().clone());
            }
            match client.send(&request).await {
                // The server left between the look at its address and the request. The app sends a
                // finish again with the same attempt too.
                Err(_) if client.address() != *front.borrow() => {}
                answer => break answer?,
            }
        };
        told.add(*finish, &answer)?;
    }
}

/// Stops a server as its host does, and returns how long its last requests took.
async fn retire(mut server: Server) -> Result<Duration> {
    let pid = server.child.id().ok_or("the server stopped by itself")?;
    let asked = Instant::now();
    Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .status()
        .await?;
    let ended = timeout(STOP_LIMIT, server.child.wait())
        .await
        .map_err(|_| "the server did not stop")??;
    if !ended.success() {
        return Err(format!("the server ended with {ended}").into());
    }
    Ok(asked.elapsed())
}

async fn rehearse(world: &World, args: &Args, binary: &Path) -> Result<Vec<String>> {
    let learners = (number(args, "count", 6_000.0)? as usize).div_ceil(ACTIVITIES);
    let clients = number(args, "clients", 64.0)? as usize;
    let database = world.clone_database(false).await?;
    let url = world.settings.postgres.url(&database);
    let mut db = PgConnection::connect(&url).await?;
    sqlx::raw_sql(AssertSqlSafe(setup(learners)))
        .execute(&mut db)
        .await?;
    db.close().await?;

    let mut ports = world.settings.ports.clone();
    let mut port = || ports.next().ok_or("no port is left");
    let node = start(world, None, port()?, &database, 0.0).await?;
    let node_pid = node.child.id().ok_or("Node stopped")?;
    let mut front = Some(start(world, Some(binary), port()?, &database, 0.0).await?);
    let ours = front.as_ref().map_or("", |f| &f.address).to_owned();
    sign_in(&ours, &node.address).await?;
    sign_in(&node.address, &ours).await?;

    let storm = Arc::new(storm(learners));
    let (next, told) = (Arc::new(AtomicUsize::new(0)), Arc::new(Told::new(learners)));
    let (moved, address) = watch::channel(ours);
    let mut running = tokio::task::JoinSet::new();
    let mut from = (cpu_seconds(node_pid)?, 0);
    for _ in 0..clients {
        running.spawn(send(
            storm.clone(),
            next.clone(),
            told.clone(),
            address.clone(),
        ));
    }
    let mut problems = Vec::new();
    let turns = [
        ("Rust", Some(args.has("plant"))),
        ("Node, after the undo", Some(true)),
        ("Rust again", None),
    ];
    for (i, (who, then)) in turns.into_iter().enumerate() {
        let until = storm.len() * (i + 1) / turns.len();
        while next.load(Ordering::Relaxed) < until && !running.is_empty() {
            if let Some(client) = running.try_join_next() {
                client??;
            }
            tokio::time::sleep(POLL).await;
        }
        let mut last = Duration::ZERO;
        if let Some(to_rust) = then {
            let after = if to_rust {
                Some(start(world, Some(binary), port()?, &database, 0.0).await?)
            } else {
                None
            };
            moved.send_replace(after.as_ref().unwrap_or(&node).address.clone());
            // Node stays, idle, so that what it used can be read to the end.
            if let Some(before) = std::mem::replace(&mut front, after) {
                last = retire(before).await?;
            }
        } else {
            while let Some(client) = running.join_next().await {
                client??;
            }
        }
        let now = (
            cpu_seconds(node_pid)?,
            next.load(Ordering::Relaxed).min(storm.len()),
        );
        let (cpu, count) = (now.0 - from.0, now.1 - from.1);
        println!(
            "{who}: {count} finishes, {cpu:.1} s of Node's CPU, stopped {} ms after it was asked to",
            last.as_millis()
        );
        let node_worked = cpu > count as f64 * NODE_WORKS;
        if node_worked != (i == 1) {
            let did = if node_worked { "did" } else { "did not do" };
            problems.push(format!("{who}: Node {did} the work"));
        }
        from = now;
    }
    if let Some(front) = front {
        retire(front).await?;
    }
    retire(node).await?;
    problems.extend(wrong(&url, learners, &told).await?);
    world.drop_database(&database).await?;
    println!(
        "{} finishes of {learners} learners, every one answered",
        storm.len()
    );
    Ok(problems)
}

pub fn undo(args: &Args) -> Result<bool> {
    let binary = server_binary(args)?;
    let settings = parity::settings(args)?;
    parity::runtime()?.block_on(async {
        let (settings, _postgres) = settings;
        let world = World::build(settings).await?;
        let problems = rehearse(&world, args, &binary).await?;
        world.close().await?;
        for problem in problems.iter().take(SHOWN) {
            println!("  {problem}");
        }
        if args.has("plant") {
            println!(
                "the planted undo that never puts Node there was {}",
                if problems.is_empty() {
                    "missed"
                } else {
                    "reported"
                }
            );
            return Ok(!problems.is_empty());
        }
        Ok(problems.is_empty())
    })
}
