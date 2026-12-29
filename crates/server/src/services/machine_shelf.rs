//! `saveMachine` of `backend/src/services/greatWorkMachines.ts`: a machine is
//! run before it is kept, so what the shelf says it did, it did.

use std::sync::LazyLock;
use std::time::{Duration, Instant};

use brightboost_engine::RunResult;
use brightboost_engine::studio::StudioDraft;
use brightboost_shared::js::Value;
use sqlx::PgConnection;

use super::great_work::{MACHINE_TYPE, Machine, parse_draft};
use crate::db::{Date, Json, cuid};
use crate::http::reply::{Stop, refuse};
use crate::http::route::Req;
use crate::js::{self, Js, Obj};
use crate::zod::{Schema, number, object, record};

/// The game's key in a learner's records.
const GAME_KEY: &str = "great_work";
/// A longer run is given up, because the learner's place in the class is locked
/// until it ends.
const LONGEST_RUN: Duration = Duration::from_millis(750);
const CONFLICT: &str = "machine_revision_conflict";
const NOT_FOUND: &str = "machine_not_found";

/// What a learner sends to their shelf.
#[derive(Debug)]
pub struct Sent<'a> {
    pub id: &'a str,
    pub course: &'a str,
    /// The revision that was changed; `None` for a new machine.
    pub expected: Option<f64>,
    pub parent: Option<&'a str>,
    pub content: Obj,
}

/// What stands on the shelf once a save is done, and whether it is new there.
pub type Saved = (Machine, bool);

pub async fn save(req: &Req, tx: &mut PgConnection, sent: Sent<'_>) -> Result<Saved, Stop> {
    lock_shelf(req, tx, sent.course).await?;
    let Ok(draft) = parse_draft(&Js::Obj(sent.content.clone())) else {
        return refuse(422, "invalid_machine");
    };
    let student = &req.user()?.id;
    let (stored, has_parent) = find(tx, student, &sent).await?;
    let is_new = stored.is_none();
    let (revision, parent) = match stored {
        Some(stored) => {
            let current = stored.revision.as_f64().unwrap_or_default();
            if sent.parent.is_some() && sent.parent != stored.parentCreationId.as_str() {
                return refuse(409, CONFLICT);
            }
            if sent.expected != Some(current) {
                // The same design once more: the answer to its save was lost.
                let again = current == sent.expected.unwrap_or_default() + 1.0
                    && Value::from(&stored.content).deep_strict_equal(draft.value());
                return if again {
                    Ok((stored, false))
                } else {
                    refuse(409, CONFLICT)
                };
            }
            (current + 1.0, stored.parentCreationId)
        }
        None if sent.expected.is_some() || (sent.parent.is_some() && !has_parent) => {
            return refuse(404, NOT_FOUND);
        }
        None => (1.0, sent.parent.into()),
    };
    let Some(run) = run(&draft) else {
        return refuse(422, "machine_verification_failed");
    };
    let done = js::parse(&run.verified_json(&Date::now().iso())).map_err(Stop::Unexpected)?;
    let mut content = sent.content.clone();
    content.set("revision", revision);
    content.set("parentCreationId", parent);
    content.set("lastRun", done);
    let row = Row {
        content: js::stringify_string(&content),
        title: draft.title(),
        is_new,
        best: draft.personal_best_key().filter(|_| run.solved),
    };
    let machine = store(tx, student, &sent, &row).await?;
    if let Some(target) = &row.best {
        record_best(tx, student, target, &run).await?;
    }
    Ok((machine, is_new))
}

/// Puts everything that changes this learner's shelf in this class in a line,
/// and keeps them in the class until it is done.
async fn lock_shelf(req: &Req, tx: &mut PgConnection, course: &str) -> Result<(), Stop> {
    let student = req.user()?;
    let member = sqlx::query_scalar!(
        r#"SELECT id FROM "Enrollment"
           WHERE "studentId" = $1 AND "courseId" = $5 AND ($4 OR EXISTS (
             SELECT 1 FROM "User" WHERE id = $1 AND role = $2 AND "sessionVersion" = $3))
           FOR UPDATE"#,
        student.id,
        student.role.as_str(),
        student.version,
        req.session.is_settled(),
        course
    );
    match req.proven(member.fetch_optional(tx)).await? {
        Some(_) => Ok(()),
        None => refuse(403, "not_enrolled"),
    }
}

/// The learner's machine of that id, and whether the one it says it was made
/// from is on the same shelf.
async fn find(
    tx: &mut PgConnection,
    student: &str,
    sent: &Sent<'_>,
) -> Result<(Option<Machine>, bool), Stop> {
    let row = sqlx::query!(
        r#"WITH shelf AS NOT MATERIALIZED (
             SELECT id, content, "updatedAt" FROM "Creation"
             WHERE "courseId" = $3 AND "authorId" = $4 AND type = $5)
           SELECT c.content::text AS "content: Json", c."updatedAt" AS "updatedAt?: Date",
                  EXISTS (SELECT 1 FROM shelf WHERE id = $2) AS "has_parent!"
           FROM (VALUES (1)) one LEFT JOIN shelf c ON c.id = $1"#,
        sent.id,
        sent.parent,
        sent.course,
        student,
        MACHINE_TYPE
    )
    .fetch_one(tx)
    .await?;
    let machine = row.content.zip(row.updatedAt).map(|(content, at)| {
        Machine::read(sent.id.to_owned(), sent.course.to_owned(), at, &content)
    });
    Ok((machine.transpose()?, row.has_parent))
}

/// `None` when the run takes too long.
fn run(draft: &StudioDraft) -> Option<RunResult> {
    let started = Instant::now();
    let is_late = || started.elapsed() >= LONGEST_RUN;
    draft.verify(is_late).ok().filter(|_| !is_late())
}

/// What a save writes.
struct Row {
    content: String,
    title: String,
    is_new: bool,
    /// The target it reached.
    best: Option<String>,
}

/// Stores the machine. When a record may follow, the learner's account is locked
/// too: their records are shared by all their classes.
async fn store(
    tx: &mut PgConnection,
    student: &str,
    sent: &Sent<'_>,
    row: &Row,
) -> Result<Machine, Stop> {
    let now = Date::now();
    let stored = sqlx::query!(
        r#"WITH learner AS (
             SELECT id FROM "User" WHERE id = $4 AND $9 FOR NO KEY UPDATE
           ), made AS (
             INSERT INTO "Creation" (id, title, content, "authorId", "courseId", type, "createdAt",
                                     "updatedAt")
             SELECT $1, $2, $3::text::jsonb, $4, $5, $6, $7, $7 WHERE $8
             ON CONFLICT (id) DO NOTHING
             RETURNING content
           ), changed AS (
             UPDATE "Creation" SET title = $2, content = $3::text::jsonb, "updatedAt" = $7
             WHERE id = $1 AND NOT $8
             RETURNING content)
           SELECT content::text AS "content!: Json", (SELECT id FROM learner) AS learner
           FROM (SELECT * FROM made UNION ALL SELECT * FROM changed) one"#,
        sent.id,
        row.title,
        row.content,
        student,
        sent.course,
        MACHINE_TYPE,
        now as Date,
        row.is_new,
        row.best.is_some()
    )
    .fetch_optional(tx)
    .await?;
    let Some(stored) = stored else {
        // Someone else has a creation of that id.
        return refuse(409, CONFLICT);
    };
    let (id, course) = (sent.id.to_owned(), sent.course.to_owned());
    Machine::read(id, course, now, &stored.content)
}

/// The least a learner's solutions of the studio needed, over all targets and
/// for each.
static BESTS: LazyLock<Schema> = LazyLock::new(|| {
    let least = || {
        let count = || number().int().nonnegative();
        object([("cycles", count()), ("cost", count()), ("area", count())])
    };
    object([("overall", least()), ("byTarget", record(least()))])
});

/// `lowerMetrics`.
fn lower(run: &RunResult, before: Option<&Js>) -> Obj {
    let counts = [
        ("cycles", run.cycles),
        ("cost", run.cost),
        ("area", run.area),
    ];
    let least = counts.map(|(name, count)| {
        let count = f64::from(count);
        let before = before.and_then(|before| before.get(name)?.as_f64());
        (
            name,
            Js::Num(before.map_or(count, |before| before.min(count))),
        )
    });
    least.into_iter().collect()
}

/// A record that cannot be read is started again.
async fn record_best(
    tx: &mut PgConnection,
    student: &str,
    target: &str,
    run: &RunResult,
) -> Result<(), Stop> {
    let before = sqlx::query_scalar!(
        r#"SELECT meta::text AS "meta: Json" FROM "GamePersonalBest"
           WHERE "studentId" = $1 AND "gameKey" = $2"#,
        student,
        GAME_KEY
    )
    .fetch_optional(&mut *tx)
    .await?;
    let before = before
        .flatten()
        .and_then(|meta| BESTS.parse(&meta.value()).ok());
    let before = |key| before.as_ref().and_then(|bests| bests.get(key));
    let mut targets = before("byTarget")
        .and_then(Js::as_obj)
        .cloned()
        .unwrap_or_default();
    targets.set(target, lower(run, targets.get(target)));
    let mut bests = Obj::new();
    bests.set("overall", lower(run, before("overall")));
    bests.set("byTarget", targets);
    sqlx::query!(
        r#"INSERT INTO "GamePersonalBest" AS b
             (id, "studentId", "gameKey", meta, "playCount", "firstPlayedAt", "lastPlayedAt")
           VALUES ($1, $2, $3, $4::text::jsonb, 1, $5, $5)
           ON CONFLICT ("studentId", "gameKey") DO UPDATE
             SET meta = EXCLUDED.meta, "playCount" = b."playCount" + 1,
                 "lastPlayedAt" = EXCLUDED."lastPlayedAt""#,
        cuid(),
        student,
        GAME_KEY,
        js::stringify_string(&bests),
        Date::now().0
    )
    .execute(tx)
    .await?;
    Ok(())
}
