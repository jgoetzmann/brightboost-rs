//! `cargo bright finishes`: many learners finish activities at once, some of them twice, and then every
//! ledger must add up. It is the storm the reward transaction is written for, and it measures what one
//! rewarded finish costs each server.
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicI64, AtomicUsize, Ordering},
    },
    time::Instant,
};

use brightboost_parity::{
    Result,
    auth::token,
    http::{Client, Request, Response},
    world::{SESSION_SECRET, World, now_ms},
};
use serde_json::Value;
use sqlx::{AssertSqlSafe, Connection as _, PgConnection, Row as _};

use crate::{
    args::Args,
    bench::{Server, cpu_seconds, number, server_binary, start},
    parity,
};

pub const OPTIONS: &[&str] = &[
    "rust-bin",
    "count",
    "node-count",
    "clients",
    "delay-ms",
    "gate",
    "node-root",
    "node-ref",
    "pg",
    "template",
    "prefix",
    "ports",
];

/// Enough for ten levels, and few enough that one learner's finishes meet each other.
pub const ACTIVITIES: usize = 20;
/// So many learners play at the same time. With 64 clients each has four finishes under way.
const TOGETHER: usize = 16;
/// Several activities share a game, so that they meet at its record too.
const GAMES: usize = 5;
/// Every third activity has ten rounds, of which a play finishes some.
const ROUNDS: usize = 10;
/// Every so many finishes are sent twice, as a client does that got no answer, and every so many are
/// played again.
const RETRIED: usize = 5;
const REPLAYED: usize = 7;
const WHOLE_XP: i64 = 50;
const G35_XP: i64 = 60;
const LEVEL_XP: i64 = 100;

/// Who takes part: a learner nobody has made an avatar for, an Explorer in a class of the lower and of the
/// upper grades, and one with a specialty, who unlocks abilities.
const KINDS: usize = 4;

fn learner(n: usize) -> String {
    format!("storm-{n}")
}

/// How many tenths of an activity its play finishes.
fn tenths(activity: usize) -> usize {
    if activity.is_multiple_of(3) {
        activity % ROUNDS + 1
    } else {
        ROUNDS
    }
}

fn score(activity: usize, attempt: usize) -> usize {
    (activity * 37 + attempt * 11) % 101
}

pub fn setup(learners: usize) -> String {
    let activities: Vec<String> = (0..ACTIVITIES)
        .map(|a| {
            let rounds = if a.is_multiple_of(3) {
                ",\"rounds\":[1,2,3,4,5,6,7,8,9,10]"
            } else {
                ""
            };
            format!(
                "('storm-{a}', 'px-l-play', 'Storm {a}', 'INTERACT', 1{a:02}, '{{\"gameKey\":\"storm_{}\"{rounds}}}')",
                a % GAMES
            )
        })
        .collect();
    format!(
        r#"INSERT INTO "Activity" (id, "lessonId", title, kind, "order", content) VALUES {};
           INSERT INTO "User" (id, name, role, "createdAt", "updatedAt")
           SELECT 'storm-' || n, 'Storm', 'student', now(), now() FROM generate_series(0, {last}) n;
           INSERT INTO "Course" (id, name, "teacherId", "joinCode", "gradeBand", "updatedAt") VALUES
             ('storm-k2', 'Storm', 'px-owner', 'STORMK2', 'k2', now()),
             ('storm-g35', 'Storm', 'px-owner', 'STORMG35', 'g3_5', now());
           INSERT INTO "Enrollment" (id, "studentId", "courseId")
           SELECT 'storm-e-' || n, 'storm-' || n, CASE n % {KINDS} WHEN 2 THEN 'storm-g35' ELSE 'storm-k2' END
           FROM generate_series(0, {last}) n WHERE n % {KINDS} > 0;
           INSERT INTO "Avatar" (id, "studentId", stage, archetype, level, xp)
           SELECT 'storm-v-' || n, 'storm-' || n,
                  (CASE n % {KINDS} WHEN 3 THEN 'SPECIALIZED' ELSE 'GENERAL' END)::"AvatarStage",
                  (CASE n % {KINDS} WHEN 3 THEN 'AI' END)::"Archetype", 1, 0
           FROM generate_series(0, {last}) n WHERE n % {KINDS} > 0;
           ANALYZE;"#,
        activities.join(", "),
        last = learners - 1
    )
}

/// One finish of the storm.
#[derive(Clone, Copy, Debug)]
pub struct Finish {
    learner: usize,
    activity: usize,
    attempt: usize,
}

impl Finish {
    fn body(self) -> String {
        let Self {
            learner,
            activity,
            attempt,
        } = self;
        let rounds = if activity.is_multiple_of(3) {
            format!(",\"roundsCompleted\":{}", tenths(activity))
        } else {
            String::new()
        };
        format!(
            r#"{{"moduleSlug":"px-play","lessonId":"px-l-play","activityId":"storm-{activity}","timeSpentS":45,"attemptId":"00000000-0000-4000-8000-{:012x}","result":{{"gameKey":"storm_{}","score":{},"total":100,"streakMax":{attempt}{rounds}}}}}"#,
            (learner * ACTIVITIES + activity) * 2 + attempt,
            activity % GAMES,
            score(activity, attempt),
        )
    }

    /// The `n`th request of the storm.
    pub fn request(self, n: usize, now_s: i64) -> Request {
        let learner = learner(self.learner);
        let auth = token(SESSION_SECRET, now_s, &learner, "student", None, Some(0));
        Request {
            method: "POST".to_owned(),
            target: "/api/progress/complete-activity".to_owned(),
            headers: [
                ("Host", "bench.test".to_owned()),
                ("Content-Type", "application/json".to_owned()),
                ("Authorization", format!("Bearer {auth}")),
                // One address may finish only so many activities.
                (
                    "X-Forwarded-For",
                    format!("10.{}.{}.{}", n >> 16 & 255, n >> 8 & 255, n & 255),
                ),
            ]
            .map(|(name, value)| (name.to_owned(), value))
            .to_vec(),
            body: Some(self.body().into_bytes()),
        }
    }
}

/// Learners in groups, every activity of a group before the next group starts.
pub fn storm(learners: usize) -> Vec<Finish> {
    let mut all = Vec::new();
    for group in (0..learners).step_by(TOGETHER) {
        for activity in 0..ACTIVITIES {
            for learner in group..(group + TOGETHER).min(learners) {
                let n = learner * ACTIVITIES + activity;
                let first = Finish {
                    learner,
                    activity,
                    attempt: 0,
                };
                all.push(first);
                if n.is_multiple_of(RETRIED) {
                    all.push(first);
                }
                if n.is_multiple_of(REPLAYED) {
                    all.push(Finish {
                        attempt: 1,
                        ..first
                    });
                }
            }
        }
    }
    all
}

/// What the answers told the learners they had gained.
#[derive(Debug, Default)]
pub struct Told {
    xp: Vec<AtomicI64>,
    levels: Vec<AtomicI64>,
}

impl Told {
    pub fn new(learners: usize) -> Self {
        let zeros = || (0..learners).map(|_| AtomicI64::new(0)).collect();
        Self {
            xp: zeros(),
            levels: zeros(),
        }
    }

    /// Adds what one answer said. Any but a 200 is an error.
    pub fn add(&self, finish: Finish, answer: &Response) -> Result<()> {
        let body: Value = serde_json::from_slice(&answer.body).unwrap_or_default();
        if answer.status != 200 {
            return Err(format!("{finish:?} answered {}: {body}", answer.status).into());
        }
        let gained = |key: &str| body["reward"][key].as_i64().unwrap_or(i64::MIN);
        self.xp[finish.learner].fetch_add(gained("xpDelta"), Ordering::Relaxed);
        self.levels[finish.learner].fetch_add(gained("levelDelta"), Ordering::Relaxed);
        Ok(())
    }
}

struct Cost {
    cpu_us: f64,
    per_second: f64,
    p50_us: f64,
    p99_us: f64,
}

async fn send(
    server: &Server,
    storm: Vec<Finish>,
    told: Arc<Told>,
    clients: usize,
) -> Result<Cost> {
    let now_s = now_ms() / 1000;
    let pid = server.child.id().ok_or("the server stopped")?;
    let (storm, next) = (Arc::new(storm), Arc::new(AtomicUsize::new(0)));
    let (cpu, from) = (cpu_seconds(pid)?, Instant::now());
    let mut running = Vec::new();
    for _ in 0..clients {
        let mut client = Client::new(&server.address);
        let (storm, next, told) = (storm.clone(), next.clone(), told.clone());
        running.push(tokio::spawn(async move {
            let mut times = Vec::new();
            loop {
                let n = next.fetch_add(1, Ordering::Relaxed);
                let Some(finish) = storm.get(n) else {
                    return Ok::<_, Box<dyn std::error::Error + Send + Sync>>(times);
                };
                let request = finish.request(n, now_s);
                let sent = Instant::now();
                let answer = client.send(&request).await?;
                times.push(sent.elapsed());
                told.add(*finish, &answer)?;
            }
        }));
    }
    let mut times = Vec::new();
    for client in running {
        times.extend(client.await??);
    }
    let (cpu, elapsed) = (cpu_seconds(pid)? - cpu, from.elapsed().as_secs_f64());
    times.sort_unstable();
    let count = times.len();
    let at = |percent: usize| times[(count - 1) * percent / 100].as_secs_f64() * 1e6;
    Ok(Cost {
        cpu_us: cpu * 1e6 / count as f64,
        per_second: count as f64 / elapsed,
        p50_us: at(50),
        p99_us: at(99),
    })
}

/// What every learner of the storm must own at its end, and what they own that differs.
pub async fn wrong(url: &str, learners: usize, told: &Told) -> Result<Vec<String>> {
    let level = 1 + ACTIVITIES as i64 / 2;
    let tenths_in_all = (0..ACTIVITIES).map(tenths).sum::<usize>() as i64;
    let mut db = PgConnection::connect(url).await?;
    let rows = sqlx::query(
        r#"SELECT substr(u.id, 7)::int AS n, v.xp::bigint, v.level::bigint, v.speed::bigint,
                  (v.hp + v.energy)::bigint AS meters, (v.control BETWEEN $1 AND 3 * $1
                   AND v.focus BETWEEN $1 AND 2 * $1)::int::bigint AS stats,
                  (SELECT count(*) FROM "Progress" WHERE "studentId" = u.id
                   AND status = 'COMPLETED' AND "timeSpentS" = 45) AS completed,
                  r.firsts, r.replays, b.plays, b.bests,
                  (SELECT count(*) FROM "UnlockedAbility" WHERE "avatarId" = v.id) AS abilities,
                  (SELECT count(*) FROM "Ability" WHERE archetype = v.archetype) AS due
           FROM "User" u JOIN "Avatar" v ON v."studentId" = u.id
           CROSS JOIN LATERAL (
             SELECT count(*) FILTER (WHERE NOT "isReplay") AS firsts,
                    count(*) FILTER (WHERE "isReplay") AS replays
             FROM "ActivityFinishReceipt" f JOIN "Progress" p ON p.id = f."progressId"
             WHERE p."studentId" = u.id) r
           CROSS JOIN LATERAL (
             SELECT sum("playCount")::bigint AS plays,
                    string_agg("bestScore"::text, ' ' ORDER BY "gameKey") AS bests
             FROM "GamePersonalBest" WHERE "studentId" = u.id AND "lastScore" <= "bestScore") b
           WHERE u.id LIKE 'storm-%' ORDER BY 1"#,
    )
    .bind(ACTIVITIES as i32)
    .fetch_all(&mut db)
    .await?;
    let mut problems = Vec::new();
    if rows.len() != learners {
        problems.push(format!(
            "{} of {learners} learners have an avatar",
            rows.len()
        ));
    }
    for row in rows {
        let n = usize::try_from(row.try_get::<i32, _>("n")?)?;
        let mut bests = [0; GAMES];
        let mut plays = 0;
        for activity in 0..ACTIVITIES {
            let again = (n * ACTIVITIES + activity).is_multiple_of(REPLAYED);
            for attempt in 0..=usize::from(again) {
                let best = &mut bests[activity % GAMES];
                *best = score(activity, attempt).max(*best);
                plays += 1;
            }
        }
        let whole = if n % KINDS == 2 { G35_XP } else { WHOLE_XP };
        let xp = tenths_in_all * whole / ROUNDS as i64 + (level - 1) * LEVEL_XP;
        let of = |name: &str| {
            row.try_get::<Option<i64>, _>(name)
                .map(Option::unwrap_or_default)
        };
        let first = ACTIVITIES as i64;
        let due = if n % KINDS == 3 { of("due")? } else { 0 };
        for (what, is, should) in [
            ("activities completed", of("completed")?, first),
            ("XP", of("xp")?, xp),
            ("XP told", told.xp[n].load(Ordering::Relaxed), xp),
            ("level", of("level")?, level),
            (
                "levels told",
                told.levels[n].load(Ordering::Relaxed),
                level - 1,
            ),
            ("speed", of("speed")?, 2 * first),
            ("hp and energy", of("meters")?, 200),
            ("control and focus in range", of("stats")?, 1),
            ("first receipts", of("firsts")?, first),
            ("replay receipts", of("replays")?, plays - first),
            ("plays on record", of("plays")?, plays),
            ("abilities", of("abilities")?, due),
        ] {
            if is != should {
                problems.push(format!("{}: {what} is {is}, not {should}", learner(n)));
            }
        }
        let (is, should) = (
            row.try_get::<Option<String>, _>("bests")?
                .unwrap_or_default(),
            bests.map(|best| best.to_string()).join(" "),
        );
        if is != should {
            problems.push(format!(
                "{}: best scores are {is}, not {should}",
                learner(n)
            ));
        }
    }
    Ok(problems)
}

/// How many problems are printed.
const SHOWN: usize = 20;

pub fn finishes(args: &Args) -> Result<bool> {
    let binary: PathBuf = server_binary(args)?;
    let count = number(args, "count", 20_000.0)? as usize;
    let node_count = number(args, "node-count", 0.0)? as usize;
    let clients = number(args, "clients", 64.0)? as usize;
    let delay = number(args, "delay-ms", 0.0)?;
    let gate = args.get("gate").map(str::parse::<f64>).transpose()?;
    if gate.is_some() && (count == 0 || node_count == 0) {
        return Err("--gate compares, so it needs --node-count too".into());
    }
    let settings = parity::settings(args)?;
    parity::runtime()?.block_on(async {
        let (settings, _postgres) = settings;
        let world = World::build(settings).await?;
        let mut ports = world.settings.ports.clone();
        let mut good = true;
        let mut costs = Vec::new();
        for (name, binary, count) in [("node", None, node_count), ("rust", Some(&*binary), count)] {
            if count == 0 {
                continue;
            }
            let learners = count.div_ceil(ACTIVITIES);
            let database = world.clone_database(false).await?;
            let url = world.settings.postgres.url(&database);
            let mut db = PgConnection::connect(&url).await?;
            sqlx::raw_sql(AssertSqlSafe(setup(learners))).execute(&mut db).await?;
            let port = ports.next().ok_or("no port is left")?;
            let server = start(&world, binary, port, &database, delay, None).await?;
            let storm = storm(learners);
            let requests = storm.len();
            let told = Arc::new(Told::new(learners));
            let cost = send(&server, storm, told.clone(), clients).await?;
            drop(server);
            let problems = wrong(&url, learners, &told).await?;
            println!(
                "{name}: {requests} finishes of {learners} learners by {clients} clients, {} wrong ledgers\n\
                 {name}: {:.0} us of CPU each, {:.0} a second, p50 {:.1} ms, p99 {:.1} ms",
                problems.len(), cost.cpu_us, cost.per_second, cost.p50_us / 1e3, cost.p99_us / 1e3
            );
            for problem in problems.iter().take(SHOWN) {
                println!("  {problem}");
            }
            good &= problems.is_empty();
            // One XP too many must not go unnoticed.
            sqlx::raw_sql(r#"UPDATE "Avatar" SET xp = xp + 1 WHERE "studentId" = 'storm-1'"#)
                .execute(&mut db)
                .await?;
            if problems.is_empty() && wrong(&url, learners, &told).await?.len() != 1 {
                println!("the check did not notice a planted XP");
                good = false;
            }
            costs.push(cost);
            drop(db);
            world.drop_database(&database).await?;
        }
        world.close().await?;
        if let [node, rust] = &costs[..] {
            let gain = node.cpu_us / rust.cpu_us;
            println!("a finish takes Rust {gain:.1} times less CPU");
            good &= gate.is_none_or(|least| gain >= least && rust.p50_us <= node.p50_us);
        }
        Ok(good)
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn the_storm_sends_every_finish_and_some_twice() {
        let storm = storm(20);
        let first: BTreeSet<_> = storm
            .iter()
            .filter(|f| f.attempt == 0)
            .map(|f| (f.learner, f.activity))
            .collect();
        assert_eq!(first.len(), 20 * ACTIVITIES);
        assert_eq!(
            storm.len(),
            400 + 400 / RETRIED + 400_usize.div_ceil(REPLAYED)
        );
        let body: Value = serde_json::from_str(&storm[0].body()).unwrap();
        assert_eq!(body["result"]["roundsCompleted"], 1);
    }
}
