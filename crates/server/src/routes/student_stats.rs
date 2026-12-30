//! `backend/src/routes/studentStats.ts`: five stats worked out from real
//! learning, each at most 10.

use std::collections::{BTreeSet, HashMap, HashSet};

use brightboost_shared::progression::stem_set_ids::{
    STEM_SET_1_IDS, STEM_SET_2_IDS, STEM_SET_3_IDS,
};
use serde::Serialize;

use crate::auth::Role;
use crate::db::{Date, now_ms};
use crate::http::reply::{Answer, Reply};
use crate::http::route::{Req, Route, get};

const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// 1 January 1970 was a Thursday, and a week starts on Sunday.
const EPOCH_WEEKDAY: i64 = 4;
const STAT_CAP: usize = 10;
/// A completion this quick counts as focused work.
const QUICK_SECONDS: i32 = 60;

pub fn routes() -> Vec<Route> {
    vec![
        get("/api/student/stats", stats)
            .auth()
            .role(Role::Student)
            .reads(),
    ]
}

/// Days in a row ending today or yesterday, counted in UTC.
fn streak(days: &BTreeSet<i64>, today: i64) -> usize {
    let mut latest = days.iter().rev();
    let Some(mut previous) = latest.next().filter(|day| today - **day <= 1) else {
        return 0;
    };
    let mut streak = 1;
    for day in latest {
        if previous - day > 1 {
            break;
        }
        streak += 1;
        previous = day;
    }
    streak
}

/// Node counts a week from local midnight on Sunday. Its servers run in UTC.
fn week_start(today: i64) -> i64 {
    today - (today + EPOCH_WEEKDAY).rem_euclid(7)
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
struct SetProgress {
    current: usize,
    target: usize,
    complete: bool,
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "SpecialtyProgress"))]
struct Specialty {
    set1: SetProgress,
    set2: SetProgress,
    set3: SetProgress,
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "StudentStats"))]
struct Stats {
    heartPower: usize,
    brainJuice: usize,
    lightningFast: usize,
    superFocus: usize,
    starPower: usize,
    powerLevel: usize,
    stage: &'static str,
    specialtyProgress: Specialty,
    xp: u8,
    level: u8,
}

async fn stats(req: Req) -> Answer<Stats> {
    let (db, student) = (&req.app.db, &req.user()?.id);
    let completed = sqlx::query!(
        r#"SELECT p."activityId", p."moduleSlug", p."timeSpentS", p."updatedAt" AS "updatedAt: Date",
                  a.kind::text
           FROM "Progress" p LEFT JOIN "Activity" a ON a.id = p."activityId"
           WHERE p."studentId" = $1 AND p.status = 'COMPLETED'"#,
        student
    )
    .fetch_all(db);
    // The number of activities in each module the learner finished something in,
    // and the learner's pulse answers.
    let sizes = sqlx::query!(
        r#"SELECT m.slug AS "slug?", count(*) AS "count!"
           FROM "Activity" a
           JOIN "Lesson" l ON l.id = a."lessonId"
           JOIN "Unit" u ON u.id = l."unitId"
           JOIN "Module" m ON m.id = u."moduleId"
           WHERE m.slug IN (SELECT "moduleSlug" FROM "Progress"
                            WHERE "studentId" = $1 AND status = 'COMPLETED')
           GROUP BY m.slug
           UNION ALL
           SELECT NULL, count(*) FROM "PulseResponse" WHERE "respondentId" = $1"#,
        student
    )
    .fetch_all(db);
    let (completed, sizes) = req
        .read(async { tokio::try_join!(completed, sizes) })
        .await?;

    let count = |kind: &str| {
        let of_kind = |k: &Option<String>| k.as_deref() == Some(kind);
        completed.iter().filter(|p| of_kind(&p.kind)).count()
    };
    let (stories, games) = (count("INFO"), count("INTERACT"));
    let quick = completed
        .iter()
        .filter(|p| p.timeSpentS > 0 && p.timeSpentS <= QUICK_SECONDS)
        .count();

    let today = now_ms().div_euclid(DAY_MS);
    let days: BTreeSet<i64> = completed
        .iter()
        .map(|p| p.updatedAt.ms().div_euclid(DAY_MS))
        .collect();
    let streak = streak(&days, today);
    let days_this_week = days.range(week_start(today)..).count();

    let mut done_in: HashMap<&str, i64> = HashMap::new();
    for p in &completed {
        *done_in.entry(&p.moduleSlug).or_default() += 1;
    }
    let mut pulses = 0;
    let mut modules = 0;
    for size in &sizes {
        match &size.slug {
            None => pulses = usize::try_from(size.count).unwrap_or(0),
            Some(slug) if done_in.get(slug.as_str()) >= Some(&size.count) => modules += 1,
            Some(_) => {}
        }
    }
    let achievements = [
        !completed.is_empty(),
        streak >= 3,
        streak >= 5,
        days_this_week >= 3,
        modules >= 1,
    ];
    let achievements = achievements.into_iter().filter(|earned| *earned).count();

    let cap = |n: usize| n.min(STAT_CAP);
    let stats = [
        cap(stories),
        cap(games + pulses),
        cap(streak),
        cap(quick),
        cap(achievements + modules * 2),
    ];
    let power: usize = stats.iter().sum();
    let ids: HashSet<&str> = completed.iter().map(|p| p.activityId.as_str()).collect();
    let set = |wanted: &[&str]| {
        let current = wanted.iter().filter(|id| ids.contains(*id)).count();
        SetProgress {
            current,
            target: wanted.len(),
            complete: current >= wanted.len(),
        }
    };
    Ok(Reply::ok(&Stats {
        heartPower: stats[0],
        brainJuice: stats[1],
        lightningFast: stats[2],
        superFocus: stats[3],
        starPower: stats[4],
        powerLevel: power,
        stage: match power {
            41.. => "Legend",
            26.. => "Champion",
            11.. => "Explorer",
            _ => "Rookie",
        },
        specialtyProgress: Specialty {
            set1: set(&STEM_SET_1_IDS),
            set2: set(&STEM_SET_2_IDS),
            set3: set(&STEM_SET_3_IDS),
        },
        // Node answers with these two whatever the avatar holds.
        xp: 0,
        level: 1,
    }))
}

#[cfg(test)]
mod tests {
    use super::{streak, week_start};

    #[test]
    fn a_streak_ends_today_or_yesterday() {
        let count = |days: &[i64]| streak(&days.iter().copied().collect(), 100);
        assert_eq!(count(&[]), 0);
        assert_eq!(count(&[98, 97]), 0);
        assert_eq!(count(&[99, 98, 96]), 2);
        assert_eq!(count(&[100, 99, 98]), 3);
        // A clock ahead of ours still counts.
        assert_eq!(count(&[102, 101, 100]), 3);
    }

    #[test]
    fn a_week_starts_on_sunday() {
        // Day 0 was a Thursday, day 3 a Sunday.
        assert_eq!(week_start(0), -4);
        assert_eq!(week_start(3), 3);
        assert_eq!(week_start(9), 3);
        assert_eq!(week_start(10), 10);
    }
}
