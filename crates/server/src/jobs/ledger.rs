//! Whether every learner has what their work earned. `Progress` and the XP events of Pathways are the
//! truth; `Avatar` and `PathwayGamification` are sums of them, and `services::rewards` and
//! `services::gamification` say which. A learner is named by id only.
//!
//! Not everything can be worked out again. A game with rounds pays for the rounds that were played, a
//! class of grades 3 to 5 pays more, and neither is written down; so XP have a least and a most, and
//! only less than the least is wrong. More than the most, a level ahead of the activities and abilities
//! nobody should have were given by hand, by a seed or by an older rule: those are told and stay.

use std::collections::HashSet;

use brightboost_shared::progression::advanced::ADVANCED_ACTIVITIES;
use brightboost_shared::progression::stem_set_ids::{
    STEM_SET_1_IDS, STEM_SET_2_IDS, STEM_SET_3_IDS,
};
use sqlx::{Connection as _, PgConnection};

use super::target::{COULD_NOT_RUN, REFUSED, Refusal};
use crate::db::{Date, connect};
use crate::js;
use crate::services::games::Declared;
use crate::services::{gamification, rewards};

/// A bonus is the difference between two levels' worth without the activities between them.
const LEVEL_BONUS: i32 = rewards::worth(2) - 2 * rewards::worth(1);
const SPECIALIZED: &str = "SPECIALIZED";

#[derive(Debug)]
struct Ability {
    id: String,
    archetype: String,
    level: i32,
}

/// What decides, and is the same for everybody.
#[derive(Debug, Default)]
struct Rules {
    abilities: Vec<Ability>,
    /// The activities that list rounds.
    in_rounds: Vec<String>,
}

#[derive(Clone, Debug, Default)]
struct Avatar {
    id: String,
    /// The specialty of a specialized avatar.
    archetype: Option<String>,
    level: i32,
    xp: i32,
    speed: i32,
    control: i32,
    focus: i32,
    abilities: Vec<String>,
}

#[derive(Clone, Debug, Default)]
struct Pathways {
    /// The sum of the XP events.
    earned: i64,
    /// The total and the level that are stored.
    stored: Option<(i32, i32)>,
}

/// One learner as the database has them.
#[derive(Clone, Debug, Default)]
struct Learner {
    id: String,
    /// Completed activities, the studio not counted.
    done: i32,
    /// Those of them that may have earned less than a whole activity: the ones with rounds, and the
    /// ones that are gone.
    in_part: i32,
    avatar: Option<Avatar>,
    pathways: Pathways,
}

/// What must change, and what cannot be told.
#[derive(Debug, Default, PartialEq)]
struct Verdict {
    wrong: Vec<String>,
    unsure: Vec<String>,
    has_no_avatar: bool,
    /// The level and the XP the avatar must have.
    avatar: Option<(i32, i32)>,
    /// The level up to which abilities are missing.
    unlock: Option<i32>,
    /// The total and the level Pathways must have.
    pathways: Option<(i64, u8)>,
}

fn judge(learner: &Learner, rules: &Rules) -> Verdict {
    let mut verdict = Verdict::default();
    match &learner.avatar {
        Some(avatar) => judge_avatar(learner, avatar, rules, &mut verdict),
        None if learner.done > 0 => {
            verdict.has_no_avatar = true;
            verdict.wrong.push(format!(
                "no avatar, must have one of level {} with {} XP",
                rewards::level_of(learner.done),
                rewards::worth(learner.done)
            ));
        }
        None => {}
    }
    judge_pathways(&learner.pathways, &mut verdict);
    verdict
}

fn judge_avatar(learner: &Learner, avatar: &Avatar, rules: &Rules, verdict: &mut Verdict) {
    let done = learner.done;
    let made = rewards::level_of(done);
    let most = rewards::most(done);
    let least = rewards::worth(done) - learner.in_part * rewards::worth(1);
    let level = avatar.level.max(made);
    let xp = if avatar.xp == 0 {
        // What the server gives whoever opens their page with no XP.
        rewards::worth(done)
    } else if avatar.level > made {
        avatar.xp
    } else {
        // The bonus comes with the level, unless that would be more than there is to earn.
        let with_bonus = avatar.xp + (made - avatar.level) * LEVEL_BONUS;
        let due = if with_bonus <= most.xp {
            with_bonus
        } else {
            avatar.xp
        };
        due.max(least)
    };
    let mut changed = |name: &str, has: i32, must: i32| {
        if has != must {
            verdict.wrong.push(format!("{name} {has}, must be {must}"));
            verdict.avatar = Some((level, xp));
        }
    };
    changed("level", avatar.level, level);
    changed("XP", avatar.xp, xp);
    if avatar.level > made {
        verdict.unsure.push(format!(
            "level {} with {} XP, though {done} finished activities make level {made}",
            avatar.level, avatar.xp
        ));
    } else if avatar.xp > most.xp {
        let more = format!(
            "{} XP, though {done} finished activities earn at most {}",
            avatar.xp, most.xp
        );
        verdict.unsure.push(more);
    }
    for (name, has, most) in [
        ("speed", avatar.speed, most.speed),
        ("control", avatar.control, most.control),
        ("focus", avatar.focus, most.focus),
    ] {
        if has > most {
            let more =
                format!("{name} {has}, though {done} finished activities earn at most {most}");
            verdict.unsure.push(more);
        }
    }

    let deserved = |level: i32| {
        rules.abilities.iter().filter(move |ability| {
            avatar.archetype.as_deref() == Some(ability.archetype.as_str())
                && ability.level <= level
        })
    };
    let has: HashSet<&str> = avatar.abilities.iter().map(String::as_str).collect();
    let missing = deserved(level)
        .filter(|a| !has.contains(a.id.as_str()))
        .count();
    if missing > 0 {
        verdict
            .wrong
            .push(format!("{missing} abilities of level {level} are missing"));
        verdict.unlock = Some(level);
    }
    let extra = has.len()
        - deserved(level)
            .filter(|a| has.contains(a.id.as_str()))
            .count();
    if extra > 0 {
        verdict.unsure.push(format!(
            "{extra} abilities of another specialty or a higher level"
        ));
    }
}

fn judge_pathways(pathways: &Pathways, verdict: &mut Verdict) {
    let must = |total: i64| (total, gamification::level(total));
    let earned = must(pathways.earned);
    let Some((total, level)) = pathways.stored else {
        if pathways.earned > 0 {
            verdict
                .wrong
                .push(format!("no Pathways total, must be {} XP", pathways.earned));
            verdict.pathways = Some(earned);
        }
        return;
    };
    let total = i64::from(total);
    let (total_due, level_due) = if total > pathways.earned {
        let more = format!(
            "Pathways total {total}, though the events are {} XP",
            pathways.earned
        );
        verdict.unsure.push(more);
        must(total)
    } else {
        earned
    };
    for (name, has, due) in [
        ("Pathways total", total, total_due),
        ("Pathways level", level.into(), level_due.into()),
    ] {
        if has != due {
            verdict.wrong.push(format!("{name} {has}, must be {due}"));
            verdict.pathways = Some((total_due, level_due));
        }
    }
}

/// Tells about every learner who differs, and with `repair` puts them right. Fails if anybody is left
/// who differs, or a game of the curriculum is not where it belongs.
pub async fn check(
    url: Option<&str>,
    repair: bool,
    mut say: impl FnMut(&str),
) -> Result<(), Refusal> {
    let could_not = |reason: String| Refusal {
        code: COULD_NOT_RUN,
        reason,
    };
    let broken = |e: sqlx::Error| could_not(e.to_string());
    let url = url.filter(|url| !js::trim(url).is_empty());
    let url = url.ok_or_else(|| could_not("DATABASE_URL is not set.".to_owned()))?;
    let mut db = connect(url).await.map_err(could_not)?;

    // One transaction, so that all of it is of the same moment.
    let mut tx = db
        .begin_with("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .await
        .map_err(broken)?;
    let missing = missing_games(&mut tx).await.map_err(broken)?;
    let rules = rules(&mut tx).await.map_err(broken)?;
    let learners = read(&mut tx, &rules, None).await.map_err(broken)?;
    tx.commit().await.map_err(broken)?;
    if missing.is_empty() {
        say("every game of the curriculum is in its place");
    } else {
        say(&format!(
            "missing, unpublished or misplaced games: {}",
            missing.join(", ")
        ));
    }
    let (mut wrong, mut repaired, mut unsure) = (0, 0, 0);
    for learner in &learners {
        let verdict = judge(learner, &rules);
        for (list, count, mark) in [
            (&verdict.wrong, &mut wrong, ""),
            (&verdict.unsure, &mut unsure, "cannot tell: "),
        ] {
            if !list.is_empty() {
                *count += 1;
                say(&format!("{}: {mark}{}", learner.id, list.join("; ")));
            }
        }
        if repair && !verdict.wrong.is_empty() {
            match put_right(&mut db, &rules, &learner.id).await {
                Ok(()) => repaired += 1,
                Err(e) => say(&format!("{}: not repaired: {e}", learner.id)),
            }
        }
    }
    say(&format!(
        "{} learners: {wrong} differ, {repaired} repaired; of {unsure} some of it cannot be told",
        learners.len()
    ));
    if wrong > repaired || !missing.is_empty() {
        return Err(Refusal {
            code: REFUSED,
            reason: format!(
                "{} learners differ, {} games are missing",
                wrong - repaired,
                missing.len()
            ),
        });
    }
    Ok(())
}

/// The games that are not published in the module that belongs to them (`verify-classroom.cjs`).
async fn missing_games(db: &mut PgConnection) -> Result<Vec<String>, sqlx::Error> {
    let core = [STEM_SET_1_IDS, STEM_SET_2_IDS, STEM_SET_3_IDS].concat();
    let core = core
        .into_iter()
        .map(|id| (id.to_owned(), format!("k2-stem-{id}")));
    let advanced = ADVANCED_ACTIVITIES.iter();
    let advanced = advanced.map(|game| (game.activity_id.to_owned(), game.slug.to_owned()));
    let (ids, slugs): (Vec<String>, Vec<String>) = core.chain(advanced).unzip();
    sqlx::query_scalar!(
        r#"SELECT g.id AS "id!" FROM unnest($1::text[], $2::text[]) WITH ORDINALITY AS g(id, slug, n)
           WHERE NOT EXISTS (
             SELECT 1 FROM "Activity" a JOIN "Lesson" l ON l.id = a."lessonId"
             JOIN "Unit" u ON u.id = l."unitId" JOIN "Module" m ON m.id = u."moduleId"
             WHERE a.id = g.id AND a.kind = 'INTERACT' AND m.published AND m.slug = g.slug)
           ORDER BY g.n"#,
        &ids,
        &slugs
    )
    .fetch_all(db)
    .await
}

async fn rules(db: &mut PgConnection) -> Result<Rules, sqlx::Error> {
    let abilities = sqlx::query_as!(
        Ability,
        r#"SELECT id, archetype::text AS "archetype!", "reqLevel" AS level FROM "Ability""#
    )
    .fetch_all(&mut *db)
    .await?;
    let listing =
        sqlx::query!(r#"SELECT id, content FROM "Activity" WHERE content LIKE '%"rounds"%'"#)
            .fetch_all(db)
            .await?;
    let in_rounds = listing.into_iter().filter_map(|activity| {
        (Declared::read(activity.content.as_deref()).rounds > 0).then_some(activity.id)
    });
    Ok(Rules {
        abilities,
        in_rounds: in_rounds.collect(),
    })
}

/// Everybody with an avatar, a finished activity or XP in Pathways; or one of them.
async fn read(
    db: &mut PgConnection,
    rules: &Rules,
    only: Option<&str>,
) -> Result<Vec<Learner>, sqlx::Error> {
    let rows = sqlx::query!(
        r#"SELECT u.id, done.n AS "done!", done.part AS "part!", a.id AS "avatar?",
                  CASE WHEN a.stage::text = $3 THEN a.archetype::text END AS archetype,
                  a.level AS "level?", a.xp AS "xp?", a.speed AS "speed?", a.control AS "control?",
                  a.focus AS "focus?",
                  ARRAY(SELECT "abilityId" FROM "UnlockedAbility"
                        WHERE "avatarId" = a.id) AS "abilities!",
                  earned.xp AS "earned!", g."totalXp" AS "total?", g."currentLevel" AS "stored_level?"
           FROM "User" u
           CROSS JOIN LATERAL (
             SELECT count(*)::int AS n,
                    (count(*) FILTER (WHERE p."activityId" = ANY($2) OR NOT EXISTS (
                       SELECT 1 FROM "Activity" WHERE id = p."activityId")))::int AS part
             FROM "Progress" p
             WHERE p."studentId" = u.id AND p.status = 'COMPLETED'
               AND p."activityId" <> 'great-work') done
           CROSS JOIN LATERAL (
             SELECT COALESCE(sum(amount), 0)::bigint AS xp FROM "PathwayXpEvent"
             WHERE "userId" = u.id) earned
           LEFT JOIN "Avatar" a ON a."studentId" = u.id
           LEFT JOIN "PathwayGamification" g ON g."userId" = u.id
           WHERE ($1::text IS NULL OR u.id = $1)
             AND (a.id IS NOT NULL OR done.n > 0 OR g."userId" IS NOT NULL OR earned.xp <> 0)
           ORDER BY u.id"#,
        only,
        &rules.in_rounds,
        SPECIALIZED
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| Learner {
            avatar: (|| {
                Some(Avatar {
                    id: row.avatar?,
                    archetype: row.archetype,
                    level: row.level?,
                    xp: row.xp?,
                    speed: row.speed?,
                    control: row.control?,
                    focus: row.focus?,
                    abilities: row.abilities,
                })
            })(),
            id: row.id,
            done: row.done,
            in_part: row.part,
            pathways: Pathways {
                earned: row.earned,
                stored: row.total.zip(row.stored_level),
            },
        })
        .collect())
}

/// Takes the locks of a finish in their order, reads again what may have changed since, and writes
/// what must be. Whoever finishes something meanwhile waits, and is paid on top of it.
async fn put_right(db: &mut PgConnection, rules: &Rules, id: &str) -> Result<(), sqlx::Error> {
    let mut tx = db.begin().await?;
    sqlx::query!(
        r#"SELECT 1 AS one FROM "Progress" WHERE "studentId" = $1 ORDER BY id FOR UPDATE"#,
        id
    )
    .fetch_all(&mut *tx)
    .await?;
    sqlx::query!(
        r#"SELECT 1 AS one FROM "Avatar" WHERE "studentId" = $1 FOR UPDATE"#,
        id
    )
    .fetch_optional(&mut *tx)
    .await?;
    sqlx::query!(
        r#"SELECT 1 AS one FROM "PathwayGamification" WHERE "userId" = $1 FOR UPDATE"#,
        id
    )
    .fetch_optional(&mut *tx)
    .await?;
    for learner in read(&mut tx, rules, Some(id)).await? {
        let verdict = judge(&learner, rules);
        if verdict.has_no_avatar {
            rewards::new_avatar(&mut *tx, id).await?;
        }
        if let Some((level, xp)) = verdict.avatar {
            sqlx::query!(
                r#"UPDATE "Avatar" SET level = $2, xp = $3 WHERE "studentId" = $1"#,
                id,
                level,
                xp
            )
            .execute(&mut *tx)
            .await?;
        }
        if let (Some(level), Some(avatar)) = (verdict.unlock, &learner.avatar) {
            let archetype = avatar.archetype.as_deref().unwrap_or_default();
            rewards::unlock(&mut tx, &avatar.id, archetype, level).await?;
        }
        if let Some((total, level)) = verdict.pathways {
            sqlx::query!(
                r#"INSERT INTO "PathwayGamification" ("userId", "totalXp", "currentLevel", "updatedAt")
                   VALUES ($1, $2::bigint::int, $3, $4)
                   ON CONFLICT ("userId") DO UPDATE
                   SET "totalXp" = EXCLUDED."totalXp", "currentLevel" = EXCLUDED."currentLevel",
                       "updatedAt" = EXCLUDED."updatedAt""#,
                id,
                total,
                i32::from(level),
                Date::now() as Date
            )
            .execute(&mut *tx)
            .await?;
        }
    }
    tx.commit().await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn learner(done: i32, level: i32, xp: i32) -> Learner {
        Learner {
            done,
            avatar: Some(Avatar {
                level,
                xp,
                ..Avatar::default()
            }),
            ..Learner::default()
        }
    }

    fn avatar_of(learner: &Learner) -> (Option<(i32, i32)>, bool) {
        let verdict = judge(learner, &Rules::default());
        assert_eq!(verdict.avatar.is_some(), !verdict.wrong.is_empty());
        (verdict.avatar, !verdict.unsure.is_empty())
    }

    #[test]
    fn an_avatar_has_what_its_activities_are_worth() {
        for (done, level, xp, must, is_unsure) in [
            // As every play leaves it, for a young and for an older learner.
            (0, 1, 0, None, false),
            (1, 1, 50, None, false),
            (4, 3, 400, None, false),
            (4, 3, 440, None, false),
            (4, 3, 425, None, false),
            // A level that was lost took its bonus with it.
            (4, 2, 300, Some((3, 400)), false),
            (4, 2, 340, Some((3, 440)), false),
            (4, 1, 200, Some((3, 400)), false),
            // The XP were kept: the bonus is there already.
            (4, 2, 400, Some((3, 400)), false),
            (4, 3, 399, Some((3, 400)), false),
            (3, 2, 0, Some((2, 250)), false),
            // More than there was to earn stays, and only the level that is behind changes.
            (4, 3, 441, None, true),
            (4, 1, 900, Some((3, 900)), true),
            (5, 5, 650, None, true),
            (0, 5, 0, None, true),
            // No XP at all is what the server itself puts right, whatever the level is.
            (3, 5, 0, Some((5, 250)), true),
        ] {
            let found = avatar_of(&learner(done, level, xp));
            assert_eq!(
                found,
                (must, is_unsure),
                "{done} done, level {level}, {xp} XP"
            );
        }
    }

    #[test]
    fn a_game_with_rounds_may_have_paid_less() {
        let mut some = learner(4, 3, 210);
        some.in_part = 4;
        assert_eq!(avatar_of(&some), (None, false));
        some.in_part = 1;
        assert_eq!(avatar_of(&some), (Some((3, 350)), false));
        some.in_part = 4;
        some.avatar.as_mut().expect("an avatar").xp = 0;
        assert_eq!(avatar_of(&some), (Some((3, 400)), false));
    }

    #[test]
    fn whoever_finished_something_has_an_avatar() {
        let none = |done| Learner {
            done,
            ..Learner::default()
        };
        assert_eq!(judge(&none(0), &Rules::default()), Verdict::default());
        assert!(judge(&none(1), &Rules::default()).has_no_avatar);
    }

    #[test]
    fn a_stat_can_only_be_too_high() {
        let mut fast = learner(2, 2, 200);
        let avatar = fast.avatar.as_mut().unwrap();
        (avatar.speed, avatar.control, avatar.focus) = (6, 6, 4);
        assert_eq!(avatar_of(&fast), (None, false));
        fast.avatar.as_mut().unwrap().focus = 5;
        assert_eq!(avatar_of(&fast), (None, true));
    }

    #[test]
    fn a_specialty_has_its_abilities_up_to_the_level() {
        let ability = |id: &str, archetype: &str, level| Ability {
            id: id.to_owned(),
            archetype: archetype.to_owned(),
            level,
        };
        let rules = Rules {
            abilities: vec![
                ability("a1", "AI", 1),
                ability("a3", "AI", 3),
                ability("q1", "QUANTUM", 1),
            ],
            ..Rules::default()
        };
        let with = |archetype: Option<&str>, done, level, xp, has: &[&str]| {
            let mut some = learner(done, level, xp);
            let avatar = some.avatar.as_mut().unwrap();
            avatar.archetype = archetype.map(str::to_owned);
            avatar.abilities = has.iter().map(|id| (*id).to_owned()).collect();
            let verdict = judge(&some, &rules);
            (verdict.unlock, !verdict.unsure.is_empty())
        };
        assert_eq!(with(Some("AI"), 2, 2, 200, &["a1"]), (None, false));
        assert_eq!(with(Some("AI"), 2, 2, 200, &[]), (Some(2), false));
        // The level it is about to get counts.
        assert_eq!(with(Some("AI"), 4, 2, 300, &["a1"]), (Some(3), false));
        assert_eq!(with(Some("AI"), 2, 2, 200, &["a1", "a3"]), (None, true));
        assert_eq!(with(Some("AI"), 2, 2, 200, &["a1", "q1"]), (None, true));
        assert_eq!(with(None, 2, 2, 200, &["a1"]), (None, true));
        assert_eq!(with(None, 2, 2, 200, &[]), (None, false));
    }

    #[test]
    fn pathways_has_the_sum_of_its_events() {
        for (earned, stored, must, is_unsure) in [
            (0, None, None, false),
            (60, None, Some((60, 2)), false),
            (60, Some((60, 2)), None, false),
            (60, Some((50, 2)), Some((60, 2)), false),
            (60, Some((60, 1)), Some((60, 2)), false),
            // Never less than a learner was shown.
            (60, Some((160, 4)), None, true),
            (60, Some((160, 2)), Some((160, 4)), true),
            (0, Some((0, 1)), None, false),
        ] {
            let mut verdict = Verdict::default();
            judge_pathways(&Pathways { earned, stored }, &mut verdict);
            let found = (verdict.pathways, !verdict.unsure.is_empty());
            assert_eq!(found, (must, is_unsure), "{earned} {stored:?}");
        }
    }
}
