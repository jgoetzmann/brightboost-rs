//! What a learner hands in: the sections and the homework of a module, and
//! attempts at a lab. One statement stores the work, confirms the session and
//! reads the learner; a second one stores what the work earned.

use std::future::ready;
use std::sync::LazyLock;

use serde::Serialize;

use super::{nobody, whole};
use crate::db::{Date, Json, cuid};
use crate::http::reply::{Answer, Reply, Stop, Typed};
use crate::http::route::Req;
use crate::js::{self, Js};
use crate::routes::schemas::parsed;
use crate::services::pathways_access::Milestone;
use crate::services::player::{Effects, Goal, Player, about, play, player_of, player_row, xp};
use crate::zod::{Schema, any, boolean, enumeration, number, object, string};

const SCORE_MAX: f64 = 100.0;
/// Ten hours: more is a clock left running.
const MINUTES_MAX: f64 = 600.0;
/// Three pages of an answer.
const ANSWER_MAX: usize = 5000;
const SLUG_MAX: usize = 64;
/// More than any lab gives.
const LAB_SCORE_MAX: f64 = 10_000.0;
const LAB_HINTS_MAX: f64 = 20.0;
/// From this score on, whoever tells phishing apart is a hunter.
const HUNTER_SCORE: i32 = 90;
/// The last module of a track has no quiz: its homework completes it.
const CAPSTONE: &str = "capstone-security-plan";
/// How often the work is stored again because a row appeared that the statement
/// could not see. The next one sees it.
const ATTEMPTS: u32 = 5;

static MILESTONE: LazyLock<Schema> = LazyLock::new(|| {
    object([
        ("trackSlug", string().min(1)),
        ("moduleSlug", string().min(1)),
        (
            "status",
            enumeration(&["not_started", "in_progress", "completed"]),
        ),
        (
            "score",
            number()
                .int()
                .at_least(0.0, None)
                .at_most(SCORE_MAX, None)
                .optional(),
        ),
        ("artifacts", any().optional()),
    ])
});
static SECTION: LazyLock<Schema> = LazyLock::new(|| {
    object([
        ("trackSlug", string().min(1)),
        ("moduleSlug", string().min(1)),
        (
            "section",
            enumeration(&["hook", "reading", "lesson", "practice", "homework", "quiz"]),
        ),
        ("completed", boolean()),
        (
            "timeSpentMinutes",
            number()
                .int()
                .at_least(0.0, None)
                .at_most(MINUTES_MAX, None)
                .optional(),
        ),
    ])
});
static HOMEWORK: LazyLock<Schema> = LazyLock::new(|| {
    object([
        ("trackSlug", string().min(1)),
        ("moduleSlug", string().min(1)),
        ("response", string().min(1).max(ANSWER_MAX)),
    ])
});
static LAB: LazyLock<Schema> = LazyLock::new(|| {
    object([
        ("labSlug", string().min(1).max(SLUG_MAX)),
        ("mode", string().min(1).max(SLUG_MAX).optional()),
        (
            "score",
            number()
                .int()
                .at_least(0.0, None)
                .at_most(LAB_SCORE_MAX, None),
        ),
        (
            "hintsUsed",
            number()
                .int()
                .at_least(0.0, None)
                .at_most(LAB_HINTS_MAX, None)
                .optional(),
        ),
        ("output", any().optional()),
    ])
});

fn text<'a>(body: &'a Js, key: &str) -> &'a str {
    body.get(key).and_then(Js::as_str).unwrap_or_default()
}

/// Sets a milestone's state as the page says it is. It earns nothing.
pub async fn milestone(req: Req) -> Answer<impl Typed> {
    let body = parsed(&MILESTONE, &req.body)?;
    let user = req.user()?;
    let (status, now) = (text(&body, "status"), Date::now().0);
    let saved = sqlx::query_as!(
        Milestone,
        r#"INSERT INTO "PathwayMilestone" AS m
             (id, "userId", "trackSlug", "moduleSlug", status, score, "completedAt", artifacts,
              "createdAt", "updatedAt")
           SELECT $5, me.id, $6, $7, $8, $9, $10, $11::text::jsonb, $12, $12
           FROM "User" me WHERE me.id = $1 AND ($4 OR (me.role = $2 AND me."sessionVersion" = $3))
           ON CONFLICT ("userId", "trackSlug", "moduleSlug") DO UPDATE
           SET status = EXCLUDED.status, score = COALESCE(EXCLUDED.score, m.score),
               "completedAt" = COALESCE(EXCLUDED."completedAt", m."completedAt"),
               artifacts = COALESCE(EXCLUDED.artifacts, m.artifacts),
               "updatedAt" = EXCLUDED."updatedAt"
           RETURNING id, "userId", "trackSlug", "moduleSlug", status, score,
                     "completedAt" AS "completedAt: Date", artifacts::text AS "artifacts: Json",
                     "createdAt" AS "createdAt?: Date", "updatedAt" AS "updatedAt: Date",
                     "hookCompleted", "readingCompleted", "lessonCompleted", "practiceCompleted",
                     "homeworkSubmitted", "homeworkResponse", "quizCompleted", "quizScore",
                     "timeSpentMinutes" AS "timeSpentMinutes?""#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled(),
        cuid(),
        text(&body, "trackSlug"),
        text(&body, "moduleSlug"),
        status,
        whole(&body, "score"),
        Some(now).filter(|_| status == "completed"),
        body.get("artifacts").map(js::stringify_string),
        now
    );
    match req.proven(saved.fetch_optional(&req.app.db)).await? {
        Some(milestone) => Ok(Reply::ok(&milestone)),
        None => nobody(),
    }
}

/// One section of a module, done or not.
struct Touch<'a> {
    track: &'a str,
    module: &'a str,
    section: &'a str,
    completed: bool,
    minutes: i32,
    /// The written homework.
    answer: Option<&'a str>,
}

struct Touched {
    milestone: Milestone,
    /// The section was done before.
    already: bool,
    player: Player,
}

impl Touch<'_> {
    /// Stores it and tells whether it is news. To know that, the statement waits
    /// for whoever changes the milestone right now, and leaves alone a milestone
    /// that has appeared since it began: the next one sees that too.
    async fn save(&self, req: &Req) -> Result<Touched, Stop> {
        let (user, now) = (req.user()?, Date::now());
        let once = Some(("module_complete", self.module));
        for _ in 0..ATTEMPTS {
            let saved = player_row!(
                r#", before AS MATERIALIZED (
                     SELECT CASE $11 WHEN 'hook' THEN m."hookCompleted"
                                     WHEN 'reading' THEN m."readingCompleted"
                                     WHEN 'lesson' THEN m."lessonCompleted"
                                     WHEN 'practice' THEN m."practiceCompleted"
                                     WHEN 'homework' THEN m."homeworkSubmitted"
                                     ELSE m."quizCompleted" END AS done
                     FROM "PathwayMilestone" m, me
                     WHERE m."userId" = me.id AND m."trackSlug" = $9 AND m."moduleSlug" = $10
                     FOR UPDATE OF m
                   ), work AS (
                     INSERT INTO "PathwayMilestone" AS m
                       (id, "userId", "trackSlug", "moduleSlug", status, "hookCompleted",
                        "readingCompleted", "lessonCompleted", "practiceCompleted",
                        "homeworkSubmitted", "quizCompleted", "homeworkResponse",
                        "timeSpentMinutes", "createdAt", "updatedAt")
                     SELECT $8, me.id, $9, $10,
                            CASE WHEN $12::bool THEN 'in_progress' ELSE 'not_started' END,
                            $12 AND $11 = 'hook', $12 AND $11 = 'reading', $12 AND $11 = 'lesson',
                            $12 AND $11 = 'practice', $12 AND $11 = 'homework', $12 AND $11 = 'quiz',
                            $13, $14::int, $15, $15
                     FROM me LEFT JOIN before ON true
                     ON CONFLICT ("userId", "trackSlug", "moduleSlug") DO UPDATE
                     SET status = CASE WHEN $12 THEN 'in_progress' ELSE m.status END,
                         "hookCompleted" =
                           CASE $11 WHEN 'hook' THEN $12 ELSE m."hookCompleted" END,
                         "readingCompleted" =
                           CASE $11 WHEN 'reading' THEN $12 ELSE m."readingCompleted" END,
                         "lessonCompleted" =
                           CASE $11 WHEN 'lesson' THEN $12 ELSE m."lessonCompleted" END,
                         "practiceCompleted" =
                           CASE $11 WHEN 'practice' THEN $12 ELSE m."practiceCompleted" END,
                         "homeworkSubmitted" =
                           CASE $11 WHEN 'homework' THEN $12 ELSE m."homeworkSubmitted" END,
                         "quizCompleted" =
                           CASE $11 WHEN 'quiz' THEN $12 ELSE m."quizCompleted" END,
                         "homeworkResponse" = COALESCE($13, m."homeworkResponse"),
                         "timeSpentMinutes" = m."timeSpentMinutes" + $14, "updatedAt" = $15
                     WHERE EXISTS (SELECT 1 FROM before)
                     RETURNING *
                   )"#,
                r#"COALESCE((SELECT done FROM before), false) AS "already!",
                   work.id, work."userId", work."trackSlug", work."moduleSlug", work.status, work.score,
                   work."completedAt" AS "completedAt: Date", work.artifacts::text AS "artifacts: Json",
                   work."createdAt" AS "createdAt: Date", work."updatedAt" AS "updatedAt: Date",
                   work."hookCompleted", work."readingCompleted", work."lessonCompleted",
                   work."practiceCompleted", work."homeworkSubmitted", work."homeworkResponse",
                   work."quizCompleted", work."quizScore", work."timeSpentMinutes","#,
                "JOIN work ON true",
                user,
                req.session.is_settled(),
                now.0.date(),
                once,
                cuid(),
                self.track,
                self.module,
                self.section,
                self.completed,
                self.answer,
                self.minutes,
                now.0
            );
            let Some(mut row) = req.proven(saved.fetch_optional(&req.app.db)).await? else {
                req.beside_session(ready(())).await?;
                continue;
            };
            let player = player_of!(row, user, now, once);
            return Ok(Touched {
                already: row.already,
                player,
                milestone: Milestone {
                    id: row.id,
                    userId: row.userId,
                    trackSlug: row.trackSlug,
                    moduleSlug: row.moduleSlug,
                    status: row.status,
                    score: row.score,
                    completedAt: row.completedAt,
                    artifacts: row.artifacts,
                    createdAt: Some(row.createdAt),
                    updatedAt: row.updatedAt,
                    hookCompleted: row.hookCompleted,
                    readingCompleted: row.readingCompleted,
                    lessonCompleted: row.lessonCompleted,
                    practiceCompleted: row.practiceCompleted,
                    homeworkSubmitted: row.homeworkSubmitted,
                    homeworkResponse: row.homeworkResponse,
                    quizCompleted: row.quizCompleted,
                    quizScore: row.quizScore,
                    timeSpentMinutes: Some(row.timeSpentMinutes),
                },
            });
        }
        Err(Stop::Unexpected(format!(
            "a milestone came and went {ATTEMPTS} times"
        )))
    }
}

/// The work as it was stored, before what it earned moved it on.
#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "WithRewards"))]
struct Done<T> {
    #[serde(flatten)]
    work: T,
    gamification: Effects,
}

fn is_whole(work: &Milestone) -> bool {
    work.hookCompleted
        && work.readingCompleted
        && work.lessonCompleted
        && work.practiceCompleted
        && work.homeworkSubmitted
        && work.quizCompleted
}

/// Pays when a section becomes complete, so again after it was undone.
pub async fn section(req: Req) -> Answer<impl Typed> {
    let body = parsed(&SECTION, &req.body)?;
    let (module, section) = (text(&body, "moduleSlug"), text(&body, "section"));
    let touch = Touch {
        track: text(&body, "trackSlug"),
        module,
        section,
        completed: body.get("completed").is_some_and(Js::truthy),
        minutes: whole(&body, "timeSpentMinutes").unwrap_or_default(),
        answer: None,
    };
    let touched = touch.save(&req).await?;
    let work = touched.milestone;
    let gamification = play(&req.app.db, touched.player, |player| {
        let mut effects = Effects::default();
        if touch.completed && !touched.already {
            let (source, amount) = match section {
                "quiz" => ("quiz", xp::QUIZ),
                _ => ("section", xp::SECTION),
            };
            let act = about([
                ("section", section.into()),
                ("trackSlug", touch.track.into()),
            ]);
            effects.award = Some(player.award(amount, source, module, act)?);
            player.advance(Goal::Section, 1)?;
            let of_module = || about([("moduleSlug", module.into())]);
            if section == "reading" {
                effects.badges.extend(player.earn("reader", of_module())?);
            }
            if is_whole(&work) {
                player.completes = Some(work.id.clone());
                effects.moduleCompleted = player.award_once(xp::MODULE, Js::Null)?.is_some();
                let badge = player.earn("cyber_curious", of_module())?;
                effects.badges.extend(badge);
            }
        }
        player.be_active()?;
        Ok(effects)
    })
    .await?;
    Ok(Reply::ok(&Done { work, gamification }))
}

pub async fn homework(req: Req) -> Answer<impl Typed> {
    let body = parsed(&HOMEWORK, &req.body)?;
    let module = text(&body, "moduleSlug");
    let touch = Touch {
        track: text(&body, "trackSlug"),
        module,
        section: "homework",
        completed: true,
        minutes: 0,
        answer: Some(text(&body, "response")),
    };
    let touched = touch.save(&req).await?;
    let work = touched.milestone;
    let gamification = play(&req.app.db, touched.player, |player| {
        let mut effects = Effects::default();
        if !touched.already {
            let act = about([("trackSlug", touch.track.into())]);
            effects.award = Some(player.award(xp::HOMEWORK, "homework", module, act)?);
            player.advance(Goal::Section, 1)?;
            if module == CAPSTONE {
                player.completes = Some(work.id.clone());
                effects.moduleCompleted = player.award_once(xp::MODULE, Js::Null)?.is_some();
                for badge in ["capstone_creator", "cyber_curious"] {
                    let badge = player.earn(badge, about([("moduleSlug", module.into())]))?;
                    effects.badges.extend(badge);
                }
            }
        }
        player.be_active()?;
        Ok(effects)
    })
    .await?;
    Ok(Reply::ok(&Done { work, gamification }))
}

/// The first attempt at a lab earns, and so does each that beats the best.
pub async fn lab(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "LabAttempt"))]
    struct Attempt {
        id: String,
        userId: String,
        labSlug: String,
        mode: Option<String>,
        score: i32,
        hintsUsed: i32,
        output: Option<Json>,
        completedAt: Date,
        createdAt: Date,
    }
    let body = parsed(&LAB, &req.body)?;
    let lab = text(&body, "labSlug");
    let mode = body.get("mode").and_then(Js::as_str);
    let score = whole(&body, "score").unwrap_or_default();
    let hints = whole(&body, "hintsUsed").unwrap_or_default();
    let (user, now) = (req.user()?, Date::now());
    let once = Some(("lab_complete", lab));
    let saved = player_row!(
        r#", work AS (
             INSERT INTO "PathwayLabAttempt"
               (id, "userId", "labSlug", mode, score, "hintsUsed", output, "completedAt", "createdAt")
             SELECT $8, id, $9, $10, $11, $12, $13::text::jsonb, $14, $14 FROM me
             RETURNING *
           )"#,
        r#"(SELECT max(score) FROM "PathwayLabAttempt"
            WHERE "userId" = me.id AND "labSlug" = $9) AS "best?",
           work.id, work."userId", work."labSlug", work.mode, work.score, work."hintsUsed",
           work.output::text AS "output: Json", work."completedAt" AS "completedAt: Date",
           work."createdAt" AS "createdAt: Date","#,
        "JOIN work ON true",
        user,
        req.session.is_settled(),
        now.0.date(),
        once,
        cuid(),
        lab,
        mode,
        score,
        hints,
        js::stringify_string(body.get("output").unwrap_or(&Js::Null)),
        now.0
    );
    let Some(mut row) = req.proven(saved.fetch_optional(&req.app.db)).await? else {
        return nobody();
    };
    // Read before this attempt: a statement does not see what it stores.
    let best = row.best;
    let player = player_of!(row, user, now, once);
    let gamification = play(&req.app.db, player, |player| {
        let first = about([("firstScore", score.into())]);
        let mut effects = Effects {
            award: player.award_once(xp::LAB, first)?,
            ..Effects::default()
        };
        if let Some(best) = best.filter(|best| score > *best) {
            let act = about([("prev", best.into()), ("next", score.into())]);
            let award = player.award(xp::LAB_HIGH_SCORE, "lab_high_score", lab, act)?;
            effects.award.get_or_insert(award);
        }
        player.advance(Goal::Lab, 1)?;
        if lab == "password-strength" {
            effects
                .badges
                .extend(player.earn("password_pro", Js::Null)?);
        }
        if lab == "phishing-showdown" && score >= HUNTER_SCORE {
            let act = match mode {
                Some(mode) => about([("score", score.into()), ("mode", mode.into())]),
                None => about([("score", score.into())]),
            };
            effects.badges.extend(player.earn("phishing_hunter", act)?);
        }
        if hints == 0 && score > 0 {
            let act = about([("labSlug", lab.into())]);
            effects.badges.extend(player.earn("sandbox_survivor", act)?);
        }
        player.be_active()?;
        Ok(effects)
    })
    .await?;
    let work = Attempt {
        id: row.id,
        userId: row.userId,
        labSlug: row.labSlug,
        mode: row.mode,
        score: row.score,
        hintsUsed: row.hintsUsed,
        output: row.output,
        completedAt: row.completedAt,
        createdAt: row.createdAt,
    };
    Ok(Reply::ok(&Done { work, gamification }))
}
