//! What an act of a learner earns: XP, levels, badges, the streak and the goals
//! of the day (`backend/src/services/gamification.ts`).
//!
//! An act is played in memory, on what one statement read, in the order in which
//! Node writes each step; one more statement stores where that led. It stores
//! all of it, and only if nobody else changed the learner in between: otherwise
//! [`play`] reads again and plays the same act on what is there now. So two acts
//! at once are both paid, and what is paid once is not paid twice.

use serde::Serialize;

use super::gamification::{Tier, badge, level, tier};
use crate::auth::User;
use crate::db::{Date, Db, Json, cuid};
use crate::http::reply::Stop;
use crate::js::{self, Js, Obj};

pub mod xp {
    //! `XP_AWARDS`: what an act is worth beside a badge's or a challenge's own.
    pub const SECTION: i32 = 10;
    pub const QUIZ: i32 = 25;
    pub const HOMEWORK: i32 = 30;
    pub const MODULE: i32 = 50;
    pub const LAB: i32 = 20;
    pub const LAB_HIGH_SCORE: i32 = 30;
    pub const ALL_GOALS: i32 = 25;
    pub const WEEK_STREAK: i32 = 50;
    pub const MONTH_STREAK: i32 = 200;
}

/// How often an act is played again because another one was faster. Each round
/// that fails is one that somebody else finished, and no more run at once than
/// the pool has connections.
const ATTEMPTS: u32 = 20;

const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// A freeze comes back a week after the last one did.
const FREEZE_DAYS: i64 = 7;
/// A freeze carries a streak over one missed day, not over more.
const FREEZE_GAP: i64 = 2;

/// `division_by_zero`, by which a statement takes itself back.
const DIVIDED_BY_ZERO: &str = "22012";

/// The XP events that are paid once besides the act's own.
const STREAK_BONUS: &str = "streak_bonus";
/// The source of the XP for a challenge. With it as the act, all solves are read.
pub const SOLVE: &str = "ctf_solve";

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "XpAward"))]
pub struct Award {
    amount: i32,
    newTotal: i32,
    pub newLevel: i32,
    pub leveledUp: bool,
    pub tier: Tier,
    /// Node has never filled it.
    newBadges: [(); 0],
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "BadgeAward"))]
pub struct Earned {
    slug: &'static str,
    name: &'static str,
    description: &'static str,
    icon: &'static str,
    award: Award,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "StreakActivity"))]
pub struct Activity {
    pub streak: i32,
    pub longestStreak: i32,
    pub freezeUsed: bool,
    pub milestoneBadges: Vec<Earned>,
}

/// `GamificationSideEffects`.
#[derive(Debug, Default, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "WorkRewards"))]
pub struct Effects {
    pub award: Option<Award>,
    pub badges: Vec<Earned>,
    pub moduleCompleted: bool,
}

/// What Node would throw in the middle of an act: what came before it stays.
#[derive(Debug)]
pub struct Broken(&'static str);

/// The row of `PathwayGamification`.
#[derive(Clone, Debug, PartialEq)]
pub struct Standing {
    pub totalXp: i32,
    pub currentLevel: i32,
    pub currentStreak: i32,
    pub longestStreak: i32,
    pub lastActiveDate: Option<Date>,
    pub freezes: i32,
    pub freezesUsed: i32,
    pub lastFreezeRefresh: Option<Date>,
}

impl Default for Standing {
    fn default() -> Self {
        Self {
            totalXp: 0,
            currentLevel: 1,
            currentStreak: 0,
            longestStreak: 0,
            lastActiveDate: None,
            freezes: 1,
            freezesUsed: 0,
            lastFreezeRefresh: None,
        }
    }
}

/// Today's row of `PathwayDailyGoal`.
#[derive(Clone, Debug, PartialEq)]
pub struct Goals {
    pub list: Js,
    pub allComplete: bool,
    pub bonusAwarded: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Goal {
    Section,
    /// A lab, a quiz or a challenge.
    Lab,
    Xp,
}

impl Goal {
    fn slug(self) -> &'static str {
        match self {
            Self::Section => "complete_section",
            Self::Lab => "try_lab_or_quiz",
            Self::Xp => "earn_xp",
        }
    }
}

/// The goals of a day that nobody has begun, by the level the learner chose.
pub fn targets(level: Option<&str>) -> Js {
    let goals: &[(Goal, &str, i32)] = match level {
        Some("light") => &[
            (Goal::Section, "Complete 1 section", 1),
            (Goal::Xp, "Earn 30 XP", 30),
        ],
        Some("heavy") => &[
            (Goal::Section, "Complete 2 sections", 2),
            (Goal::Xp, "Earn 100 XP", 100),
            (Goal::Lab, "Try 1 lab or challenge", 1),
        ],
        _ => &[
            (Goal::Section, "Complete 1 section", 1),
            (Goal::Xp, "Earn 50 XP", 50),
            (Goal::Lab, "Try 1 lab or quiz", 1),
        ],
    };
    let list = goals.iter().map(|&(goal, label, target)| {
        let fields: [(&str, Js); 5] = [
            ("slug", goal.slug().into()),
            ("label", label.into()),
            ("target", target.into()),
            ("current", 0.into()),
            ("completed", false.into()),
        ];
        Js::from(fields.into_iter().collect::<Obj>())
    });
    Js::from(list.collect::<Vec<_>>())
}

#[derive(Debug, PartialEq)]
struct Event {
    amount: i32,
    source: &'static str,
    about: String,
    metadata: Js,
}

/// A learner as one statement read them, and as the act leaves them.
#[derive(Debug)]
pub struct Player {
    pub user: User,
    pub now: Date,
    /// An act that is paid once: the source and the reference of its event.
    pub once: Option<(&'static str, String)>,
    /// That event is there already.
    pub paid: bool,
    /// The streaks whose bonus was paid.
    pub streaks: Vec<String>,
    pub badges: Vec<String>,
    /// The category of each challenge the learner solved, for an act that is one.
    pub solves: Vec<String>,
    pub level: Option<String>,
    pub read: (Option<Standing>, Option<Goals>),
    pub standing: Standing,
    pub goals: Option<Goals>,
    events: Vec<Event>,
    earned: Vec<(&'static str, Js)>,
    /// A milestone that the act completes.
    pub completes: Option<String>,
}

/// Midnight in UTC before the moment.
pub fn day(at: Date) -> Date {
    Date::from_ms(at.ms().div_euclid(DAY_MS) * DAY_MS)
}

fn days_between(from: Date, to: Date) -> i64 {
    (day(to).ms() - day(from).ms()) / DAY_MS
}

/// `query!` for one row about the learner: the rows an act writes, then
/// [`Player`]'s columns. The texts are more CTEs, columns and joins; `me` is the
/// account, and nobody if the session has ended. `$1` to `$4` are the session,
/// `$5` is today and `$6` and `$7` are what is paid once.
macro_rules! player_row {
    ($acts:tt, $columns:tt, $joins:tt, $user:expr, $settled:expr, $today:expr, $once:expr
     $(, $arg:expr)* $(,)?) => {
        sqlx::query!(
            r#"WITH me AS MATERIALIZED (
                 SELECT id FROM "User"
                 WHERE id = $1 AND ($4 OR (role = $2 AND "sessionVersion" = $3)))"#
                + $acts
                + " SELECT "
                + $columns
                + r#" g."totalXp" AS "totalXp?", g."currentLevel" AS "currentLevel?",
                      g."currentStreak" AS "currentStreak?", g."longestStreak" AS "longestStreak?",
                      g."lastActiveDate" AS "lastActiveDate?: Date",
                      g."streakFreezesAvailable" AS "freezes?",
                      g."streakFreezesUsedThisWeek" AS "freezesUsed?",
                      g."lastFreezeRefresh" AS "lastFreezeRefresh?: Date",
                      d.goals::text AS "goals?: Json", d."allComplete" AS "allComplete?",
                      d."bonusAwarded" AS "bonusAwarded?",
                      (SELECT "dailyGoalLevel" FROM "PathwayOnboarding"
                       WHERE "userId" = me.id) AS "goalLevel?",
                      EXISTS (SELECT 1 FROM "PathwayXpEvent"
                              WHERE "userId" = me.id AND source = $6 AND "sourceRefId" = $7) AS "paid!",
                      ARRAY(SELECT "sourceRefId" FROM "PathwayXpEvent"
                            WHERE "userId" = me.id AND source = 'streak_bonus'
                              AND "sourceRefId" IS NOT NULL) AS "streaks!",
                      ARRAY(SELECT slug FROM "PathwayBadge" WHERE "userId" = me.id) AS "badges!",
                      ARRAY(SELECT category FROM "PathwayCtfSolve"
                            WHERE "userId" = me.id AND $6 = 'ctf_solve') AS "solves!"
               FROM me
               LEFT JOIN "PathwayGamification" g ON g."userId" = me.id
               LEFT JOIN "PathwayDailyGoal" d ON d."userId" = me.id AND d.date = $5 "#
                + $joins,
            $user.id,
            $user.role.as_str(),
            $user.version,
            $settled,
            $today,
            $once.map(|(source, _): (&'static str, &str)| source),
            $once.map(|(_, about): (&'static str, &str)| about),
            $($arg),*
        )
    };
}
pub(crate) use player_row;

/// The [`Player`] of such a row.
macro_rules! player_of {
    ($row:expr, $user:expr, $now:expr, $once:expr) => {{
        use $crate::services::player::{Goals, Player, Standing};
        let row = &mut $row;
        let standing = row.totalXp.map(|totalXp| Standing {
            totalXp,
            currentLevel: row.currentLevel.unwrap_or(1),
            currentStreak: row.currentStreak.unwrap_or_default(),
            longestStreak: row.longestStreak.unwrap_or_default(),
            lastActiveDate: row.lastActiveDate,
            freezes: row.freezes.unwrap_or_default(),
            freezesUsed: row.freezesUsed.unwrap_or_default(),
            lastFreezeRefresh: row.lastFreezeRefresh,
        });
        let goals = row.goals.take().map(|list| Goals {
            list: list.value(),
            allComplete: row.allComplete.unwrap_or_default(),
            bonusAwarded: row.bonusAwarded.unwrap_or_default(),
        });
        let mut player = Player::new(&$user, $now, $once);
        player.paid = row.paid;
        player.streaks = std::mem::take(&mut row.streaks);
        player.badges = std::mem::take(&mut row.badges);
        player.solves = std::mem::take(&mut row.solves);
        player.level = row.goalLevel.take();
        player.standing = standing.clone().unwrap_or_default();
        player.goals = goals.clone();
        player.read = (standing, goals);
        player
    }};
}
pub(crate) use player_of;

impl Player {
    pub fn new(user: &User, now: Date, once: Option<(&'static str, &str)>) -> Self {
        Self {
            user: user.clone(),
            now,
            once: once.map(|(source, about)| (source, about.to_owned())),
            paid: false,
            streaks: Vec::new(),
            badges: Vec::new(),
            solves: Vec::new(),
            level: None,
            read: (None, None),
            standing: Standing::default(),
            goals: None,
            events: Vec::new(),
            earned: Vec::new(),
            completes: None,
        }
    }

    pub fn award(
        &mut self,
        amount: i32,
        source: &'static str,
        about: &str,
        metadata: Js,
    ) -> Result<Award, Broken> {
        self.events.push(Event {
            amount,
            source,
            about: about.to_owned(),
            metadata,
        });
        let before = self.standing.currentLevel;
        let total = self.standing.totalXp.checked_add(amount);
        let newTotal = total.ok_or(Broken("more XP than the column holds"))?;
        let newLevel = level(newTotal.into()).into();
        self.standing.totalXp = newTotal;
        self.standing.currentLevel = newLevel;
        self.advance(Goal::Xp, amount)?;
        Ok(Award {
            amount,
            newTotal,
            newLevel,
            leveledUp: newLevel > before,
            tier: tier(newLevel),
            newBadges: [],
        })
    }

    /// The award for [`Player::once`], unless it was paid.
    pub fn award_once(&mut self, amount: i32, metadata: Js) -> Result<Option<Award>, Broken> {
        let Some((source, about)) = self.once.clone().filter(|_| !self.paid) else {
            return Ok(None);
        };
        self.paid = true;
        self.award(amount, source, &about, metadata).map(Some)
    }

    /// The badge and its XP, unless the learner has it.
    pub fn earn(&mut self, slug: &str, metadata: Js) -> Result<Option<Earned>, Broken> {
        let Some(badge) = badge(slug).filter(|_| !self.badges.iter().any(|has| has == slug)) else {
            return Ok(None);
        };
        self.badges.push(slug.to_owned());
        self.earned.push((&badge.slug, metadata));
        let named = about([("badgeName", badge.name.as_str().into())]);
        let award = self.award(badge.xp, "badge_earned", slug, named)?;
        Ok(Some(Earned {
            slug: &badge.slug,
            name: &badge.name,
            description: &badge.description,
            icon: &badge.icon,
            award,
        }))
    }

    /// Counts towards a goal of the day. All of them done earn a bonus, once.
    pub fn advance(&mut self, goal: Goal, by: i32) -> Result<(), Broken> {
        let level = self.level.as_deref();
        let today = self.goals.get_or_insert_with(|| Goals {
            list: targets(level),
            allComplete: false,
            bonusAwarded: false,
        });
        let list = today.list.as_arr();
        let list = list.ok_or(Broken("the goals of the day are no list"))?;
        let mut changed = false;
        // Whatever an operator wrote there is treated as Node does: `{ ...g }`.
        let mut list: Vec<Obj> = list
            .iter()
            .map(|goal| goal.as_obj().cloned().unwrap_or_else(Obj::new))
            .collect();
        let done = |goal: &Obj| goal.get("completed").is_some_and(Js::truthy);
        for item in &mut list {
            if done(item) || item.get("slug").and_then(Js::as_str) != Some(goal.slug()) {
                continue;
            }
            let had = js::to_number(item.get("current")).unwrap_or(f64::NAN);
            let current = had + f64::from(by);
            item.set("current", current);
            if js::to_number(item.get("target")).is_some_and(|target| current >= target) {
                item.set("completed", true);
            }
            changed = true;
        }
        if !changed {
            return Ok(());
        }
        today.allComplete = list.iter().all(done);
        today.list = Js::from(list.into_iter().map(Js::from).collect::<Vec<_>>());
        if today.allComplete && !today.bonusAwarded {
            today.bonusAwarded = true;
            self.award(xp::ALL_GOALS, "daily_goal", "all_complete", Js::Null)?;
        }
        Ok(())
    }

    /// `recordActivity`: the learner was here today. Once a day it lengthens the
    /// streak, or ends it.
    pub fn be_active(&mut self) -> Result<Activity, Broken> {
        let today = day(self.now);
        let now = &mut self.standing;
        let refreshed = now.lastFreezeRefresh;
        if refreshed.is_none_or(|at| days_between(at, today) >= FREEZE_DAYS) {
            now.freezes = now.freezes.max(1);
            now.freezesUsed = 0;
            now.lastFreezeRefresh = Some(today);
        }
        let gap = now.lastActiveDate.map(|at| days_between(at, today));
        let frozen = gap == Some(FREEZE_GAP) && now.freezes > 0;
        if gap == Some(0) || frozen {
            if frozen {
                now.freezes -= 1;
                now.freezesUsed += 1;
                now.lastActiveDate = Some(today);
            }
            return Ok(Activity {
                streak: now.currentStreak,
                longestStreak: now.longestStreak,
                freezeUsed: frozen,
                milestoneBadges: Vec::new(),
            });
        }
        let streak = if gap == Some(1) {
            now.currentStreak.saturating_add(1)
        } else {
            1
        };
        now.currentStreak = streak;
        now.longestStreak = now.longestStreak.max(streak);
        now.lastActiveDate = Some(today);
        let longestStreak = now.longestStreak;
        let badge = match streak {
            3 => self.earn("streak_starter", Js::Null)?,
            7 => {
                self.award_streak(xp::WEEK_STREAK, "7-day")?;
                self.earn("streak_warrior", Js::Null)?
            }
            30 => {
                self.award_streak(xp::MONTH_STREAK, "30-day")?;
                self.earn("streak_legend", Js::Null)?
            }
            _ => None,
        };
        Ok(Activity {
            streak,
            longestStreak,
            freezeUsed: false,
            milestoneBadges: badge.into_iter().collect(),
        })
    }

    fn award_streak(&mut self, amount: i32, days: &str) -> Result<(), Broken> {
        if !self.streaks.iter().any(|paid| paid == days) {
            self.streaks.push(days.to_owned());
            self.award(amount, STREAK_BONUS, days, Js::Null)?;
        }
        Ok(())
    }

    /// Reads the learner again, for the same act. The session was confirmed.
    async fn reload(&self, db: &Db) -> Result<Self, sqlx::Error> {
        let once = self.once.as_ref();
        let once = once.map(|(source, about)| (*source, about.as_str()));
        let today = self.now.0.date();
        let mut row = player_row!("", "", "", self.user, true, today, once)
            .fetch_one(db)
            .await?;
        Ok(player_of!(row, self.user, self.now, once))
    }

    /// Stores what the act changed. `false`: somebody changed the learner since
    /// they were read, and nothing is stored.
    async fn save(&self, db: &Db) -> Result<bool, sqlx::Error> {
        let (stood, had) = (self.read.0.as_ref(), self.read.1.as_ref());
        let moved = stood != Some(&self.standing) && (stood.is_some() || self.has_acted());
        let goals = self.goals.as_ref().filter(|now| had != Some(now));
        if !moved && goals.is_none() && self.events.is_empty() && self.completes.is_none() {
            return Ok(true);
        }
        let was = stood.cloned().unwrap_or_default();
        let (now, events) = (&self.standing, &self.events);
        let json = |value: &Js| js::stringify_string(value);
        // Where one of the first two finds another row than was read, the
        // division fails and takes back what the statement did so far.
        let saved = sqlx::query_scalar!(
            r#"WITH standing AS (
                 INSERT INTO "PathwayGamification" AS g
                   ("userId", "totalXp", "currentLevel", "currentStreak", "longestStreak",
                    "lastActiveDate", "streakFreezesAvailable", "streakFreezesUsedThisWeek",
                    "lastFreezeRefresh", "updatedAt")
                 SELECT $1, $3, $4, $5, $6, $7, $8, $9, $10, $2 WHERE $11
                 ON CONFLICT ("userId") DO UPDATE
                 SET "totalXp" = $3, "currentLevel" = $4, "currentStreak" = $5, "longestStreak" = $6,
                     "lastActiveDate" = $7, "streakFreezesAvailable" = $8,
                     "streakFreezesUsedThisWeek" = $9, "lastFreezeRefresh" = $10, "updatedAt" = $2
                 WHERE $12 AND g."totalXp" = $13 AND g."currentStreak" = $14
                   AND g."lastActiveDate" IS NOT DISTINCT FROM $15
                   AND g."streakFreezesAvailable" = $16
                   AND g."lastFreezeRefresh" IS NOT DISTINCT FROM $17
                 RETURNING 1
               ), goals AS (
                 INSERT INTO "PathwayDailyGoal" AS d
                   (id, "userId", date, goals, "allComplete", "bonusAwarded", "createdAt", "updatedAt")
                 SELECT $18, $1, $19, $20::text::jsonb, $21, $22, $2, $2 WHERE $20::text IS NOT NULL
                 ON CONFLICT ("userId", date) DO UPDATE
                 SET goals = $20::text::jsonb, "allComplete" = $21, "bonusAwarded" = $22,
                     "updatedAt" = $2
                 WHERE d.goals = $23::text::jsonb AND d."bonusAwarded" = $24
                 RETURNING 1
               ), paid AS (
                 INSERT INTO "PathwayXpEvent"
                   (id, "userId", amount, source, "sourceRefId", metadata, "createdAt")
                 SELECT id, $1, amount, source, about, metadata::jsonb, $2
                 FROM unnest($25::text[], $26::int[], $27::text[], $28::text[], $29::text[])
                   WITH ORDINALITY AS e (id, amount, source, about, metadata, n)
                 ORDER BY n
               ), earned AS (
                 INSERT INTO "PathwayBadge" (id, "userId", slug, metadata, "earnedAt")
                 SELECT id, $1, slug, metadata::jsonb, $2
                 FROM unnest($30::text[], $31::text[], $32::text[])
                   WITH ORDINALITY AS b (id, slug, metadata, n)
                 ORDER BY n
               ), completed AS (
                 UPDATE "PathwayMilestone"
                 SET status = 'completed', "completedAt" = $2, "updatedAt" = $2 WHERE id = $33
               )
               SELECT 1 / CASE WHEN (SELECT count(*) FROM standing) = $11::bool::int
                                AND (SELECT count(*) FROM goals) = ($20::text IS NOT NULL)::int
                                AND ($34::bigint IS NULL OR $34 = (
                                  SELECT count(*) FROM "PathwayCtfSolve" WHERE "userId" = $1))
                               THEN 1 ELSE 0 END AS "saved!""#,
            self.user.id,
            self.now.0,
            now.totalXp,
            now.currentLevel,
            now.currentStreak,
            now.longestStreak,
            now.lastActiveDate.map(|at| at.0),
            now.freezes,
            now.freezesUsed,
            now.lastFreezeRefresh.map(|at| at.0),
            moved,
            stood.is_some(),
            was.totalXp,
            was.currentStreak,
            was.lastActiveDate.map(|at| at.0),
            was.freezes,
            was.lastFreezeRefresh.map(|at| at.0),
            cuid(),
            self.now.0.date(),
            goals.map(|goals| json(&goals.list)),
            goals.is_some_and(|goals| goals.allComplete),
            goals.is_some_and(|goals| goals.bonusAwarded),
            had.map(|goals| json(&goals.list)),
            had.is_some_and(|goals| goals.bonusAwarded),
            &events.iter().map(|_| cuid()).collect::<Vec<_>>(),
            &events.iter().map(|e| e.amount).collect::<Vec<_>>(),
            &events.iter().map(|e| e.source.to_owned()).collect::<Vec<_>>(),
            &events.iter().map(|e| e.about.clone()).collect::<Vec<_>>(),
            &events.iter().map(|e| json(&e.metadata)).collect::<Vec<_>>(),
            &self.earned.iter().map(|_| cuid()).collect::<Vec<_>>(),
            &self.earned.iter().map(|(slug, _)| (*slug).to_owned()).collect::<Vec<_>>(),
            &self.earned.iter().map(|(_, about)| json(about)).collect::<Vec<_>>(),
            self.completes,
            self.once
                .as_ref()
                .filter(|(source, _)| *source == SOLVE)
                .map(|_| i64::try_from(self.solves.len()).unwrap_or(i64::MAX)),
        )
        .fetch_one(db)
        .await;
        match saved {
            Ok(_) => Ok(true),
            Err(sqlx::Error::Database(cause))
                if cause.code().as_deref() == Some(DIVIDED_BY_ZERO)
                    || cause.is_unique_violation() =>
            {
                Ok(false)
            }
            Err(cause) => Err(cause),
        }
    }

    /// Whether Node would have made the learner's row by now.
    fn has_acted(&self) -> bool {
        !self.events.is_empty() || self.standing != Standing::default()
    }
}

/// Plays an act and stores what it earned. `act` may run more than once, each
/// time on a learner as they are.
pub async fn play<T>(
    db: &Db,
    mut player: Player,
    act: impl Fn(&mut Player) -> Result<T, Broken>,
) -> Result<T, Stop> {
    for _ in 0..ATTEMPTS {
        let done = act(&mut player);
        if player.save(db).await? {
            return done.map_err(|Broken(why)| Stop::Unexpected(why.to_owned()));
        }
        player = player.reload(db).await?;
    }
    Err(Stop::Unexpected(format!(
        "others changed the learner {ATTEMPTS} times"
    )))
}

/// The metadata of an event or a badge.
pub fn about<const N: usize>(fields: [(&str, Js); N]) -> Js {
    fields.into_iter().collect::<Obj>().into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::Role;

    const NOW: i64 = 1_798_508_011_007;

    fn ago(days: i64) -> Option<Date> {
        Some(day(Date::from_ms(NOW - days * DAY_MS)))
    }

    /// Someone who was last here some days ago, and has a freeze or not.
    fn player(days: i64, streak: i32, freezes: i32) -> Player {
        let user = User {
            id: "px".to_owned(),
            role: Role::Student,
            auth: None,
            version: 0,
        };
        let mut player = Player::new(&user, Date::from_ms(NOW), None);
        player.standing = Standing {
            currentStreak: streak,
            longestStreak: 9,
            lastActiveDate: ago(days),
            freezes,
            lastFreezeRefresh: ago(1),
            ..Standing::default()
        };
        player
    }

    fn paid(player: &Player) -> Vec<(i32, &str)> {
        let events = player.events.iter();
        events.map(|e| (e.amount, e.about.as_str())).collect()
    }

    #[test]
    fn a_streak_grows_by_the_day_and_ends_after_a_gap() -> Result<(), Broken> {
        for (days, freezes, streak, left) in [
            (0, 1, 5, 1),
            (1, 1, 6, 1),
            (2, 1, 5, 0),
            (2, 0, 1, 0),
            (3, 1, 1, 1),
            (-1, 1, 1, 1),
        ] {
            let mut player = player(days, 5, freezes);
            let seen = player.be_active()?;
            assert_eq!((seen.streak, seen.longestStreak), (streak, 9), "{days}");
            assert_eq!(seen.freezeUsed, freezes > left);
            assert_eq!(player.standing.freezes, left);
            assert_eq!(player.standing.lastActiveDate, ago(0));
            assert!(player.events.is_empty());
        }
        Ok(())
    }

    #[test]
    fn a_freeze_comes_back_after_a_week_and_can_be_used_at_once() -> Result<(), Broken> {
        for (days, frozen) in [(6, false), (7, true)] {
            let mut player = player(2, 5, 0);
            player.standing.lastFreezeRefresh = ago(days);
            assert_eq!(player.be_active()?.freezeUsed, frozen, "{days}");
        }
        let mut new = player(0, 0, 1);
        new.standing = Standing::default();
        assert_eq!(new.be_active()?.streak, 1);
        assert_eq!(new.standing.lastFreezeRefresh, ago(0));
        Ok(())
    }

    #[test]
    fn a_long_streak_earns_a_badge_and_a_bonus_once() -> Result<(), Broken> {
        for (before, events) in [
            (2, vec![(30, "streak_starter")]),
            (3, vec![]),
            (6, vec![(50, "7-day"), (100, "streak_warrior")]),
            (29, vec![(200, "30-day"), (500, "streak_legend")]),
        ] {
            let mut first = player(1, before, 1);
            // The day has no goals that the XP could complete.
            first.goals = Some(Goals {
                list: Js::Arr(Vec::new()),
                allComplete: false,
                bonusAwarded: false,
            });
            first.be_active()?;
            let known = |slug: &str| badge(slug).map(|badge| badge.xp);
            let want: Vec<_> = events
                .iter()
                .map(|&(xp, about)| (known(about).unwrap_or(xp), about))
                .collect();
            assert_eq!(paid(&first), want, "{before}");
            let mut again = player(1, before, 1);
            again.badges = first.badges;
            again.streaks = first.streaks;
            again.be_active()?;
            assert!(again.events.is_empty());
        }
        Ok(())
    }

    #[test]
    fn all_goals_done_earn_a_bonus_once() -> Result<(), Broken> {
        let mut player = player(0, 1, 1);
        player.level = Some("light".to_owned());
        player.advance(Goal::Lab, 1)?;
        player.advance(Goal::Section, 1)?;
        player.award(29, "section", "m", Js::Null)?;
        assert_eq!(paid(&player), [(29, "m")]);
        let award = player.award(1, "section", "m", Js::Null)?;
        // The answer tells what stood before the bonus.
        assert_eq!((award.newTotal, player.standing.totalXp), (30, 55));
        assert_eq!(player.standing.currentLevel, 2);
        player.award(99, "section", "m", Js::Null)?;
        player.advance(Goal::Section, 1)?;
        assert_eq!(paid(&player)[2..], [(25, "all_complete"), (99, "m")]);
        assert!(player.goals.is_some_and(|goals| goals.allComplete));
        Ok(())
    }

    #[test]
    fn nothing_is_paid_twice_and_a_full_column_stops_the_act() {
        let mut player = player(0, 1, 1);
        player.once = Some(("module_complete", "m".to_owned()));
        assert!(matches!(player.award_once(50, Js::Null), Ok(Some(_))));
        assert!(matches!(player.award_once(50, Js::Null), Ok(None)));
        assert!(matches!(player.earn("reader", Js::Null), Ok(Some(_))));
        assert!(matches!(player.earn("reader", Js::Null), Ok(None)));
        assert!(matches!(player.earn("px-unknown", Js::Null), Ok(None)));
        player.standing.totalXp = i32::MAX;
        assert!(player.award(1, "section", "m", Js::Null).is_err());
        assert_eq!(player.standing.totalXp, i32::MAX);
    }
}
