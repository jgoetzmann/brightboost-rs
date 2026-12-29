//! `backend/src/services/game.ts` and the writes of `routes/progress.ts`: what
//! finishing an activity earns, written once.

use serde::Serialize;
use sqlx::{PgConnection, PgExecutor};

use crate::auth::User;
use crate::db::{self, Date, Db, Json, cuid};
use crate::http::reply::Stop;
use crate::js::{self, Js};

/// Two activities are a level, so a level is worth two activities and a bonus.
const XP_PER_ACTIVITY: i32 = 50;
const XP_PER_LEVEL_UP: i32 = 100;
/// #628: grades 3 to 5 earn a fifth more. It is decided by enrollment, never by
/// what the request says.
const G35_XP_PER_ACTIVITY: i32 = 60;
/// Every meter of an avatar is full at 100.
const FULL: i32 = 100;
const ENERGY_PER_ACTIVITY: i32 = 5;
const HP_PER_ACTIVITY: i32 = 2;
/// A finish within half a minute is fast, within a minute rather fast.
const FAST_S: i32 = 30;
const RATHER_FAST_S: i32 = 60;

/// The level that finished activities make, the studio not counted.
pub const fn level_of(done: i32) -> i32 {
    1 + done / 2
}

/// What activities are worth when only their number is known: every one whole, for a young learner, and
/// the bonus of every level.
pub const fn worth(done: i32) -> i32 {
    done * XP_PER_ACTIVITY + (level_of(done) - 1) * XP_PER_LEVEL_UP
}

/// The most that activities can have earned, whatever class the learner was in and however well the
/// games went. An avatar has only its first 100 of each stat.
pub const fn most(done: i32) -> Award {
    Award {
        xp: done * G35_XP_PER_ACTIVITY + (level_of(done) - 1) * XP_PER_LEVEL_UP,
        speed: done * BEST_PLAY.speed,
        control: done * BEST_PLAY.control,
        focus: done * BEST_PLAY.focus,
    }
}

/// [`Award::of`] a fast play without a mistake.
const BEST_PLAY: Award = Award {
    xp: G35_XP_PER_ACTIVITY,
    speed: 3,
    control: 3,
    focus: 2,
};

#[derive(Clone, Debug, Serialize)]
pub struct Avatar {
    pub id: String,
    pub studentId: String,
    pub stage: String,
    pub archetype: Option<String>,
    pub level: i32,
    pub xp: i32,
    pub hp: i32,
    pub energy: i32,
    pub speed: i32,
    pub control: i32,
    pub focus: i32,
}

/// A `Progress` row without the game's own report, which no answer carries.
#[derive(Clone, Debug, Serialize)]
pub struct Progress {
    pub id: String,
    pub studentId: String,
    pub moduleSlug: String,
    pub lessonId: Option<String>,
    pub activityId: String,
    pub status: String,
    pub timeSpentS: i32,
    pub updatedAt: Date,
}

impl Progress {
    pub fn is_completed(&self) -> bool {
        self.status == "COMPLETED"
    }
}

/// An activity with the module it belongs to.
#[derive(Clone, Debug)]
pub struct Activity {
    pub lesson: String,
    pub slug: String,
    pub content: Option<String>,
}

/// All that deciding about a finish needs, read at once.
#[derive(Debug)]
pub struct Gate {
    pub live: bool,
    pub activity: Option<Activity>,
    pub progress: Option<Progress>,
    pub avatar: Option<Avatar>,
    /// Whether any class of the learner is one of grades 3 to 5.
    pub upper_band: bool,
}

pub async fn gate(db: &Db, user: &User, activity: &str) -> Result<Gate, sqlx::Error> {
    let row = sqlx::query!(
        r#"SELECT EXISTS (SELECT 1 FROM "User" WHERE id = $1 AND role = $2
                          AND "sessionVersion" = $3) AS "live!",
                  EXISTS (SELECT 1 FROM "Enrollment" e JOIN "Course" c ON c.id = e."courseId"
                          WHERE e."studentId" = $1 AND c."gradeBand" = 'g3_5') AS "upper_band!",
                  a."lessonId" AS "lesson?", a.content AS "content?", m.slug AS "slug?",
                  p.id AS "progress?", p."moduleSlug" AS "progress_slug?",
                  p."lessonId" AS progress_lesson, p.status::text AS "status?",
                  p."timeSpentS" AS "seconds?", p."updatedAt" AS "updated?: Date",
                  v.id AS "avatar?", v.stage::text AS "stage?", v.archetype::text,
                  v.level AS "level?", v.xp AS "xp?", v.hp AS "hp?", v.energy AS "energy?",
                  v.speed AS "speed?", v.control AS "control?", v.focus AS "focus?"
           FROM (VALUES (1)) one(row)
           LEFT JOIN ("Activity" a JOIN "Lesson" l ON l.id = a."lessonId"
                      JOIN "Unit" u ON u.id = l."unitId"
                      JOIN "Module" m ON m.id = u."moduleId") ON a.id = $4
           LEFT JOIN "Progress" p ON p."studentId" = $1 AND p."activityId" = $4
           LEFT JOIN "Avatar" v ON v."studentId" = $1"#,
        user.id,
        user.role.as_str(),
        user.version,
        activity
    )
    .fetch_one(db)
    .await?;
    let progress = (|| {
        Some(Progress {
            id: row.progress?,
            studentId: user.id.clone(),
            moduleSlug: row.progress_slug?,
            lessonId: row.progress_lesson,
            activityId: activity.to_owned(),
            status: row.status?,
            timeSpentS: row.seconds?,
            updatedAt: row.updated?,
        })
    })();
    let avatar = (|| {
        Some(Avatar {
            id: row.avatar?,
            studentId: user.id.clone(),
            stage: row.stage?,
            archetype: row.archetype,
            level: row.level?,
            xp: row.xp?,
            hp: row.hp?,
            energy: row.energy?,
            speed: row.speed?,
            control: row.control?,
            focus: row.focus?,
        })
    })();
    let activity = row.lesson.zip(row.slug).map(|(lesson, slug)| Activity {
        lesson,
        slug,
        content: row.content,
    });
    Ok(Gate {
        live: row.live,
        activity,
        progress,
        avatar,
        upper_band: row.upper_band,
    })
}

pub async fn progress_of(
    db: &Db,
    student: &str,
    activity: &str,
) -> Result<Option<Progress>, sqlx::Error> {
    sqlx::query_as!(
        Progress,
        r#"SELECT id, "studentId", "moduleSlug", "lessonId", "activityId",
                  status::text AS "status!", "timeSpentS", "updatedAt" AS "updatedAt: Date"
           FROM "Progress" WHERE "studentId" = $1 AND "activityId" = $2"#,
        student,
        activity
    )
    .fetch_optional(db)
    .await
}

pub async fn avatar_of(db: &Db, student: &str) -> Result<Option<Avatar>, sqlx::Error> {
    sqlx::query_as!(
        Avatar,
        r#"SELECT id, "studentId", stage::text AS "stage!", archetype::text, level, xp, hp, energy,
                  speed, control, focus
           FROM "Avatar" WHERE "studentId" = $1"#,
        student
    )
    .fetch_optional(db)
    .await
}

/// Makes the avatar of a learner who has none: an Explorer with the XP and the
/// level of what they have already finished, and no abilities. Of two requests
/// that find none, one makes it; the other is told `false` with the same avatar.
pub async fn make_avatar(db: &Db, student: &str) -> Result<(Avatar, bool), sqlx::Error> {
    match new_avatar(db, student).await? {
        Some(avatar) => Ok((avatar, true)),
        None => {
            let avatar = avatar_of(db, student).await?;
            Ok((avatar.ok_or(sqlx::Error::RowNotFound)?, false))
        }
    }
}

/// The avatar, or `None` if the learner has one.
pub async fn new_avatar(
    db: impl PgExecutor<'_>,
    student: &str,
) -> Result<Option<Avatar>, sqlx::Error> {
    sqlx::query_as!(
        Avatar,
        r#"INSERT INTO "Avatar" (id, "studentId", level, xp)
           SELECT $1, $2, 1 + done.n / 2, done.n * $3 + done.n / 2 * $4
           FROM (SELECT count(*)::int AS n FROM "Progress"
                 WHERE "studentId" = $2 AND status = 'COMPLETED'
                   AND "activityId" <> 'great-work') done
           ON CONFLICT ("studentId") DO NOTHING
           RETURNING id, "studentId", stage::text AS "stage!", archetype::text, level, xp, hp,
                     energy, speed, control, focus"#,
        cuid(),
        student,
        XP_PER_ACTIVITY,
        XP_PER_LEVEL_UP
    )
    .fetch_optional(db)
    .await
}

/// Gives an avatar without XP what its learner's finished activities are worth,
/// and never takes anything away. Whether it changed. The avatar must still be
/// as it was read, or a finish that came between would be overwritten.
pub async fn repair(db: &Db, avatar: &Avatar) -> Result<bool, sqlx::Error> {
    let repaired = sqlx::query!(
        r#"UPDATE "Avatar" a
           SET level = GREATEST(a.level, 1 + done.n / 2), xp = done.n * $3 + done.n / 2 * $4
           FROM (SELECT count(*)::int AS n FROM "Progress"
                 WHERE "studentId" = $1 AND status = 'COMPLETED'
                   AND "activityId" <> 'great-work') done
           WHERE a."studentId" = $1 AND a.xp = 0 AND a.level = $2 AND done.n > 0"#,
        avatar.studentId,
        avatar.level,
        XP_PER_ACTIVITY,
        XP_PER_LEVEL_UP
    )
    .execute(db)
    .await?;
    Ok(repaired.rows_affected() > 0)
}

/// What a play is worth before the learner's own avatar is known.
#[derive(Debug, PartialEq)]
pub struct Award {
    pub xp: i32,
    pub speed: i32,
    pub control: i32,
    pub focus: i32,
}

/// The numbers a play reports about itself.
#[derive(Clone, Copy, Debug, Default)]
pub struct Play {
    pub score: Option<i32>,
    pub total: Option<i32>,
    pub rounds_completed: Option<i32>,
    pub seconds: i32,
}

impl Award {
    /// `rounds` is how many the activity itself lists. The part of them that was
    /// played scales the XP, so no report lifts it past a whole activity.
    pub fn of(play: &Play, rounds: usize, upper_band: bool) -> Self {
        let most = if upper_band {
            G35_XP_PER_ACTIVITY
        } else {
            XP_PER_ACTIVITY
        };
        let rounds = i32::try_from(rounds).unwrap_or(i32::MAX);
        let xp = match play.rounds_completed {
            Some(played) if rounds > 0 => {
                let played = f64::from(played.clamp(0, rounds));
                rounded(played / f64::from(rounds) * f64::from(most)).clamp(0, most)
            }
            _ => most,
        };
        let accuracy = match (play.score, play.total) {
            (Some(score), Some(total)) if total > 0 => f64::from(score) / f64::from(total),
            _ => 0.0,
        };
        let speed = if play.seconds <= FAST_S {
            3
        } else if play.seconds <= RATHER_FAST_S {
            2
        } else {
            1
        };
        Self {
            xp,
            speed,
            control: 1 + rounded(accuracy * 2.0),
            focus: 1 + rounded(accuracy),
        }
    }
}

/// `Math.round` of a number that is small by the schema's own limits.
#[expect(clippy::cast_possible_truncation, reason = "at most 20,000")]
fn rounded(n: f64) -> i32 {
    js::round(n) as i32
}

/// The activity a finish is recorded for.
#[derive(Clone, Copy, Debug)]
pub struct Finish<'a> {
    pub student: &'a str,
    pub activity: &'a str,
    pub slug: &'a str,
    pub lesson: &'a str,
    pub seconds: i32,
    pub attempt: Option<&'a str>,
    /// What the game says about the play, as JSON.
    pub report: Option<&'a str>,
}

/// An accepted field report.
#[derive(Clone, Debug)]
pub struct Finding {
    pub band: &'static str,
    pub condition: String,
    pub report: String,
}

/// A first completion, committed with everything it earned.
#[derive(Debug)]
pub struct Reward {
    pub progress: Progress,
    /// The avatar as it was when this request had it to itself.
    pub before: Avatar,
    pub avatar: Avatar,
    pub abilities: i32,
}

/// Records a first completion and pays for it, in one transaction. `None` means
/// that the activity is already completed, and nothing was written.
///
/// Every finish takes its locks in the same order: its `Progress` row, which
/// one of many requests turns to COMPLETED, then the learner's `Avatar`, then
/// abilities. Two activities finished at once wait for each other at the avatar,
/// and the level is counted by a statement that starts after that wait, so the
/// second counts the first (#877, #878).
pub async fn reward(
    db: &Db,
    finish: &Finish<'_>,
    award: &Award,
    finding: Option<&Finding>,
) -> Result<Option<Reward>, Stop> {
    let mut is_paid = false;
    let work = db::transaction(db, async |tx| {
        let Some((progress, before)) = claim(tx, finish).await? else {
            is_paid = true;
            // Undoes what the claim may have stored for a learner without an avatar.
            return Err(Stop::Unexpected("nothing to pay".to_owned()));
        };
        let avatar = pay(tx, &before, award, &progress.id, finish.attempt).await?;
        let mut abilities = 0;
        if avatar.level > before.level
            && avatar.stage == "SPECIALIZED"
            && let Some(archetype) = &avatar.archetype
        {
            abilities = unlock(tx, &avatar.id, archetype, avatar.level).await?;
        }
        if let Some(finding) = finding {
            record_finding(tx, &progress.id, finding).await?;
        }
        Ok(Reward {
            progress,
            before,
            avatar,
            abilities,
        })
    });
    let reward = db::in_time(work).await;
    if is_paid {
        return Ok(None);
    }
    reward.map(Some)
}

/// Turns the row to COMPLETED if it was not, and then locks the avatar. The
/// lock is the outermost step of the plan, so it waits for the claim.
async fn claim(
    tx: &mut PgConnection,
    finish: &Finish<'_>,
) -> Result<Option<(Progress, Avatar)>, sqlx::Error> {
    let now = Date::now();
    let row = sqlx::query!(
        r#"WITH claim AS (
             INSERT INTO "Progress" AS p (id, "studentId", "moduleSlug", "lessonId", "activityId",
                                          status, "timeSpentS", "updatedAt", "gameSpecific")
             VALUES ($1, $2, $3, $4, $5, 'COMPLETED', $6, $7, $8::text::jsonb)
             ON CONFLICT ("studentId", "activityId") DO UPDATE
               SET status = 'COMPLETED', "timeSpentS" = p."timeSpentS" + $6, "updatedAt" = $7,
                   "gameSpecific" = COALESCE($8::text::jsonb, p."gameSpecific")
               WHERE p.status <> 'COMPLETED'
             RETURNING p.id, p."moduleSlug", p."lessonId", p."timeSpentS")
           SELECT claim.id AS "progress!", claim."moduleSlug" AS "slug!",
                  claim."lessonId" AS lesson, claim."timeSpentS" AS "seconds!",
                  a.id, a.stage::text AS "stage!", a.archetype::text, a.level, a.xp, a.hp,
                  a.energy, a.speed, a.control, a.focus
           FROM claim JOIN "Avatar" a ON a."studentId" = $2
           FOR UPDATE OF a"#,
        cuid(),
        finish.student,
        finish.slug,
        finish.lesson,
        finish.activity,
        finish.seconds,
        now as Date,
        finish.report
    )
    .fetch_optional(tx)
    .await?;
    Ok(row.map(|row| {
        let progress = Progress {
            id: row.progress,
            studentId: finish.student.to_owned(),
            moduleSlug: row.slug,
            lessonId: row.lesson,
            activityId: finish.activity.to_owned(),
            status: "COMPLETED".to_owned(),
            timeSpentS: row.seconds,
            updatedAt: now,
        };
        let avatar = Avatar {
            id: row.id,
            studentId: finish.student.to_owned(),
            stage: row.stage,
            archetype: row.archetype,
            level: row.level,
            xp: row.xp,
            hp: row.hp,
            energy: row.energy,
            speed: row.speed,
            control: row.control,
            focus: row.focus,
        };
        (progress, avatar)
    }))
}

/// Pays into the locked avatar and stores the play's receipt.
/// Level = 1 + half the activities completed; going up earns the bonus once,
/// however many levels it skips.
async fn pay(
    tx: &mut PgConnection,
    before: &Avatar,
    award: &Award,
    progress: &str,
    attempt: Option<&str>,
) -> Result<Avatar, sqlx::Error> {
    let up = |meter: i32, by: i32| meter.saturating_add(by).min(FULL);
    let mut avatar = Avatar {
        hp: up(before.hp, HP_PER_ACTIVITY),
        energy: up(before.energy, ENERGY_PER_ACTIVITY),
        speed: up(before.speed, award.speed),
        control: up(before.control, award.control),
        focus: up(before.focus, award.focus),
        ..before.clone()
    };
    let paid = sqlx::query!(
        r#"WITH receipt AS (
             INSERT INTO "ActivityFinishReceipt" ("progressId", "attemptId", "isReplay")
             SELECT $1, $2::text::uuid, false WHERE $2::text IS NOT NULL)
           UPDATE "Avatar" a
           SET xp = a.xp + $4 + CASE WHEN done.level > a.level THEN $5 ELSE 0 END,
               level = GREATEST(a.level, done.level),
               hp = $6, energy = $7, speed = $8, control = $9, focus = $10
           FROM (SELECT 1 + count(*)::int / 2 AS level FROM "Progress"
                 WHERE "studentId" = $11 AND status = 'COMPLETED'
                   AND "activityId" <> 'great-work') done
           WHERE a.id = $3
           RETURNING a.level, a.xp"#,
        progress,
        attempt,
        before.id,
        award.xp,
        XP_PER_LEVEL_UP,
        avatar.hp,
        avatar.energy,
        avatar.speed,
        avatar.control,
        avatar.focus,
        before.studentId
    )
    .fetch_one(tx)
    .await?;
    (avatar.level, avatar.xp) = (paid.level, paid.xp);
    Ok(avatar)
}

/// Grants every ability of a specialty up to a level. How many were new.
pub async fn unlock(
    tx: &mut PgConnection,
    avatar: &str,
    archetype: &str,
    level: i32,
) -> Result<i32, sqlx::Error> {
    let granted = sqlx::query!(
        r#"INSERT INTO "UnlockedAbility" (id, "avatarId", "abilityId")
           SELECT left($1, 21) || lpad(to_hex(row_number() OVER ()), 4, '0'), $2, id
           FROM "Ability" WHERE archetype = $3::text::"Archetype" AND "reqLevel" <= $4
           ON CONFLICT ("avatarId", "abilityId") DO NOTHING"#,
        cuid(),
        avatar,
        archetype,
        level
    )
    .execute(tx)
    .await?;
    Ok(i32::try_from(granted.rows_affected()).unwrap_or(i32::MAX))
}

async fn record_finding(
    tx: &mut PgConnection,
    progress: &str,
    finding: &Finding,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        r#"INSERT INTO "ReedlightFinding" ("progressId", "gradeBand", "conditionId", report)
           VALUES ($1, $2, $3, $4::text::jsonb) ON CONFLICT DO NOTHING"#,
        progress,
        finding.band,
        finding.condition,
        finding.report
    )
    .execute(tx)
    .await?;
    Ok(())
}

/// What a play of an activity that is already completed changes: its receipt,
/// and what the game or the learner reported. `None` for a play whose receipt
/// is there already: a retry changes nothing.
pub async fn replay(
    db: &Db,
    row: Progress,
    attempt: Option<&str>,
    report: Option<&str>,
    finding: Option<&Finding>,
) -> Result<(Progress, bool), sqlx::Error> {
    if attempt.is_none() && report.is_none() {
        return Ok((row, true));
    }
    let report = report.filter(|_| finding.is_none());
    let now = Date::now();
    let done = sqlx::query!(
        r#"WITH receipt AS (
             INSERT INTO "ActivityFinishReceipt" ("progressId", "attemptId", "isReplay")
             SELECT $1, $2::text::uuid, true WHERE $2::text IS NOT NULL
             ON CONFLICT DO NOTHING RETURNING 1),
           counted AS (SELECT $2::text IS NULL OR EXISTS (SELECT 1 FROM receipt) AS yes),
           finding AS (
             INSERT INTO "ReedlightFinding" ("progressId", "gradeBand", "conditionId", report)
             SELECT $1, $3, $4, $5::text::jsonb FROM counted WHERE yes AND $3::text IS NOT NULL
             ON CONFLICT DO NOTHING),
           reported AS (
             UPDATE "Progress" SET "gameSpecific" = $6::text::jsonb, "updatedAt" = $7
             FROM counted WHERE id = $1 AND yes AND $6::text IS NOT NULL
             RETURNING status::text, "timeSpentS")
           SELECT yes AS "counted!", reported.status AS "status?",
                  reported."timeSpentS" AS "seconds?"
           FROM counted LEFT JOIN reported ON true"#,
        row.id,
        attempt,
        finding.map(|f| f.band),
        finding.map(|f| f.condition.as_str()),
        finding.map(|f| f.report.as_str()),
        report,
        now as Date
    )
    .fetch_one(db)
    .await?;
    let row = match (done.status, done.seconds) {
        (Some(status), Some(timeSpentS)) => Progress {
            status,
            timeSpentS,
            updatedAt: now,
            ..row
        },
        _ => row,
    };
    Ok((row, done.counted))
}

/// Finishes the studio with a machine that is saved. It earns no XP, and a
/// second finish is a replay. The flag says which.
pub async fn finish_studio(db: &Db, finish: &Finish<'_>) -> Result<(Progress, bool), sqlx::Error> {
    let first = sqlx::query_as!(
        Progress,
        r#"WITH claim AS (
             INSERT INTO "Progress" AS p (id, "studentId", "moduleSlug", "lessonId", "activityId",
                                          status, "timeSpentS", "updatedAt")
             VALUES ($1, $2, $3, $4, $5, 'COMPLETED', $6, $7)
             ON CONFLICT ("studentId", "activityId") DO UPDATE
               SET status = 'COMPLETED', "timeSpentS" = p."timeSpentS" + $6, "updatedAt" = $7
               WHERE p.status = 'IN_PROGRESS'
             RETURNING *),
           receipt AS (
             INSERT INTO "ActivityFinishReceipt" ("progressId", "attemptId", "isReplay")
             SELECT id, $8::text::uuid, false FROM claim WHERE $8::text IS NOT NULL
             ON CONFLICT DO NOTHING)
           SELECT id AS "id!", "studentId" AS "studentId!", "moduleSlug" AS "moduleSlug!",
                  "lessonId", "activityId" AS "activityId!", status::text AS "status!",
                  "timeSpentS" AS "timeSpentS!", "updatedAt" AS "updatedAt!: Date"
           FROM claim"#,
        cuid(),
        finish.student,
        finish.slug,
        finish.lesson,
        finish.activity,
        finish.seconds,
        Date::now() as Date,
        finish.attempt
    )
    .fetch_optional(db)
    .await?;
    if let Some(row) = first {
        return Ok((row, false));
    }
    let row = sqlx::query_as!(
        Progress,
        r#"WITH receipt AS (
             INSERT INTO "ActivityFinishReceipt" ("progressId", "attemptId", "isReplay")
             SELECT id, $3::text::uuid, true FROM "Progress"
             WHERE "studentId" = $1 AND "activityId" = $2 AND $3::text IS NOT NULL
             ON CONFLICT DO NOTHING)
           SELECT id, "studentId", "moduleSlug", "lessonId", "activityId",
                  status::text AS "status!", "timeSpentS", "updatedAt" AS "updatedAt: Date"
           FROM "Progress" WHERE "studentId" = $1 AND "activityId" = $2"#,
        finish.student,
        finish.activity,
        finish.attempt
    )
    .fetch_one(db)
    .await?;
    Ok((row, true))
}

/// Adds time to an activity. It never completes one, and never undoes that.
pub async fn checkpoint(db: &Db, finish: &Finish<'_>) -> Result<Progress, sqlx::Error> {
    sqlx::query_as!(
        Progress,
        r#"INSERT INTO "Progress" AS p (id, "studentId", "moduleSlug", "lessonId", "activityId",
                                        status, "timeSpentS", "updatedAt")
           VALUES ($1, $2, $3, $4, $5, 'IN_PROGRESS', $6, $7)
           ON CONFLICT ("studentId", "activityId") DO UPDATE
             SET "timeSpentS" = p."timeSpentS" + $6, "updatedAt" = $7
           RETURNING id, "studentId", "moduleSlug", "lessonId", "activityId",
                     status::text AS "status!", "timeSpentS", "updatedAt" AS "updatedAt: Date""#,
        cuid(),
        finish.student,
        finish.slug,
        finish.lesson,
        finish.activity,
        finish.seconds,
        Date::now() as Date
    )
    .fetch_one(db)
    .await
}

#[derive(Clone, Debug, Serialize)]
pub struct Best {
    pub id: String,
    pub studentId: String,
    pub gameKey: String,
    pub bestScore: i32,
    pub lastScore: i32,
    pub bestStreak: i32,
    pub bestRoundsCompleted: i32,
    pub playCount: i32,
    pub firstPlayedAt: Date,
    pub lastPlayedAt: Date,
    pub meta: Option<Json>,
}

pub async fn bests(db: &Db, student: &str) -> Result<Vec<Best>, sqlx::Error> {
    sqlx::query_as!(
        Best,
        r#"SELECT id, "studentId", "gameKey", "bestScore", "lastScore", "bestStreak",
                  "bestRoundsCompleted", "playCount", "firstPlayedAt" AS "firstPlayedAt: Date",
                  "lastPlayedAt" AS "lastPlayedAt: Date", meta::text AS "meta: Json"
           FROM "GamePersonalBest" WHERE "studentId" = $1 ORDER BY "lastPlayedAt" DESC"#,
        student
    )
    .fetch_all(db)
    .await
}

pub async fn best(db: &Db, student: &str, game: &str) -> Result<Option<Best>, sqlx::Error> {
    sqlx::query_as!(
        Best,
        r#"SELECT id, "studentId", "gameKey", "bestScore", "lastScore", "bestStreak",
                  "bestRoundsCompleted", "playCount", "firstPlayedAt" AS "firstPlayedAt: Date",
                  "lastPlayedAt" AS "lastPlayedAt: Date", meta::text AS "meta: Json"
           FROM "GamePersonalBest" WHERE "studentId" = $1 AND "gameKey" = $2"#,
        student,
        game
    )
    .fetch_optional(db)
    .await
}

/// What a play means for the learner's record in its game.
#[derive(Debug, Default)]
pub struct Record {
    pub best: Option<Best>,
    pub high_score: bool,
    pub best_streak: bool,
}

/// How often a record is tried. The second try finds the row that a first play
/// at the same moment made before the first try could.
const RECORD_TRIES: u32 = 2;

/// Writes a play into the learner's record. A record is not a reward: every play
/// moves it (#640), and a failure is told in the log and never fails the finish.
/// One that waits too long is undone, like any transaction.
pub async fn record(
    db: &Db,
    student: &str,
    game: &str,
    score: i32,
    streak: i32,
    rounds: i32,
) -> Record {
    for _ in 0..RECORD_TRIES {
        let work = db::transaction(db, async |tx| {
            Ok(try_record(tx, student, game, [score, streak, rounds]).await?)
        });
        match db::in_time(work).await {
            Ok(Some(record)) => return record,
            Ok(None) => {}
            Err(error) => {
                eprintln!("[complete-activity] the personal best was not stored: {error:?}");
                break;
            }
        }
    }
    Record::default()
}

/// Each best only ever rises: `old` holds the row's lock while the new values
/// are compared with it, so two plays at once cannot lower one (#809).
async fn try_record(
    tx: &mut PgConnection,
    student: &str,
    game: &str,
    [score, streak, rounds]: [i32; 3],
) -> Result<Option<Record>, sqlx::Error> {
    let id = cuid();
    let now = Date::now();
    let row = sqlx::query!(
        r#"WITH old AS (
             SELECT id, "bestScore", "bestStreak" FROM "GamePersonalBest"
             WHERE "studentId" = $2 AND "gameKey" = $3 FOR UPDATE),
           moved AS (
             UPDATE "GamePersonalBest" b
             SET "bestScore" = GREATEST(b."bestScore", $4),
                 "bestStreak" = GREATEST(b."bestStreak", $5),
                 "bestRoundsCompleted" = GREATEST(b."bestRoundsCompleted", $6),
                 "lastScore" = $4, "playCount" = b."playCount" + 1, "lastPlayedAt" = $7
             FROM old WHERE b.id = old.id
             RETURNING b.*, old."bestScore" < $4 AS high, old."bestStreak" < $5 AS longer),
           made AS (
             INSERT INTO "GamePersonalBest" (id, "studentId", "gameKey", "bestScore", "lastScore",
                                             "bestStreak", "bestRoundsCompleted", "playCount",
                                             "firstPlayedAt", "lastPlayedAt")
             SELECT $1, $2, $3, $4, $4, $5, $6, 1, $7, $7 WHERE NOT EXISTS (SELECT 1 FROM old)
             ON CONFLICT DO NOTHING
             RETURNING *, true AS high, $5 > 0 AS longer),
           one AS (SELECT * FROM moved UNION ALL SELECT * FROM made)
           SELECT id AS "id!", "bestScore" AS "best_score!", "bestStreak" AS "best_streak!",
                  "bestRoundsCompleted" AS "best_rounds!", "playCount" AS "plays!",
                  "firstPlayedAt" AS "first!: Date", meta::text AS "meta: Json",
                  high AS "high!", longer AS "longer!"
           FROM one"#,
        id,
        student,
        game,
        score,
        streak,
        rounds,
        now as Date
    )
    .fetch_optional(tx)
    .await?;
    Ok(row.map(|row| Record {
        best: Some(Best {
            id: row.id,
            studentId: student.to_owned(),
            gameKey: game.to_owned(),
            bestScore: row.best_score,
            lastScore: score,
            bestStreak: row.best_streak,
            bestRoundsCompleted: row.best_rounds,
            playCount: row.plays,
            firstPlayedAt: row.first,
            lastPlayedAt: now,
            meta: row.meta,
        }),
        high_score: row.high,
        best_streak: row.longer,
    }))
}

/// The saved machine that finishes the studio: this learner's own, in a class
/// they are in.
pub async fn saved_machine(
    db: &Db,
    student: &str,
    id: &str,
) -> Result<Option<(String, Date, Json)>, sqlx::Error> {
    let row = sqlx::query!(
        r#"SELECT c."courseId", c."updatedAt" AS "updatedAt: Date", c.content::text AS "content!: Json"
           FROM "Creation" c WHERE c.id = $1 AND c."authorId" = $2 AND c.type = $3
             AND EXISTS (SELECT 1 FROM "Enrollment" e
                         WHERE e."courseId" = c."courseId" AND e."studentId" = $2)"#,
        id,
        student,
        super::great_work::MACHINE_TYPE
    )
    .fetch_optional(db)
    .await?;
    Ok(row.map(|row| (row.courseId, row.updatedAt, row.content)))
}

/// An integer of a parsed body. The schemas keep all of them in range.
#[expect(clippy::cast_possible_truncation, reason = "bounded by its schema")]
pub fn int(value: Option<&Js>) -> Option<i32> {
    value.and_then(Js::as_f64).map(|n| n as i32)
}

#[cfg(test)]
mod tests {
    use super::{Award, BEST_PLAY, Play};

    fn award(score: Option<i32>, rounds: Option<i32>, seconds: i32, upper: bool) -> Award {
        let play = Play {
            score,
            total: Some(4),
            rounds_completed: rounds,
            seconds,
        };
        Award::of(&play, 3, upper)
    }

    #[test]
    fn a_play_is_worth_what_node_gives() {
        let of = |xp, speed, control, focus| Award {
            xp,
            speed,
            control,
            focus,
        };
        assert_eq!(award(Some(4), None, 0, false), of(50, 3, 3, 2));
        assert_eq!(award(Some(1), Some(1), 31, false), of(17, 2, 2, 1));
        assert_eq!(award(None, Some(2), 61, true), of(40, 1, 1, 1));
        assert_eq!(award(Some(0), Some(0), 60, true), of(0, 2, 1, 1));
    }

    #[test]
    fn nothing_beats_the_best_play() {
        assert_eq!(award(Some(4), Some(3), 0, true), BEST_PLAY);
    }

    #[test]
    fn no_report_lifts_an_award_past_a_whole_activity() {
        assert_eq!(award(None, Some(1000), 0, true).xp, 60);
    }
}
