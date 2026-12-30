//! `backend/src/services/gamification.ts`: badges, levels, and how a cohort is
//! doing. The badges are `data/pathway-badges.json`.

use std::sync::LazyLock;

use serde::{Deserialize, Serialize};

use super::pathways_access::Scope;
use crate::db::{Date, Db, now_ms};
use crate::js;

const WEEK_MS: i64 = 7 * 24 * 60 * 60 * 1000;
/// The weekly list names this many learners at most.
const TOP_LEARNERS: usize = 10;

#[derive(Debug, Deserialize)]
pub struct Badge {
    pub slug: String,
    pub name: String,
    pub description: String,
    pub icon: String,
    pub xp: i32,
}

/// In the order the catalog lists them.
#[expect(
    clippy::expect_used,
    reason = "the file is compiled in and a test reads it"
)]
pub static BADGES: LazyLock<Vec<Badge>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../data/pathway-badges.json")).expect("a list")
});

pub fn badge(slug: &str) -> Option<&'static Badge> {
    BADGES.iter().find(|badge| badge.slug == slug)
}

/// A learner's badge as a page shows it. One that is no longer in the catalog
/// shows its slug and a star.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "EarnedBadge"))]
pub struct Shown {
    slug: String,
    name: String,
    description: &'static str,
    icon: &'static str,
    earnedAt: Date,
}

impl Shown {
    pub fn new(slug: String, earnedAt: Date) -> Self {
        let badge = badge(&slug);
        Self {
            name: badge.map_or_else(|| slug.clone(), |badge| badge.name.clone()),
            description: badge.map_or("", |badge| &badge.description),
            icon: badge.map_or("★", |badge| &badge.icon),
            slug,
            earnedAt,
        }
    }
}

const TOP_LEVEL: u8 = 100;
/// The last level asks for this much more than reaching the one before it.
const TOP_LEVEL_EXTRA_XP: i64 = 2000;

/// XP from a level to the next: early ones come fast, late ones are earned.
fn cost(level: u8) -> i64 {
    match level {
        ..=10 => 50,
        11..=25 => 100,
        26..=50 => 200,
        51..=75 => 400,
        _ => 800,
    }
}

pub fn level(total_xp: i64) -> u8 {
    let mut needed = 0;
    for level in 1..TOP_LEVEL {
        needed += cost(level);
        if total_xp < needed {
            return level;
        }
    }
    if total_xp >= needed + TOP_LEVEL_EXTRA_XP {
        TOP_LEVEL
    } else {
        TOP_LEVEL - 1
    }
}

/// The name a level goes by, and the color of its mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "LevelTier"))]
pub struct Tier {
    tier: &'static str,
    color: &'static str,
}

/// Any number the column holds, not only levels that can be reached.
pub fn tier(level: i32) -> Tier {
    let (tier, color) = match level {
        ..=10 => ("Recruit", "slate"),
        11..=25 => ("Analyst Trainee", "cyan"),
        26..=50 => ("Cyber Apprentice", "indigo"),
        51..=75 => ("Operative", "amber"),
        76..=99 => ("Specialist", "emerald"),
        _ => ("Pro", "fuchsia"),
    };
    Tier { tier, color }
}

/// How far into a level a learner is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "XpProgress"))]
pub struct Way {
    current: i64,
    needed: i64,
}

pub fn way(total_xp: i64, level: i32) -> Way {
    // Beyond the last level nothing is asked for, so nothing beyond it counts.
    let level = u8::try_from(level.clamp(0, TOP_LEVEL.into())).unwrap_or(TOP_LEVEL);
    let begins: i64 = (1..level).map(cost).sum();
    Way {
        current: (total_xp - begins).max(0),
        needed: if level == TOP_LEVEL { 0 } else { cost(level) },
    }
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
struct TopBadge {
    slug: String,
    name: String,
    count: i64,
}

#[derive(Debug, Default, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "StreakBuckets"))]
struct Streaks {
    zero: u32,
    oneToThree: u32,
    fourToSeven: u32,
    eightToFourteen: u32,
    fifteenPlus: u32,
}

impl Streaks {
    fn count(&mut self, days: i32) {
        *match days {
            0 => &mut self.zero,
            ..0 | 1..=3 => &mut self.oneToThree,
            4..=7 => &mut self.fourToSeven,
            8..=14 => &mut self.eightToFourteen,
            _ => &mut self.fifteenPlus,
        } += 1;
    }
}

#[derive(Debug, Default, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "GoalRate"))]
struct Goals {
    complete: usize,
    total: usize,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "XpLeader"))]
struct Leader {
    userId: String,
    name: String,
    email: Option<String>,
    xp: i64,
}

#[derive(Debug, Default, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "GamificationSummary"))]
pub struct Summary {
    enrolled: usize,
    avgLevel: f64,
    totalXp: i64,
    topBadge: Option<TopBadge>,
    streakBuckets: Streaks,
    dailyGoalRateToday: Goals,
    topByXpThisWeek: Vec<Leader>,
}

/// XP, levels and badges count from each learner's acceptance: membership is no
/// consent to what came before. Streaks and today's goals are about now.
pub async fn summarize(db: &Db, scope: Scope) -> Result<Summary, sqlx::Error> {
    if scope.learners.is_empty() {
        return Ok(Summary::default());
    }
    let now = now_ms();
    let since: Vec<_> = scope.learners.iter().map(|l| l.since.0).collect();
    // A tie goes to whoever's row the scan finds first, so events and badges
    // are numbered under the predicate Node reads them by. What is grouped is
    // materialized: a planner that guesses few learners would group it again
    // for each of them.
    let rows = sqlx::query!(
        r#"WITH learner AS (
             SELECT * FROM unnest($1::text[], $2::timestamp[]) WITH ORDINALITY AS l (id, since, n)),
           earned AS MATERIALIZED (
             SELECT e."userId", sum(e.amount) AS xp,
                    sum(e.amount) FILTER (WHERE e."createdAt" >= $3) AS week,
                    min(e.n) FILTER (WHERE e."createdAt" >= $3) AS first
             FROM (SELECT "userId", amount, "createdAt", row_number() OVER () AS n
                   FROM "PathwayXpEvent" WHERE "userId" = ANY($1)) e
             JOIN learner l ON l.id = e."userId" AND e."createdAt" >= l.since
             GROUP BY e."userId"),
           top AS (
             SELECT b.slug, count(*) AS count
             FROM (SELECT "userId", slug, "earnedAt", row_number() OVER () AS n
                   FROM "PathwayBadge" WHERE "userId" = ANY($1)) b
             JOIN learner l ON l.id = b."userId" AND b."earnedAt" >= l.since
             GROUP BY b.slug ORDER BY count(*) DESC, min(b.n) LIMIT 1)
           SELECT COALESCE(e.xp, 0) AS "xp!", COALESCE(e.week, 0) AS "week!", e.first AS "first?",
                  COALESCE(g."currentStreak", 0) AS "streak!",
                  d."allComplete" IS TRUE AS "goalsDone!",
                  top.slug AS "badge?", top.count AS "badges?"
           FROM learner l
           LEFT JOIN earned e ON e."userId" = l.id
           LEFT JOIN "PathwayGamification" g ON g."userId" = l.id
           LEFT JOIN "PathwayDailyGoal" d ON d."userId" = l.id AND d.date = $4
           LEFT JOIN top ON true
           ORDER BY l.n"#,
        &scope.learner_ids(),
        &since,
        Date::from_ms(now - WEEK_MS).0,
        Date::from_ms(now).0.date()
    )
    .fetch_all(db)
    .await?;
    let enrolled = scope.learners.len();
    let mut out = Summary {
        enrolled,
        dailyGoalRateToday: Goals {
            complete: rows.iter().filter(|row| row.goalsDone).count(),
            total: enrolled,
        },
        ..Summary::default()
    };
    let mut levels = 0.0;
    let mut leaders = Vec::new();
    for (row, learner) in rows.into_iter().zip(scope.learners) {
        out.totalXp += row.xp;
        levels += f64::from(level(row.xp));
        out.streakBuckets.count(row.streak);
        if out.topBadge.is_none()
            && let (Some(slug), Some(count)) = (row.badge, row.badges)
        {
            out.topBadge = Some(TopBadge {
                name: badge(&slug).map_or_else(|| slug.clone(), |b| b.name.clone()),
                slug,
                count,
            });
        }
        if row.week > 0 {
            let leader = Leader {
                userId: learner.id,
                name: learner.name,
                email: learner.email,
                xp: row.week,
            };
            leaders.push((row.first, leader));
        }
    }
    out.avgLevel = js::one_decimal(levels / enrolled as f64);
    leaders.sort_by_key(|(first, leader)| (-leader.xp, *first));
    leaders.truncate(TOP_LEARNERS);
    out.topByXpThisWeek = leaders.into_iter().map(|(_, leader)| leader).collect();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The first XP of each level, found by calling Node's `calculateLevel`.
    #[test]
    fn levels_begin_where_nodes_do() {
        for (xp, reached) in [
            (50, 2),
            (450, 10),
            (500, 11),
            (600, 12),
            (1900, 25),
            (2000, 26),
            (2200, 27),
            (6800, 50),
            (7000, 51),
            (7400, 52),
            (16600, 75),
            (17000, 76),
            (17800, 77),
            (34600, 98),
            (35400, 99),
            (38200, 100),
        ] {
            assert_eq!((level(xp - 1), level(xp)), (reached - 1, reached), "{xp}");
        }
        assert_eq!((level(-5), level(0), level(1_000_000)), (1, 1, 100));
    }

    #[test]
    fn a_level_has_a_name_and_a_way_to_the_next() {
        for (level, name) in [
            (0, "Recruit"),
            (10, "Recruit"),
            (11, "Analyst Trainee"),
            (25, "Analyst Trainee"),
            (26, "Cyber Apprentice"),
            (50, "Cyber Apprentice"),
            (51, "Operative"),
            (75, "Operative"),
            (76, "Specialist"),
            (99, "Specialist"),
            (100, "Pro"),
        ] {
            assert_eq!(tier(level).tier, name, "{level}");
        }
        let way = |xp, level| {
            let way = way(xp, level);
            (way.current, way.needed)
        };
        assert_eq!(way(0, 1), (0, 50));
        assert_eq!(way(49, 1), (49, 50));
        assert_eq!(way(50, 2), (0, 50));
        // The column can say another level than the XP make.
        assert_eq!(way(10, 11), (0, 100));
        assert_eq!(way(38_200, 100), (2000, 0));
    }

    #[test]
    fn streaks_fall_into_their_buckets() {
        let mut streaks = Streaks::default();
        for days in [0, 1, 3, 4, 7, 8, 14, 15, 400] {
            streaks.count(days);
        }
        let want = Streaks {
            zero: 1,
            oneToThree: 2,
            fourToSeven: 2,
            eightToFourteen: 2,
            fifteenPlus: 2,
        };
        assert_eq!(streaks, want);
    }

    #[test]
    fn every_badge_was_exported() {
        const NODE_HAS: usize = 26;
        assert_eq!(BADGES.len(), NODE_HAS);
        assert_eq!(badge("reader").map(|b| b.xp), Some(30));
        assert!(badge("px-unknown").is_none());
    }
}
