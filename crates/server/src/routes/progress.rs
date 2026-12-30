//! `backend/src/routes/progress.ts`.

use brightboost_shared::progression::Band;
use brightboost_shared::progression::advanced::{
    LAGOON_ACTIVITY_ID, LAGOON_GAME_KEY, LANTERN_ACTIVITY_ID, LANTERN_GAME_KEY,
    REEDLIGHT_ACTIVITY_ID, REEDLIGHT_GAME_KEY, REEDLIGHT_LESSON_ID, REEDLIGHT_SLUG,
};
use brightboost_shared::progression::lagoon::{
    EvidenceVerdict, LagoonEvidence, check_lagoon_evidence,
};
use brightboost_shared::progression::reedlight::{
    Claim, Condition, ControlAnswer, FieldReport, Finding as Reading, ReportVerdict, check_report,
};
use brightboost_shared::progression::stem_set_ids::RETIRED_DATA_DASH_SLUG;
use serde::Serialize;

use super::schemas;
use crate::auth::Role;
use crate::db::{Date, Json, rows};
use crate::http::reply::{Answer, OrFail, Reply, Stop, Typed, refuse};
use crate::http::route::{By, Req, Route, get, post};
use crate::js::{self, Js, Obj};
use crate::services::games::{self, Declared};
use crate::services::great_work::Machine;
use crate::services::progress::{self, Aggregated};
use crate::services::rewards::{
    self, Activity, Award, Best, Finding, Finish, Play, Progress, Record, int,
};
use crate::zod;

const DEFAULT_MODULE: &str = "stem-1";
const GREAT_WORK_ACTIVITY_ID: &str = "great-work";
const GREAT_WORK_GAME_KEY: &str = "great_work";
/// Every part of these two adventures, played once.
const LANTERN_ROUNDS: i32 = 3;
const LAGOON_ROUNDS: i32 = 7;

pub fn routes() -> Vec<Route> {
    vec![
        get("/api/progress/reedlight/journal", journal)
            .auth()
            .reads(),
        get("/api/progress", own).auth().reads(),
        get("/api/get-progress", own_with_user).auth().reads(),
        post("/api/progress/complete-activity", complete)
            .auth()
            .limit(|l| &l.game_action, By::Ip)
            .reads(),
        get("/api/progress/:studentId", of_student)
            .auth()
            .check(student_id_format)
            .student_read("studentId")
            .reads(),
        post("/api/progress/checkpoint", checkpoint)
            .auth()
            .limit(|l| &l.game_action, By::Ip)
            .reads(),
        get("/api/game/personal-bests", personal_bests)
            .auth()
            .reads(),
    ]
}

/// The accepted conditions of an enrolled learner, for their grade band.
async fn journal(req: Req) -> Answer<impl Typed> {
    let user = req.user()?;
    if user.role != Role::Student {
        return refuse(403, "Student enrollment required");
    }
    let db = &req.app.db;
    let standing = req.read(progress::standing(db, &user.id)).await?;
    progress::check_advanced(
        &standing,
        REEDLIGHT_ACTIVITY_ID,
        REEDLIGHT_LESSON_ID,
        REEDLIGHT_SLUG,
        REEDLIGHT_LESSON_ID,
    )?;
    let Some((band, conditions)) = progress::reedlight_journal(db, &user.id).await? else {
        return refuse(403, "Student enrollment required");
    };
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "ReedlightJournal"))]
    struct Journal {
        gradeBand: String,
        completedConditions: Vec<&'static str>,
    }
    Ok(Reply::ok(&Journal {
        gradeBand: band,
        completedConditions: conditions,
    }))
}

async fn own(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "OwnProgress"))]
    struct Row<'a> {
        id: String,
        studentId: &'a str,
        moduleSlug: String,
        lessonId: Option<String>,
        activityId: String,
        #[cfg_attr(test, ts(type = "ProgressStatus"))]
        status: String,
        timeSpentS: i32,
        updatedAt: Date,
    }
    let user = req.user()?;
    let found = sqlx::query!(
        r#"SELECT EXISTS (SELECT 1 FROM "User" WHERE id = $1 AND role = $2
                          AND "sessionVersion" = $3) AS "live!",
                  array_agg(id) AS id, array_agg("moduleSlug") AS "moduleSlug",
                  array_agg("lessonId") AS "lessonId: Vec<Option<String>>",
                  array_agg("activityId") AS "activityId", array_agg(status::text) AS status,
                  array_agg("timeSpentS") AS "timeSpentS",
                  array_agg("updatedAt") AS "updatedAt: Vec<Date>"
           FROM "Progress" WHERE "studentId" = $1"#,
        user.id,
        user.role.as_str(),
        user.version
    )
    .fetch_one(&req.app.db);
    let found = req.read_with_session(found, |found| found.live).await?;
    let rows = rows!(found => Row {
        id, moduleSlug, lessonId, activityId, status, timeSpentS, updatedAt; studentId: &user.id
    });
    Ok(Reply::ok(&rows.collect::<Vec<_>>()))
}

/// What the client loads at sign-in. The pipeline withholds the family's
/// address from a classroom session.
async fn own_with_user(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "ProgressUser"))]
    struct User {
        id: String,
        name: String,
        email: Option<String>,
        role: String,
        school: Option<String>,
        subject: Option<String>,
        bio: String,
        grade: Option<i32>,
        xp: i32,
        level: String,
        streak: i32,
        avatarUrl: Option<String>,
        createdAt: Date,
        updatedAt: Date,
        homeAccessEnabled: bool,
        #[cfg_attr(test, ts(type = "AccountMode"))]
        accountMode: String,
    }
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "ProgressRow"))]
    struct Row {
        id: String,
        moduleSlug: String,
        activityId: String,
        #[cfg_attr(test, ts(type = "ProgressStatus"))]
        status: String,
        updatedAt: Date,
    }
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "ProgressWithUser"))]
    struct Body {
        user: Option<User>,
        progress: Vec<Row>,
    }
    let without = |name| req.query_str(name) == Some("true");
    let (without_user, without_progress) = (without("excludeUser"), without("excludeProgress"));
    let user = req.user()?;
    let found = sqlx::query!(
        r#"SELECT u.id, u.name, u.email, u.role, u.school, u.subject, u.bio, u.grade, u.xp, u.level,
                  u.streak, u."avatarUrl", u."createdAt" AS "createdAt: Date",
                  u."updatedAt" AS "updatedAt: Date", u."homeAccessEnabled",
                  u."accountMode"::text AS "accountMode!", p.ids AS "ids!",
                  p.modules AS "modules!", p.activities AS "activities!",
                  p.statuses AS "statuses!", p.updates AS "updates!: Vec<Date>",
                  u.role = $2 AND u."sessionVersion" = $3 AS "live!"
           FROM "User" u CROSS JOIN LATERAL (
             SELECT COALESCE(array_agg(id), '{}') AS ids,
                    COALESCE(array_agg("moduleSlug"), '{}') AS modules,
                    COALESCE(array_agg("activityId"), '{}') AS activities,
                    COALESCE(array_agg(status::text), '{}') AS statuses,
                    COALESCE(array_agg("updatedAt"), '{}') AS updates
             FROM "Progress" WHERE "studentId" = u.id AND NOT $4) p
           WHERE u.id = $1"#,
        user.id,
        user.role.as_str(),
        user.version,
        without_progress
    )
    .fetch_optional(&req.app.db);
    let found = req.read_with_session(found, |found| found.as_ref().is_some_and(|f| f.live));
    // Only a development user, whom no row backs, gets past here without one.
    let Some(found) = found.await? else {
        return Ok(Reply::ok(&Body {
            user: None,
            progress: Vec::new(),
        }));
    };
    let columns = found
        .ids
        .into_iter()
        .zip(found.modules)
        .zip(found.activities)
        .zip(found.statuses)
        .zip(found.updates);
    let progress = columns.map(
        |((((id, moduleSlug), activityId), status), updatedAt)| Row {
            id,
            moduleSlug,
            activityId,
            status,
            updatedAt,
        },
    );
    Ok(Reply::ok(&Body {
        progress: progress.collect(),
        user: (!without_user).then_some(User {
            id: found.id,
            name: found.name,
            email: found.email,
            role: found.role,
            school: found.school,
            subject: found.subject,
            bio: found.bio,
            grade: found.grade,
            xp: found.xp,
            level: found.level,
            streak: found.streak,
            avatarUrl: found.avatarUrl,
            createdAt: found.createdAt,
            updatedAt: found.updatedAt,
            homeAccessEnabled: found.homeAccessEnabled,
            accountMode: found.accountMode,
        }),
    }))
}

fn student_id_format(req: &mut Req) -> Result<(), Stop> {
    if schemas::ID.accepts(req.params.get("studentId")) {
        Ok(())
    } else {
        refuse(400, "Invalid student ID format")
    }
}

async fn of_student(req: Req) -> Answer<Aggregated<'static>> {
    let slug = req.query.get("module").filter(|m| m.truthy());
    if slug.is_some_and(|s| schemas::SLUG.parse(s).is_err()) {
        return refuse(400, "Invalid module slug format");
    }
    let slug = slug.and_then(Js::as_str).unwrap_or(DEFAULT_MODULE);
    let db = &req.app.db;
    let found = async {
        tokio::try_join!(
            progress::progress_in(db, req.params.get("studentId"), slug),
            req.app.modules.structure(db, slug)
        )
    };
    let (progress, module) = req
        .beside_session(found)
        .await?
        .or_fail("Internal server error")?;
    let Some(kept) = module else {
        return refuse(400, &format!("Module {slug} not found"));
    };
    Ok(Reply::ok(&Aggregated::new(&kept.module, &progress)))
}

async fn personal_bests(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "PersonalBests"))]
    struct Body {
        bests: Vec<Best>,
    }
    let user = req.user()?;
    let found = sqlx::query!(
        r#"SELECT $4 OR EXISTS (SELECT 1 FROM "User" WHERE id = $1 AND role = $2
                                AND "sessionVersion" = $3) AS "live!",
                  array_agg(id) AS id, array_agg("gameKey") AS "gameKey",
                  array_agg("bestScore") AS "bestScore", array_agg("lastScore") AS "lastScore",
                  array_agg("bestStreak") AS "bestStreak",
                  array_agg("bestRoundsCompleted") AS "bestRoundsCompleted",
                  array_agg("playCount") AS "playCount",
                  array_agg("firstPlayedAt") AS "firstPlayedAt: Vec<Date>",
                  array_agg("lastPlayedAt") AS "lastPlayedAt: Vec<Date>",
                  array_agg(meta::text) AS "meta: Vec<Option<Json>>"
           FROM (SELECT * FROM "GamePersonalBest" WHERE "studentId" = $1
                 ORDER BY "lastPlayedAt" DESC) b"#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled()
    )
    .fetch_one(&req.app.db);
    let found = req.proven_by(found, |found| found.live).await;
    let found = found.or_fail("Internal server error")?;
    let bests = rows!(found => Best {
        id, gameKey, bestScore, lastScore, bestStreak, bestRoundsCompleted, playCount,
        firstPlayedAt, lastPlayedAt, meta; studentId: user.id.clone()
    });
    Ok(Reply::ok(&Body {
        bests: bests.collect(),
    }))
}

/// `{ error: error.flatten() }`.
fn invalid(issues: &[zod::Issue]) -> Stop {
    let body = Obj::from_iter([("error", zod::flatten(issues))]);
    Reply::refusal(400, &body).into()
}

/// #876: the activity must exist, and what the request says about its module
/// and lesson must be true. A retired activity is as good as missing.
fn resolve(
    activity: Option<Activity>,
    slug: Option<&str>,
    lesson: Option<&str>,
) -> Result<Activity, Stop> {
    let Some(activity) = activity.filter(|a| a.slug != RETIRED_DATA_DASH_SLUG) else {
        return refuse(404, "Activity not found");
    };
    if slug != Some(&activity.slug) || lesson.is_some_and(|l| l != activity.lesson) {
        return refuse(400, "Activity does not belong to this module or lesson");
    }
    Ok(activity)
}

/// An advanced lesson asks for more than the gate has read.
async fn check_advanced(
    req: &Req,
    student: &str,
    id: &str,
    activity: &Activity,
) -> Result<(), Stop> {
    let (slug, lesson) = (&activity.slug, &activity.lesson);
    if !progress::is_advanced(id, slug, lesson) {
        return Ok(());
    }
    let standing = progress::standing(&req.app.db, student).await?;
    progress::check_advanced(&standing, id, lesson, slug, lesson)
}

/// A finished activity: the one request that completes anything. Everything it
/// says is checked before anything is written, and a second finish changes the
/// records and never the reward.
async fn complete(req: Req) -> Answer<impl Typed> {
    let body = match schemas::COMPLETION.parse(&req.body) {
        Ok(body) => body,
        Err(issues) => return Err(invalid(&issues)),
    };
    let text = |key| body.get(key).and_then(Js::as_str);
    let id = text("activityId").unwrap_or_default();
    let attempt = text("attemptId");
    let grade_band = text("gradeBand");
    let result = body.get("result");
    let of_result = |key| result.and_then(|r| r.get(key));
    let game_key = of_result("gameKey").and_then(Js::as_str);
    let report = of_result("gameSpecific");
    let play = Play {
        score: int(of_result("score")),
        total: int(of_result("total")),
        rounds_completed: int(of_result("roundsCompleted")),
        seconds: int(body.get("timeSpentS")).unwrap_or_default(),
    };
    let streak = int(of_result("streakMax"));

    let user = req.user()?;
    let db = &req.app.db;
    let gate = req
        .read_with_session(rewards::gate(db, user, id), |gate| gate.live)
        .await?;
    let activity = resolve(gate.activity, text("moduleSlug"), text("lessonId"))?;
    check_advanced(&req, &user.id, id, &activity).await?;

    // #876: a result describes the game this activity declares, or an older
    // name of it. A record is kept under the key, so another one would credit a
    // game that was not played.
    let declared = Declared::read(activity.content.as_deref());
    let declared_key = declared.key.as_deref().filter(|key| !key.is_empty());
    if let Some(key) = game_key {
        let Some(declared) = declared_key else {
            return refuse(
                400,
                "This activity does not accept a game result (result.gameKey)",
            );
        };
        if !games::is_same_game(declared, key) {
            return refuse(400, "result.gameKey does not name this activity's game");
        }
    }

    let about = |activity: &str, key: &str| {
        let all = id == activity && declared_key == Some(key) && game_key == Some(key);
        let any = id == activity || declared_key == Some(key) || game_key == Some(key);
        (any, all)
    };
    let evidence = of_result("reedlightReport").or(of_result("greatWorkSave"));
    let whole = |rounds| {
        play.score == Some(1)
            && play.total == Some(1)
            && play.rounds_completed == Some(rounds)
            && streak == Some(0)
            && report.is_some()
            && evidence.is_none()
    };
    let (is_lantern, all_lantern) = about(LANTERN_ACTIVITY_ID, LANTERN_GAME_KEY);
    if is_lantern && !(all_lantern && whole(LANTERN_ROUNDS)) {
        return refuse(400, "Expected a complete Lantern Grove guide");
    }
    let (is_lagoon, all_lagoon) = about(LAGOON_ACTIVITY_ID, LAGOON_GAME_KEY);
    if is_lagoon
        && !(all_lagoon
            && whole(LAGOON_ROUNDS)
            && report.is_some_and(|trail| grants_every_wish(trail, grade_band)))
    {
        return refuse(400, "Expected a complete Lupa's Lagoon trail");
    }
    let field_report = of_result("reedlightReport");
    let mut finding = None;
    if id == REEDLIGHT_ACTIVITY_ID
        || declared_key == Some(REEDLIGHT_GAME_KEY)
        || field_report.is_some()
    {
        let alone = result.and_then(Js::as_obj).is_some_and(|result| {
            result
                .iter()
                .all(|(key, _)| key == "gameKey" || key == "reedlightReport")
        });
        let (_, all) = about(REEDLIGHT_ACTIVITY_ID, REEDLIGHT_GAME_KEY);
        let Some(field_report) = field_report.filter(|_| all && attempt.is_some() && alone) else {
            return refuse(400, "A Reedlight field report is required");
        };
        finding = Some(check_field_report(&req, field_report, grade_band).await?);
    }

    let finish = Finish {
        student: &user.id,
        activity: id,
        slug: &activity.slug,
        lesson: &activity.lesson,
        seconds: play.seconds,
        attempt,
        report: None,
    };
    if id == GREAT_WORK_ACTIVITY_ID || declared_key == Some(GREAT_WORK_GAME_KEY) {
        let saved = of_result("greatWorkSave")
            .filter(|_| id == GREAT_WORK_ACTIVITY_ID && declared_key == Some(GREAT_WORK_GAME_KEY));
        let Some(saved) = saved else {
            return refuse(400, "A saved Great Work machine is required");
        };
        return Ok(finish_studio(&req, saved, &finish).await?.second_of());
    }

    // A learner's first finish may come before anything made them an avatar.
    let (avatar, is_new) = match gate.avatar {
        Some(avatar) => (avatar, false),
        None => rewards::make_avatar(db, &user.id).await?,
    };
    let report = report.map(js::stringify_string);
    let finish = Finish {
        report: report.as_deref(),
        ..finish
    };
    let event = |progress: &str| {
        let game = game_key.or(declared_key).unwrap_or(id);
        let mut event = Obj::from_iter([
            ("progress_id", Js::from(progress)),
            ("module_slug", activity.slug.as_str().into()),
            ("activity_id", id.into()),
            ("game_id", game.into()),
        ]);
        if let Some(score) = play.score {
            event.set("score", f64::from(score));
        }
        event.set("time_spent_seconds", f64::from(play.seconds));
        if let Some(attempt) = attempt {
            event.set("attempt_id", attempt);
        }
        if let Some(band) = grade_band {
            event.set("grade_band", band);
        }
        event
    };
    let analytics = &req.app.analytics;
    let track_play = |progress: &str, is_replay: bool| {
        if attempt.is_some() {
            let mut event = event(progress);
            event.set("is_replay", is_replay);
            analytics.track(&user.id, "game_attempt_completed", event);
        }
    };
    // A field report is evidence, not a score, so it moves no record.
    let game = game_key.filter(|_| finding.is_none());
    let record = async || match game {
        Some(game) => {
            let [score, streak, rounds] =
                [play.score, streak, play.rounds_completed].map(Option::unwrap_or_default);
            rewards::record(db, &user.id, game, score, streak, rounds).await
        }
        None => Record::default(),
    };

    let mut done = gate.progress.filter(Progress::is_completed);
    if done.is_none() {
        let award = Award::of(&play, declared.rounds, gate.upper_band);
        if let Some(reward) = rewards::reward(db, &finish, &award, finding.as_ref()).await? {
            analytics.track(&user.id, "game_completed", event(&reward.progress.id));
            track_play(&reward.progress.id, false);
            let record = record().await;
            // Measured from the avatar this request had locked, so that another
            // finish's gain is never told as this one's. What making the avatar
            // gave comes on top.
            let (before, after) = (&reward.before, &reward.avatar);
            let (made_xp, made_levels) = if is_new {
                (avatar.xp, avatar.level - 1)
            } else {
                (0, 0)
            };
            return Ok(Reply::ok(&Completed {
                message: None,
                progress: reward.progress,
                reward: Delta {
                    xpDelta: after.xp - before.xp + made_xp,
                    levelDelta: after.level - before.level + made_levels,
                    energyDelta: after.energy - before.energy,
                    hpDelta: after.hp - before.hp,
                    newAbilitiesDelta: reward.abilities,
                },
                avatar: &reward.avatar,
                personalBest: record.best,
                isNewHighScore: record.high_score,
                isNewBestStreak: record.best_streak,
            })
            .first_of());
        }
        // Another request finished it first, so this one is a replay.
        done = rewards::progress_of(db, &user.id, id)
            .await?
            .filter(Progress::is_completed);
    }
    let Some(done) = done else {
        return Err(Stop::Unexpected(
            "the avatar was gone while a finish was rewarded".to_owned(),
        ));
    };
    let (progress, counted) =
        rewards::replay(db, done, attempt, report.as_deref(), finding.as_ref()).await?;
    let record = if counted {
        track_play(&progress.id, true);
        record().await
    } else {
        let best = match game {
            Some(game) => rewards::best(db, &user.id, game).await?,
            None => None,
        };
        Record {
            best,
            ..Record::default()
        }
    };
    Ok(Reply::ok(&Completed {
        message: Some(if is_new {
            "Already completed (avatar backfilled)"
        } else {
            "Already completed"
        }),
        progress,
        reward: Delta {
            xpDelta: if is_new { avatar.xp } else { 0 },
            levelDelta: if is_new { avatar.level - 1 } else { 0 },
            ..Delta::default()
        },
        avatar: &avatar,
        personalBest: record.best,
        isNewHighScore: record.high_score,
        isNewBestStreak: record.best_streak,
    })
    .first_of())
}

#[derive(Default, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "Reward"))]
struct Delta {
    xpDelta: i32,
    levelDelta: i32,
    energyDelta: i32,
    hpDelta: i32,
    newAbilitiesDelta: i32,
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "CompletedActivity"))]
struct Completed<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    message: Option<&'static str>,
    progress: Progress,
    reward: Delta,
    avatar: &'a rewards::Avatar,
    personalBest: Option<Best>,
    isNewHighScore: bool,
    isNewBestStreak: bool,
}

/// Every path the learner kept is computed again; readings and counts prove
/// nothing. The report has passed the game's schema.
fn grants_every_wish(trail: &Js, grade_band: Option<&str>) -> bool {
    let band = trail.get("band").and_then(Js::as_str);
    let paths: Vec<&str> = trail
        .get("solved")
        .and_then(Js::as_arr)
        .into_iter()
        .flatten()
        .filter_map(Js::as_str)
        .collect();
    let evidence = (|| {
        Some(LagoonEvidence {
            v: trail.get("v")?.as_f64()?,
            band: Band::from_name(band?)?,
            solved: &paths,
        })
    })();
    (grade_band.is_none() || grade_band == band)
        && evidence.is_some_and(|e| check_lagoon_evidence(&e) == EvidenceVerdict::Ok)
}

/// The report as the shared rules read it. It has passed its schema.
fn read_field_report(report: &Js) -> Option<FieldReport> {
    let text = |key| report.get(key)?.as_str();
    let pair = |row: &Js| match row.as_arr()? {
        [screen, reed] => Some([screen.as_f64()?, reed.as_f64()?]),
        _ => None,
    };
    let trials = report.get("trials")?.as_arr()?;
    Some(FieldReport {
        condition_id: Condition::from_name(text("conditionId")?)?,
        prediction: Reading::from_name(text("prediction")?)?,
        inflow_matched: report.get("inflowMatched")?.as_bool()?,
        interval_matched: report.get("intervalMatched")?.as_bool()?,
        trials: trials.iter().filter_map(pair).collect(),
        control_answer: text("controlAnswer").and_then(ControlAnswer::from_name),
        claim_answer: Claim::from_name(text("claimAnswer")?)?,
    })
}

/// Reedlight is an investigation: only a report that supports its claim, for
/// the learner's own class, earns anything.
async fn check_field_report(
    req: &Req,
    report: &Js,
    grade_band: Option<&str>,
) -> Result<Finding, Stop> {
    let user = req.user()?;
    let journal = if user.role == Role::Student {
        progress::reedlight_journal(&req.app.db, &user.id).await?
    } else {
        None
    };
    let Some((name, conditions)) = journal else {
        return refuse(403, "Student enrollment required");
    };
    let read = Band::from_name(&name).zip(read_field_report(report));
    let Some((band, read)) = read.filter(|(band, read)| {
        grade_band == Some(band.name()) && check_report(read, *band) == ReportVerdict::Ok
    }) else {
        return refuse(
            400,
            "Field report does not support the claim for this class",
        );
    };
    let normal = Condition::Normal.name();
    if read.condition_id != Condition::Normal && !conditions.contains(&normal) {
        return refuse(403, "Log a flood-runoff finding before changing conditions");
    }
    Ok(Finding {
        band: band.name(),
        condition: read.condition_id.name().to_owned(),
        report: js::stringify_string(report),
    })
}

/// The studio is about making: what counts is the saved machine, and finishing
/// with one earns no XP.
async fn finish_studio(req: &Req, saved: &Js, finish: &Finish<'_>) -> Answer<impl Typed + use<>> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "FinishedStudio"))]
    struct Body {
        message: &'static str,
        progress: Progress,
        studioSaved: bool,
        reward: Delta,
    }
    let db = &req.app.db;
    let id = saved.get("id").and_then(Js::as_str).unwrap_or_default();
    let machine = match rewards::saved_machine(db, finish.student, id).await? {
        Some((course, updated, row)) => Some(Machine::read(id.to_owned(), course, updated, &row)?),
        None => None,
    };
    let works = machine.is_some_and(|machine| {
        let run = |key| machine.lastRun.get(key);
        let products = run("produced").and_then(Js::as_arr).unwrap_or_default();
        let made = products
            .iter()
            .any(|p| p.get("count").and_then(Js::as_f64) > Some(0.0));
        let is_lesson = machine.content.get("levelKey").and_then(Js::as_str) == Some("return-loop");
        saved.get("revision") == Some(&machine.revision)
            && made
            && (!is_lesson || run("solved").and_then(Js::as_bool) == Some(true))
    });
    if !works {
        return refuse(409, "Save the working machine before finishing");
    }
    let (progress, is_replay) = rewards::finish_studio(db, finish).await?;
    Ok(Reply::ok(&Body {
        message: if is_replay {
            "Already completed"
        } else {
            "Machine saved"
        },
        progress,
        studioSaved: true,
        reward: Delta::default(),
    }))
}

/// #876: a checkpoint keeps the time of an activity in play. It completes
/// nothing, and it is only ever about the learner who sends it (#871).
async fn checkpoint(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "SavedCheckpoint"))]
    struct Body {
        ok: bool,
        id: String,
        timeSpentS: i32,
        #[cfg_attr(test, ts(type = "ProgressStatus"))]
        status: String,
    }
    let body = match schemas::CHECKPOINT.parse(&req.body) {
        Ok(body) => body,
        Err(issues) => return Err(invalid(&issues)),
    };
    let text = |key| body.get(key).and_then(Js::as_str);
    if body.get("completed") == Some(&Js::Bool(true)) {
        return refuse(
            400,
            "Checkpoints cannot complete an activity; use POST /progress/complete-activity",
        );
    }
    let user = req.user()?;
    if text("studentId") != Some(&user.id) {
        return refuse(403, "forbidden");
    }
    let id = text("activityId").unwrap_or_default();
    let db = &req.app.db;
    let gate = req
        .read_with_session(rewards::gate(db, user, id), |gate| gate.live)
        .await?;
    let activity = resolve(gate.activity, text("moduleSlug"), text("lessonId"))?;
    check_advanced(&req, &user.id, id, &activity).await?;
    if id == REEDLIGHT_ACTIVITY_ID
        && (user.role != Role::Student
            || progress::reedlight_journal(db, &user.id).await?.is_none())
    {
        return refuse(403, "Student enrollment required");
    }
    let finish = Finish {
        student: &user.id,
        activity: id,
        slug: &activity.slug,
        lesson: &activity.lesson,
        seconds: int(body.get("timeSpentS")).unwrap_or_default(),
        attempt: None,
        report: None,
    };
    let saved = rewards::checkpoint(db, &finish).await?;
    Ok(Reply::ok(&Body {
        ok: true,
        id: saved.id,
        timeSpentS: saved.timeSpentS,
        status: saved.status,
    }))
}
