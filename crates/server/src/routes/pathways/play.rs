//! Where a learner stands: XP, level, streak, the goals of the day, challenges,
//! the glossary and the welcome tour. A learner's rows appear when they are
//! first looked at.

use std::future::ready;
use std::sync::LazyLock;

use serde::Serialize;
use sqlx::types::time::{PrimitiveDateTime, Time};

use super::learner::{PATIENCE, degrade, in_time};
use super::nobody;
use crate::db::{Date, Json, cuid};
use crate::http::reply::{Answer, Reply, Stop, Typed, refuse};
use crate::http::route::Req;
use crate::js::{self, Js};
use crate::routes::schemas::parsed;
use crate::services::ctf_challenges::{Challenge, challenge};
use crate::services::gamification::{Shown, Tier, Way, level, tier, way};
use crate::services::pathways_access::Scope;
use crate::services::player::{
    Activity, Earned, Goal, SOLVE, about, play, player_of, player_row, targets,
};
use crate::zod::{Schema, boolean, enumeration, object, string};

/// The learner's page shows this many of the latest badges.
const RECENT_BADGES: i64 = 6;
/// How often a row is looked for again that appeared while it was being made.
const ATTEMPTS: u32 = 5;
const FLAG_MAX: usize = 500;
/// Every challenge has three hints.
const HINTS: i32 = 3;
/// Two sentences about oneself.
const MISSION_MAX: usize = 280;
const AVATAR_MAX: usize = 32;
const TERM_MAX: usize = 64;
/// The badges for terms looked up, each at exactly that many.
const TERM_BADGES: [(i64, &str); 3] = [
    (25, "word_collector"),
    (50, "vocab_builder"),
    (100, "cyber_linguist"),
];
/// More terms than a page sends at the same moment.
const TERMS_AT_ONCE: i64 = 10;

static SUBMISSION: LazyLock<Schema> = LazyLock::new(|| {
    object([
        ("submittedFlag", string().min(1).max(FLAG_MAX)),
        ("teamId", string().optional()),
    ])
});
static TOUR: LazyLock<Schema> = LazyLock::new(|| {
    object([
        ("avatarChosen", boolean().optional()),
        ("skillsTourViewed", boolean().optional()),
        ("skillsTourSkipped", boolean().optional()),
        ("missionStatement", string().max(MISSION_MAX).optional()),
        (
            "dailyGoalLevel",
            enumeration(&["light", "medium", "heavy"]).optional(),
        ),
        ("avatarSlug", string().min(1).max(AVATAR_MAX).optional()),
        ("toolboxIntroSeen", boolean().optional()),
        ("completed", boolean().optional()),
    ])
});
static TERM: LazyLock<Schema> =
    LazyLock::new(|| object([("termSlug", string().min(1).max(TERM_MAX))]));

/// Runs a statement that makes a row where there is none, for a page that goes
/// out without it if that fails or takes too long. No row at all means that the
/// session has ended, or that somebody else made it just now.
async fn made<T, F>(req: &Req, what: &str, statement: impl Fn() -> F) -> Result<Option<T>, Stop>
where
    F: Future<Output = Result<Option<T>, sqlx::Error>>,
{
    for _ in 0..ATTEMPTS {
        match in_time(what, statement()).await {
            None => return Ok(None),
            Some(Some(row)) => {
                req.session.settle();
                return Ok(Some(row));
            }
            Some(None) => req.beside_session(ready(())).await?,
        }
    }
    Ok(None)
}

/// The same for work whose failure is logged here.
fn tolerate<T>(what: &str, done: Result<T, Stop>) -> Option<T> {
    let told = done.map_err(|stop| match stop {
        Stop::Unexpected(cause) => cause,
        Stop::Reply(reply) => format!("answered {}", reply.status),
    });
    degrade(what, told)
}

struct Standing {
    totalXp: i32,
    currentLevel: i32,
    currentStreak: i32,
    longestStreak: i32,
    freezes: i32,
    lastActiveDate: Option<Date>,
    badges: i64,
    recent: Vec<Shown>,
}

async fn standing(req: &Req, what: &str, badges: i64) -> Result<Option<Standing>, Stop> {
    let user = req.user()?;
    let read = || async {
        let rows = sqlx::query!(
            r#"WITH me AS MATERIALIZED (
                 SELECT id FROM "User"
                 WHERE id = $1 AND ($4 OR (role = $2 AND "sessionVersion" = $3))
               ), made AS (
                 INSERT INTO "PathwayGamification" ("userId", "updatedAt")
                 SELECT id, $5 FROM me
                 WHERE NOT EXISTS (SELECT 1 FROM "PathwayGamification" WHERE "userId" = me.id)
                 ON CONFLICT DO NOTHING
                 RETURNING *
               )
               SELECT g."totalXp" AS "totalXp!", g."currentLevel" AS "currentLevel!",
                      g."currentStreak" AS "currentStreak!", g."longestStreak" AS "longestStreak!",
                      g."streakFreezesAvailable" AS "freezes!",
                      g."lastActiveDate" AS "lastActiveDate: Date",
                      (SELECT count(*) FROM "PathwayBadge"
                       WHERE "userId" = me.id AND $6 > 0) AS "badges!",
                      b.slug AS "slug?", b."earnedAt" AS "earnedAt?: Date"
               FROM me
               JOIN (SELECT * FROM "PathwayGamification" WHERE "userId" = $1
                     UNION ALL SELECT * FROM made) g ON true
               LEFT JOIN LATERAL (
                 SELECT *, row_number() OVER () AS n
                 FROM (SELECT slug, "earnedAt" FROM "PathwayBadge" WHERE "userId" = me.id
                       ORDER BY "PathwayBadge"."earnedAt" DESC, id DESC LIMIT $6) latest) b ON true
               ORDER BY b.n"#,
            user.id,
            user.role.as_str(),
            user.version,
            req.session.is_settled(),
            Date::now().0,
            badges
        )
        .fetch_all(&req.app.db)
        .await?;
        let first = rows.first().map(|row| Standing {
            totalXp: row.totalXp,
            currentLevel: row.currentLevel,
            currentStreak: row.currentStreak,
            longestStreak: row.longestStreak,
            freezes: row.freezes,
            lastActiveDate: row.lastActiveDate,
            badges: row.badges,
            recent: Vec::new(),
        });
        Ok(first.map(|mut standing| {
            let badges = rows.into_iter();
            standing.recent = badges
                .filter_map(|row| Some(Shown::new(row.slug?, row.earnedAt?)))
                .collect();
            standing
        }))
    };
    made(req, what, read).await
}

pub async fn me(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "GamificationState"))]
    struct Me {
        totalXp: i32,
        currentLevel: i32,
        levelTier: Tier,
        xpProgress: Way,
        currentStreak: i32,
        longestStreak: i32,
        streakFreezesAvailable: i32,
        lastActiveDate: Option<Date>,
        badgesEarned: i64,
        recentBadges: Vec<Shown>,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        #[cfg_attr(test, ts(type = "true", optional))]
        degraded: bool,
    }
    let found = standing(&req, "gamification/me", RECENT_BADGES).await?;
    let degraded = found.is_none();
    let now = found.unwrap_or_else(newcomer);
    Ok(Reply::ok(&Me {
        totalXp: now.totalXp,
        currentLevel: now.currentLevel,
        levelTier: tier(now.currentLevel),
        xpProgress: way(now.totalXp.into(), now.currentLevel),
        currentStreak: now.currentStreak,
        longestStreak: now.longestStreak,
        streakFreezesAvailable: now.freezes,
        lastActiveDate: now.lastActiveDate,
        badgesEarned: now.badges,
        recentBadges: now.recent,
        degraded,
    }))
}

/// What a page shows without the database.
fn newcomer() -> Standing {
    Standing {
        totalXp: 0,
        currentLevel: 1,
        currentStreak: 0,
        longestStreak: 0,
        freezes: 1,
        lastActiveDate: None,
        badges: 0,
        recent: Vec::new(),
    }
}

pub async fn my_level(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "OwnLevel"))]
    struct Mine {
        currentLevel: i32,
        tier: Tier,
        totalXp: i32,
        xpProgress: Way,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        #[cfg_attr(test, ts(type = "true", optional))]
        degraded: bool,
    }
    let found = standing(&req, "gamification/me/level", 0).await?;
    let degraded = found.is_none();
    let now = found.unwrap_or_else(newcomer);
    Ok(Reply::ok(&Mine {
        currentLevel: now.currentLevel,
        tier: tier(now.currentLevel),
        totalXp: now.totalXp,
        xpProgress: way(now.totalXp.into(), now.currentLevel),
        degraded,
    }))
}

pub async fn daily_goals(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "DailyGoals"))]
    struct Today {
        id: String,
        userId: String,
        date: Date,
        goals: Json,
        allComplete: bool,
        bonusAwarded: bool,
        createdAt: Date,
        updatedAt: Date,
    }
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "DailyGoalsWithoutDatabase"))]
    struct Fallback {
        id: &'static str,
        date: String,
        goals: Js,
        allComplete: bool,
        bonusAwarded: bool,
        degraded: bool,
    }
    /// Node made its fallback when it started, and so its date.
    static STARTED: LazyLock<Date> = LazyLock::new(Date::now);
    const DATE: usize = "2026-01-01".len();
    let user = req.user()?;
    let list = |level| js::stringify_string(&targets(level));
    let (light, medium, heavy) = (list(Some("light")), list(None), list(Some("heavy")));
    let read = || async {
        let now = Date::now().0;
        let row = sqlx::query!(
            r#"WITH me AS MATERIALIZED (
                 SELECT id FROM "User"
                 WHERE id = $1 AND ($4 OR (role = $2 AND "sessionVersion" = $3))
               ), made AS (
                 INSERT INTO "PathwayDailyGoal" (id, "userId", date, goals, "createdAt", "updatedAt")
                 SELECT $5, id, $6,
                        CASE (SELECT "dailyGoalLevel" FROM "PathwayOnboarding" WHERE "userId" = me.id)
                          WHEN 'light' THEN $8::text::jsonb WHEN 'heavy' THEN $9::text::jsonb
                          ELSE $10::text::jsonb END, $7, $7
                 FROM me
                 WHERE NOT EXISTS (
                   SELECT 1 FROM "PathwayDailyGoal" WHERE "userId" = me.id AND date = $6)
                 ON CONFLICT DO NOTHING
                 RETURNING *
               )
               SELECT d.id AS "id!", d."userId" AS "userId!", d.date AS "date!",
                      d.goals::text AS "goals!: Json", d."allComplete" AS "allComplete!",
                      d."bonusAwarded" AS "bonusAwarded!", d."createdAt" AS "createdAt!: Date",
                      d."updatedAt" AS "updatedAt!: Date"
               FROM me JOIN (
                 SELECT * FROM "PathwayDailyGoal" WHERE "userId" = $1 AND date = $6
                 UNION ALL SELECT * FROM made) d ON true"#,
            user.id,
            user.role.as_str(),
            user.version,
            req.session.is_settled(),
            cuid(),
            now.date(),
            now,
            light,
            heavy,
            medium
        )
        .fetch_optional(&req.app.db)
        .await?;
        Ok(row.map(|row| Today {
            id: row.id,
            userId: row.userId,
            date: Date(PrimitiveDateTime::new(row.date, Time::MIDNIGHT)),
            goals: row.goals,
            allComplete: row.allComplete,
            bonusAwarded: row.bonusAwarded,
            createdAt: row.createdAt,
            updatedAt: row.updatedAt,
        }))
    };
    Ok(
        match made(&req, "gamification/me/daily-goals", read).await? {
            Some(today) => Reply::ok(&today).first_of(),
            None => Reply::ok(&Fallback {
                id: "ephemeral",
                date: STARTED.iso().chars().take(DATE).collect(),
                goals: targets(None),
                allComplete: false,
                bonusAwarded: false,
                degraded: true,
            })
            .second_of(),
        },
    )
}

/// The learner is here. If that takes too long, the answer goes out without it
/// and the work goes on, as it does in Node.
pub async fn be_active(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "StreakWithoutDatabase"))]
    struct Fallback {
        streak: i32,
        longestStreak: i32,
        freezeUsed: bool,
        degraded: bool,
    }
    const WHAT: &str = "gamification/me/activity";
    let user = req.user()?.clone();
    let (app, session) = (req.app.clone(), req.session.clone());
    let work = tokio::spawn(async move {
        let now = Date::now();
        let settled = session.is_settled();
        let read =
            player_row!("", "", "", user, settled, now.0.date(), None).fetch_optional(&app.db);
        let Some(mut row) = read.await? else {
            return nobody();
        };
        session.settle();
        let player = player_of!(row, user, now, None);
        play(&app.db, player, |player| player.be_active()).await
    });
    let done = degrade(WHAT, tokio::time::timeout(PATIENCE, work).await);
    let done = done.and_then(|done| degrade(WHAT, done));
    let seen: Option<Activity> = done.and_then(|done| tolerate(WHAT, done));
    Ok(match seen {
        Some(seen) => Reply::ok(&seen).first_of(),
        None => Reply::ok(&Fallback {
            streak: 0,
            longestStreak: 0,
            freezeUsed: false,
            degraded: true,
        })
        .second_of(),
    })
}

fn is_the_flag(submitted: &str, challenge: &Challenge) -> bool {
    js::trim(submitted).to_lowercase() == js::trim(&challenge.flag).to_lowercase()
}

/// Every attempt is stored. The first right one earns.
pub async fn submit(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "FlagChecked"))]
    struct Told {
        correct: bool,
        message: &'static str,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        #[cfg_attr(test, ts(type = "true", optional))]
        alreadySolved: bool,
    }
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "LevelAward"))]
    struct Level {
        leveledUp: bool,
        newLevel: i32,
        tier: Tier,
    }
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "FlagRewards"))]
    struct Gamification {
        award: Level,
        badges: Vec<Earned>,
        moduleCompleted: bool,
    }
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "FlagCaptured"))]
    struct Captured {
        correct: bool,
        message: &'static str,
        xpAwarded: i32,
        hintsUsed: i32,
        totalAttempts: i32,
        gamification: Gamification,
    }
    let body = parsed(&SUBMISSION, &req.body)?;
    let text = |key| body.get(key).and_then(Js::as_str);
    let (flag, team) = (text("submittedFlag").unwrap_or_default(), text("teamId"));
    let slug = req.params.get("slug");
    let Some(challenge) = challenge(slug) else {
        return refuse(404, "Challenge not found");
    };
    let (user, db, now) = (req.user()?, &req.app.db, Date::now());
    if !is_the_flag(flag, challenge) {
        let stored = sqlx::query_scalar!(
            r#"INSERT INTO "PathwayCtfAttempt"
                 (id, "userId", "challengeSlug", "submittedFlag", "teamId", "submittedAt")
               SELECT $5, id, $6, $7, $8, $9 FROM "User"
               WHERE id = $1 AND ($4 OR (role = $2 AND "sessionVersion" = $3))
               RETURNING 1 AS "one!""#,
            user.id,
            user.role.as_str(),
            user.version,
            req.session.is_settled(),
            cuid(),
            slug,
            flag,
            team,
            now.0
        );
        return match req.proven(stored.fetch_optional(db)).await? {
            Some(_) => Ok(Reply::ok(&Told {
                correct: false,
                message: "Not quite — try again.",
                alreadySolved: false,
            })
            .first_of()),
            None => nobody(),
        };
    }
    let once = Some((SOLVE, slug));
    let stored = player_row!(
        r#", attempt AS (
             INSERT INTO "PathwayCtfAttempt"
               (id, "userId", "challengeSlug", "submittedFlag", "isCorrect", "teamId", "submittedAt")
             SELECT $8, id, $7, $9, true, $10, $11 FROM me
           ), before AS MATERIALIZED (
             SELECT count(*)::int + 1 AS attempts, GREATEST(max("hintsUsed"), 0) AS hints,
                    EXISTS (SELECT 1 FROM "PathwayCtfSolve"
                            WHERE "userId" = $1 AND "challengeSlug" = $7) AS solved
             FROM "PathwayCtfAttempt" WHERE "userId" = $1 AND "challengeSlug" = $7
           ), solve AS (
             INSERT INTO "PathwayCtfSolve"
               (id, "userId", "challengeSlug", category, difficulty, "solvedAt", "hintsUsed",
                "totalAttempts", "teamId")
             SELECT $12, me.id, $7, $13, $14, $11, before.hints, before.attempts, $10
             FROM me, before WHERE NOT before.solved
             ON CONFLICT DO NOTHING
             RETURNING 1
           )"#,
        r#"before.attempts AS "attempts!", before.hints AS "hints!", before.solved AS "solved!",
           EXISTS (SELECT 1 FROM solve) AS "first!","#,
        "JOIN before ON true",
        user,
        req.session.is_settled(),
        now.0.date(),
        once,
        cuid(),
        flag,
        team,
        now.0,
        cuid(),
        challenge.category,
        challenge.difficulty
    );
    let Some(mut row) = req.proven(stored.fetch_optional(db)).await? else {
        return nobody();
    };
    let mut player = player_of!(row, user, now, once);
    // Not first, although it found no solve: the same learner was faster in another request. This one
    // hears what it would a moment later (`port/differences.md`).
    if row.solved || !row.first {
        play(db, player, |player| player.be_active()).await?;
        return Ok(Reply::ok(&Told {
            correct: true,
            message: "You've already solved this. Nice replay!",
            alreadySolved: true,
        })
        .first_of());
    }
    player.solves.push(challenge.category.clone());
    let (attempts, hints) = (row.attempts, row.hints);
    let gamification = play(db, player, |player| {
        let act = about([
            ("category", challenge.category.as_str().into()),
            ("difficulty", challenge.difficulty.as_str().into()),
            ("hintsUsed", hints.into()),
            ("totalAttempts", attempts.into()),
        ]);
        let award = player.award(challenge.xpReward, SOLVE, slug, act)?;
        player.advance(Goal::Lab, 1)?;
        player.be_active()?;
        let mut badges = Vec::new();
        for slug in deserved(&player.solves, &challenge.category) {
            badges.extend(player.earn(&slug, Js::Null)?);
        }
        Ok(Gamification {
            award: Level {
                leveledUp: award.leveledUp,
                newLevel: award.newLevel,
                tier: award.tier,
            },
            badges,
            moduleCompleted: false,
        })
    })
    .await?;
    Ok(Reply::ok(&Captured {
        correct: true,
        message: "Flag captured!",
        xpAwarded: challenge.xpReward,
        hintsUsed: hints,
        totalAttempts: attempts,
        gamification,
    })
    .second_of())
}

/// The badges for many challenges, by the categories of all that are solved.
fn deserved(solves: &[String], category: &str) -> Vec<String> {
    const HUNTER: usize = 5;
    const LEGEND: usize = 15;
    /// Every category has at least as many.
    const MASTER: usize = 6;
    const CATEGORIES: usize = 4;
    let mut badges = Vec::new();
    let mut give = |due: bool, slug: &str| {
        if due {
            badges.push(slug.to_owned());
        }
    };
    give(solves.len() == 1, "first_flag");
    give(solves.len() >= HUNTER, "flag_hunter");
    give(solves.len() >= LEGEND, "flag_legend");
    let here = solves.iter().filter(|solved| *solved == category).count();
    give(here >= MASTER, &format!("{category}_master"));
    let mut categories: Vec<_> = solves.iter().collect();
    categories.sort_unstable();
    categories.dedup();
    give(categories.len() >= CATEGORIES, "cyber_generalist");
    badges
}

/// The next hint. That it was taken is an attempt of its own.
pub async fn hint(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "ChallengeHint"))]
    struct Given<'a> {
        hint: Option<&'a str>,
        hintsUsed: i32,
        hintsRemaining: i32,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        #[cfg_attr(test, ts(type = "true", optional))]
        hintsExhausted: bool,
    }
    let slug = req.params.get("slug");
    let Some(challenge) = challenge(slug) else {
        return refuse(404, "Challenge not found");
    };
    let user = req.user()?;
    let used = sqlx::query_scalar!(
        r#"WITH me AS MATERIALIZED (
             SELECT id FROM "User" WHERE id = $1 AND ($4 OR (role = $2 AND "sessionVersion" = $3))
           ), before AS MATERIALIZED (
             SELECT COALESCE(max("hintsUsed"), 0) AS hints FROM "PathwayCtfAttempt"
             WHERE "userId" = $1 AND "challengeSlug" = $5
           ), taken AS (
             INSERT INTO "PathwayCtfAttempt"
               (id, "userId", "challengeSlug", "submittedFlag", "hintsUsed", "submittedAt")
             SELECT $6, me.id, $5, '', before.hints + 1, $7 FROM me, before WHERE before.hints < $8
           )
           SELECT before.hints AS "hints!" FROM me, before"#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled(),
        slug,
        cuid(),
        Date::now().0,
        HINTS
    );
    let Some(used) = req.proven(used.fetch_optional(&req.app.db)).await? else {
        return nobody();
    };
    let hint = usize::try_from(used)
        .ok()
        .and_then(|used| challenge.hints.get(used));
    let hintsUsed = used.saturating_add(1).min(HINTS);
    Ok(Reply::ok(&Given {
        hint: hint.map(String::as_str),
        hintsUsed,
        hintsRemaining: HINTS - hintsUsed,
        hintsExhausted: used >= HINTS,
    }))
}

pub async fn make_team(_: Req) -> Answer {
    refuse(
        501,
        "Team mode is launching in the next update. Solo play is fully supported.",
    )
}

pub async fn join_team(_: Req) -> Answer {
    refuse(501, "Team mode is launching in the next update.")
}

/// Counts a term the first time a learner opens it. A failure must not break
/// the page the term stands on.
pub async fn view_term(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "TermViewed"))]
    #[serde(untagged)]
    enum Viewed {
        Before {
            alreadyViewed: bool,
        },
        Now {
            alreadyViewed: bool,
            totalViewed: i64,
            badgeAwarded: Option<Earned>,
        },
        Lost {
            alreadyViewed: bool,
            degraded: bool,
        },
    }
    const LOST: Viewed = Viewed::Lost {
        alreadyViewed: false,
        degraded: true,
    };
    let body = parsed(&TERM, &req.body)?;
    let term = body
        .get("termSlug")
        .and_then(Js::as_str)
        .unwrap_or_default();
    let user = req.user()?;
    let (db, now) = (&req.app.db, Date::now());
    let view = async {
        let stored = sqlx::query!(
            r#"WITH me AS MATERIALIZED (
                 SELECT id FROM "User" WHERE id = $1 AND ($4 OR (role = $2 AND "sessionVersion" = $3))
               ), before AS MATERIALIZED (
                 SELECT 1 FROM "PathwayGlossaryView" WHERE "userId" = $1 AND "termSlug" = $6
               ), stored AS (
                 INSERT INTO "PathwayGlossaryView" (id, "userId", "termSlug", "viewedAt")
                 SELECT $5, id, $6, $7 FROM me WHERE NOT EXISTS (SELECT 1 FROM before)
                 ON CONFLICT DO NOTHING
                 RETURNING 1
               )
               SELECT EXISTS (SELECT 1 FROM before) AS "already!",
                      EXISTS (SELECT 1 FROM stored) AS "stored!",
                      (SELECT count(*) FROM "PathwayGlossaryView" WHERE "userId" = me.id) AS "others!"
               FROM me"#,
            user.id,
            user.role.as_str(),
            user.version,
            req.session.is_settled(),
            cuid(),
            term,
            now.0
        );
        let Some(row) = req.proven(stored.fetch_optional(db)).await? else {
            return nobody();
        };
        if row.already {
            return Ok(Viewed::Before {
                alreadyViewed: true,
            });
        }
        if !row.stored {
            return Ok(LOST);
        }
        let mut totalViewed = row.others + 1;
        // That count misses a term stored at the same moment. Where it could
        // pass a badge by, the terms are counted again.
        let soon = totalViewed..=totalViewed + TERMS_AT_ONCE;
        if TERM_BADGES.iter().any(|(at, _)| soon.contains(at)) {
            totalViewed = sqlx::query_scalar!(
                r#"SELECT count(*) AS "n!" FROM "PathwayGlossaryView" WHERE "userId" = $1"#,
                user.id
            )
            .fetch_one(db)
            .await?;
        }
        let mut badgeAwarded = None;
        if let Some((_, slug)) = TERM_BADGES.iter().find(|(at, _)| *at == totalViewed) {
            let read = player_row!("", "", "", user, true, now.0.date(), None);
            let mut row = read.fetch_one(db).await?;
            let player = player_of!(row, user, now, None);
            badgeAwarded = play(db, player, |player| player.earn(slug, Js::Null)).await?;
        }
        Ok(Viewed::Now {
            alreadyViewed: false,
            totalViewed,
            badgeAwarded,
        })
    };
    let viewed = tolerate("glossary/view", view.await);
    Ok(Reply::ok(&viewed.unwrap_or(LOST)))
}

/// One learner, for their facilitator: XP, level, badges and events count from
/// the acceptance on, and the longest streak is not shared.
pub async fn of_learner(req: Req) -> Answer<impl Typed> {
    const LATEST: i64 = 20;
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "LearnerState"))]
    struct State<'a> {
        userId: &'a str,
        totalXp: i64,
        currentLevel: u8,
        currentStreak: i32,
        longestStreak: Option<i32>,
        levelTier: Tier,
        xpProgress: Way,
    }
    /// Without its metadata, which names tracks of other cohorts too.
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "LearnerXpEvent"))]
    struct Event {
        id: String,
        amount: i32,
        source: String,
        sourceRefId: Option<String>,
        createdAt: Date,
    }
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "LearnerGamification"))]
    struct Standing<'a> {
        state: State<'a>,
        badges: Vec<Shown>,
        recentEvents: Vec<Event>,
    }
    let scope = Scope::of_facilitator(&req).await?;
    let found = scope.find(req.params.get("userId"))?;
    let learner = &scope.learners[found];
    let rows = sqlx::query!(
        r#"WITH made AS (
             INSERT INTO "PathwayGamification" ("userId", "updatedAt")
             SELECT $1, $2
             WHERE NOT EXISTS (SELECT 1 FROM "PathwayGamification" WHERE "userId" = $1)
             ON CONFLICT DO NOTHING
           )
           SELECT COALESCE((SELECT "currentStreak" FROM "PathwayGamification"
                            WHERE "userId" = $1), 0) AS "streak!",
                  (SELECT COALESCE(sum(amount), 0) FROM "PathwayXpEvent"
                   WHERE "userId" = $1 AND "createdAt" >= $3) AS "xp!",
                  COALESCE(b.slugs, '{}') AS "slugs!",
                  COALESCE(b.earned, '{}') AS "earned!",
                  e.id AS "id?", e.amount AS "amount?", e.source AS "source?", e."sourceRefId",
                  e."createdAt" AS "createdAt?: Date"
           FROM (SELECT array_agg(slug ORDER BY n) AS slugs, array_agg("earnedAt" ORDER BY n) AS earned
                 FROM (SELECT *, row_number() OVER () AS n
                       FROM (SELECT slug, "earnedAt" FROM "PathwayBadge"
                             WHERE "userId" = $1 AND "earnedAt" >= $3
                             ORDER BY "PathwayBadge"."earnedAt" DESC, id DESC) latest) numbered) b
           LEFT JOIN (SELECT *, row_number() OVER () AS n
                      FROM (SELECT * FROM "PathwayXpEvent" WHERE "userId" = $1 AND "createdAt" >= $3
                            ORDER BY "PathwayXpEvent"."createdAt" DESC, id DESC LIMIT $4) latest) e
             ON true
           ORDER BY e.n"#,
        learner.id,
        Date::now().0,
        learner.since.0,
        LATEST
    )
    .fetch_all(&req.app.db)
    .await?;
    let Some(first) = rows.first() else {
        return nobody();
    };
    let badges = first.slugs.iter().zip(&first.earned);
    let currentLevel = level(first.xp);
    Ok(Reply::ok(&Standing {
        state: State {
            userId: &learner.id,
            totalXp: first.xp,
            currentLevel,
            currentStreak: first.streak,
            longestStreak: None,
            levelTier: tier(currentLevel.into()),
            xpProgress: way(first.xp, currentLevel.into()),
        },
        badges: badges
            .map(|(slug, earnedAt)| Shown::new(slug.clone(), Date(*earnedAt)))
            .collect(),
        recentEvents: rows
            .into_iter()
            .filter_map(|row| {
                Some(Event {
                    id: row.id?,
                    amount: row.amount?,
                    source: row.source?,
                    sourceRefId: row.sourceRefId,
                    createdAt: row.createdAt?,
                })
            })
            .collect(),
    }))
}

/// The row of `PathwayOnboarding`.
#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Onboarding {
    userId: String,
    startedAt: Date,
    completedAt: Option<Date>,
    avatarChosen: bool,
    skillsTourViewed: bool,
    skillsTourSkipped: bool,
    missionStatement: Option<String>,
    dailyGoalLevel: Option<String>,
    avatarSlug: Option<String>,
    /// Missing in what Node answers without a database.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    toolboxIntroSeen: Option<bool>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    #[cfg_attr(test, ts(type = "true", optional))]
    degraded: bool,
}

pub async fn onboarding(req: Req) -> Answer<Onboarding> {
    let user = req.user()?;
    let read = || {
        sqlx::query_as!(
            Onboarding,
            r#"WITH me AS MATERIALIZED (
                 SELECT id FROM "User" WHERE id = $1 AND ($4 OR (role = $2 AND "sessionVersion" = $3))
               ), made AS (
                 INSERT INTO "PathwayOnboarding" ("userId", "startedAt")
                 SELECT id, $5 FROM me
                 WHERE NOT EXISTS (SELECT 1 FROM "PathwayOnboarding" WHERE "userId" = me.id)
                 ON CONFLICT DO NOTHING
                 RETURNING *
               )
               SELECT o."userId" AS "userId!", o."startedAt" AS "startedAt!: Date",
                      o."completedAt" AS "completedAt: Date", o."avatarChosen" AS "avatarChosen!",
                      o."skillsTourViewed" AS "skillsTourViewed!",
                      o."skillsTourSkipped" AS "skillsTourSkipped!", o."missionStatement",
                      o."dailyGoalLevel", o."avatarSlug", o."toolboxIntroSeen",
                      false AS "degraded!"
               FROM me JOIN (
                 SELECT * FROM "PathwayOnboarding" WHERE "userId" = $1
                 UNION ALL SELECT * FROM made) o ON true"#,
            user.id,
            user.role.as_str(),
            user.version,
            req.session.is_settled(),
            Date::now().0
        )
        .fetch_optional(&req.app.db)
    };
    let found = made(&req, "onboarding/me", read).await?;
    Ok(Reply::ok(&found.unwrap_or_else(|| Onboarding {
        userId: user.id.clone(),
        startedAt: Date::now(),
        completedAt: None,
        avatarChosen: false,
        skillsTourViewed: false,
        skillsTourSkipped: false,
        missionStatement: None,
        dailyGoalLevel: None,
        avatarSlug: None,
        toolboxIntroSeen: None,
        degraded: true,
    })))
}

/// Stores what the tour asks for. Its end earns a badge, once.
pub async fn change_onboarding(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "OnboardingChanged"))]
    struct Changed {
        onboarding: Onboarding,
        badgeAwarded: Option<Earned>,
    }
    let body = parsed(&TOUR, &req.body)?;
    let given = |key| body.get(key).and_then(Js::as_bool);
    let text = |key| body.get(key).and_then(Js::as_str);
    let user = req.user()?;
    let (db, now) = (&req.app.db, Date::now());
    let completed = given("completed") == Some(true);
    let change = async {
        let saved = player_row!(
            r#", before AS MATERIALIZED (
                 SELECT o."completedAt" FROM "PathwayOnboarding" o, me WHERE o."userId" = me.id
                 FOR UPDATE OF o
               ), saved AS (
                 INSERT INTO "PathwayOnboarding" AS o
                   ("userId", "startedAt", "completedAt", "avatarChosen", "skillsTourViewed",
                    "skillsTourSkipped", "missionStatement", "dailyGoalLevel", "avatarSlug",
                    "toolboxIntroSeen")
                 SELECT me.id, $8::timestamp, CASE WHEN $9::bool THEN $8 END, COALESCE($10, false),
                        COALESCE($11, false), COALESCE($12, false), $13, $14, $15,
                        COALESCE($16, false)
                 FROM me LEFT JOIN before ON true
                 ON CONFLICT ("userId") DO UPDATE
                 SET "completedAt" = COALESCE(o."completedAt", EXCLUDED."completedAt"),
                     "avatarChosen" = COALESCE($10, o."avatarChosen"),
                     "skillsTourViewed" = COALESCE($11, o."skillsTourViewed"),
                     "skillsTourSkipped" = COALESCE($12, o."skillsTourSkipped"),
                     "missionStatement" = COALESCE($13, o."missionStatement"),
                     "dailyGoalLevel" = COALESCE($14, o."dailyGoalLevel"),
                     "avatarSlug" = COALESCE($15, o."avatarSlug"),
                     "toolboxIntroSeen" = COALESCE($16, o."toolboxIntroSeen")
                 RETURNING *
               )"#,
            r#"(SELECT "completedAt" FROM before) IS NULL AS "open!",
               saved."userId", saved."startedAt" AS "startedAt: Date",
               saved."completedAt" AS "completedAt: Date", saved."avatarChosen",
               saved."skillsTourViewed", saved."skillsTourSkipped", saved."missionStatement",
               saved."dailyGoalLevel", saved."avatarSlug", saved."toolboxIntroSeen","#,
            "JOIN saved ON true",
            user,
            req.session.is_settled(),
            now.0.date(),
            None,
            now.0,
            completed,
            given("avatarChosen"),
            given("skillsTourViewed"),
            given("skillsTourSkipped"),
            text("missionStatement"),
            text("dailyGoalLevel"),
            text("avatarSlug"),
            given("toolboxIntroSeen")
        );
        let Some(mut row) = req.proven(saved.fetch_optional(db)).await? else {
            return nobody();
        };
        let mut badgeAwarded = None;
        if completed && row.open {
            let mut player = player_of!(row, user, now, None);
            // Today's goals follow the level chosen just now.
            player.level.clone_from(&row.dailyGoalLevel);
            badgeAwarded = play(db, player, |player| {
                player.earn("getting_started", Js::Null)
            })
            .await?;
        }
        Ok(Changed {
            onboarding: Onboarding {
                userId: row.userId,
                startedAt: row.startedAt,
                completedAt: row.completedAt,
                avatarChosen: row.avatarChosen,
                skillsTourViewed: row.skillsTourViewed,
                skillsTourSkipped: row.skillsTourSkipped,
                missionStatement: row.missionStatement,
                dailyGoalLevel: row.dailyGoalLevel,
                avatarSlug: row.avatarSlug,
                toolboxIntroSeen: Some(row.toolboxIntroSeen),
                degraded: false,
            },
            badgeAwarded,
        })
    };
    match tolerate("onboarding/me PATCH", change.await) {
        Some(changed) => Ok(Reply::ok(&changed)),
        None => refuse(500, "failed_to_save"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flag_is_compared_without_case_or_blanks_around_it() {
        let flag = |text: &str| Challenge {
            slug: String::new(),
            category: String::new(),
            difficulty: String::new(),
            flag: text.to_owned(),
            hints: Default::default(),
            xpReward: 1,
        };
        assert!(is_the_flag("\u{a0} The Key\n", &flag("the key")));
        assert!(!is_the_flag("the  key", &flag("the key")));
    }

    #[test]
    fn challenges_solved_deserve_badges() {
        let solved = |counts: [usize; 4]| {
            let names = ["cryptography", "web", "forensics", "networks"];
            let each = names.iter().zip(counts);
            let all: Vec<_> = each
                .flat_map(|(name, n)| vec![(*name).to_owned(); n])
                .collect();
            deserved(&all, "web").join(" ")
        };
        assert_eq!(solved([0, 1, 0, 0]), "first_flag");
        assert_eq!(solved([3, 1, 0, 0]), "");
        assert_eq!(solved([0, 5, 0, 0]), "flag_hunter");
        assert_eq!(solved([0, 6, 0, 0]), "flag_hunter web_master");
        assert_eq!(solved([1, 1, 1, 1]), "cyber_generalist");
        assert_eq!(
            solved([5, 6, 3, 1]),
            "flag_hunter flag_legend web_master cyber_generalist"
        );
    }
}
