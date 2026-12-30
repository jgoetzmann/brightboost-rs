//! What a facilitator's cohorts add up to. Everything is counted from what the
//! learners share, so no report shows more than a learner's own page does.

use std::collections::HashSet;

use serde::Serialize;

use super::cohorts::CohortRef;
use crate::db::{Date, now_ms};
use crate::http::reply::{Answer, Reply, Stop, Typed};
use crate::http::route::Req;
use crate::js::{self, Table};
use crate::services::ctf_challenges::CHALLENGES;
use crate::services::gamification;
use crate::services::pathways_access::{
    COMPLETED, Mark, Milestone, Scope, Visible, Which, average_score,
};

const DAY_MS: i64 = 24 * 60 * 60 * 1000;
const WEEK_DAYS: i64 = 7;
/// The activity chart shows this many days, today included.
const CHART_DAYS: i64 = 30;
const CAPSTONE: &str = "capstone-security-plan";
/// The module that sends learners to a course outside Bright Boost.
const EXTERNAL_COURSE: &str = "cisco-netacad-link";

fn days_ago(now: i64, days: i64) -> Date {
    Date::from_ms(now - days * DAY_MS)
}

pub async fn gamification(req: Req) -> Answer<gamification::Summary> {
    let scope = Scope::of_cohort(&req).await?;
    Ok(Reply::ok(
        &gamification::summarize(&req.app.db, scope).await?,
    ))
}

pub async fn challenges(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "ChallengeLearner"))]
    struct Learner {
        userId: String,
        name: String,
        email: Option<String>,
        totalFlags: i64,
        attempts: i64,
        byCategory: Table<i64>,
    }
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "MostAttemptedChallenge"))]
    struct MostAttempted {
        slug: String,
        attempts: i64,
    }
    #[derive(Default, Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "CohortChallenges"))]
    struct Challenges {
        totalFlags: i64,
        perStudent: Vec<Learner>,
        mostAttempted: Option<MostAttempted>,
        averageHintsPerSolve: f64,
        /// Node leaves it out for a cohort without learners.
        #[serde(skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        challengeCatalogSize: Option<usize>,
    }
    const CATEGORIES: [&str; 4] = ["cryptography", "web", "forensics", "networks"];
    let scope = Scope::of_cohort(&req).await?;
    if scope.learners.is_empty() {
        return Ok(Reply::ok(&Challenges::default()));
    }
    let since: Vec<_> = scope.learners.iter().map(|l| l.since.0).collect();
    // One row per learner and category. Ties go to the first row stored.
    let rows = sqlx::query!(
        r#"WITH learner AS (
             SELECT * FROM unnest($1::text[], $2::timestamp[]) WITH ORDINALITY AS l (id, since, n)),
           solved AS MATERIALIZED (
             SELECT s."userId", s.category, count(*) AS flags, sum(s."hintsUsed") AS hints,
                    min(s.n) AS first
             FROM (SELECT "userId", category, "hintsUsed", "solvedAt", row_number() OVER () AS n
                   FROM "PathwayCtfSolve" WHERE "userId" = ANY($1)) s
             JOIN learner l ON l.id = s."userId" AND s."solvedAt" >= l.since
             GROUP BY s."userId", s.category),
           tried AS MATERIALIZED (
             SELECT a."userId", a."challengeSlug" AS slug, a.n
             FROM (SELECT "userId", "challengeSlug", "submittedAt", row_number() OVER () AS n
                   FROM "PathwayCtfAttempt" WHERE "userId" = ANY($1)) a
             JOIN learner l ON l.id = a."userId" AND a."submittedAt" >= l.since),
           tries AS MATERIALIZED (
             SELECT "userId", count(*) AS attempts FROM tried GROUP BY "userId"),
           top AS (
             SELECT slug, count(*) AS attempts FROM tried
             GROUP BY slug ORDER BY count(*) DESC, min(n) LIMIT 1)
           SELECT l.n AS "learner!", COALESCE(t.attempts, 0) AS "attempts!",
                  s.category AS "category?", COALESCE(s.flags, 0) AS "flags!",
                  COALESCE(s.hints, 0) AS "hints!", top.slug AS "top?",
                  top.attempts AS "topAttempts?"
           FROM learner l
           LEFT JOIN tries t ON t."userId" = l.id
           LEFT JOIN solved s ON s."userId" = l.id
           LEFT JOIN top ON true
           ORDER BY l.n, s.first"#,
        &scope.learner_ids(),
        &since
    )
    .fetch_all(&req.app.db)
    .await?;
    let mut out = Challenges {
        challengeCatalogSize: Some(CHALLENGES.len()),
        ..Challenges::default()
    };
    let mut hints = 0;
    let mut learners = scope.learners.into_iter();
    let mut last = None;
    for row in rows {
        if last != Some(row.learner) {
            last = Some(row.learner);
            out.perStudent
                .extend(learners.next().map(|learner| Learner {
                    userId: learner.id,
                    name: learner.name,
                    email: learner.email,
                    totalFlags: 0,
                    attempts: row.attempts,
                    byCategory: Table(CATEGORIES.iter().map(|c| ((*c).to_owned(), 0)).collect()),
                }));
        }
        hints += row.hints;
        out.totalFlags += row.flags;
        if let (Some(category), Some(learner)) = (row.category, out.perStudent.last_mut()) {
            learner.totalFlags += row.flags;
            learner.byCategory.0.insert(category, row.flags);
        }
        if let (None, Some(slug), Some(attempts)) = (&out.mostAttempted, row.top, row.topAttempts) {
            out.mostAttempted = Some(MostAttempted { slug, attempts });
        }
    }
    if out.totalFlags > 0 {
        out.averageHintsPerSolve = js::one_decimal(hints as f64 / out.totalFlags as f64);
    }
    Ok(Reply::ok(&out))
}

/// Per track: the cohorts that list it, their learners, and what was completed.
pub async fn tracks(req: Req) -> Answer<impl Typed> {
    #[derive(Default, Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "TrackUsage"))]
    struct Usage {
        cohorts: Vec<CohortRef>,
        learnerCount: usize,
        completionCount: usize,
    }
    let (scope, marks) = Scope::with_marks(&req, None).await?;
    let mut usage: Table<Usage> = Table::default();
    for cohort in &scope.cohorts {
        for track in &cohort.trackIds {
            // Node looks tracks up in a plain object and trips over these.
            if js::is_inherited(track) {
                let why = "a track is named as a property every object has".to_owned();
                return Err(Stop::Unexpected(why));
            }
            let usage = usage.0.entry(track.clone()).or_default();
            usage.cohorts.push(cohort.into());
        }
    }
    let mut counted = HashSet::new();
    for enrollment in &scope.enrollments {
        for track in &scope.cohorts[enrollment.cohort].trackIds {
            if counted.insert((enrollment.learner, track))
                && let Some(usage) = usage.0.get_mut(track)
            {
                usage.learnerCount += 1;
            }
        }
    }
    // A visible milestone is always on a listed track.
    for mark in marks.iter().flatten().filter(|m| m.status == COMPLETED) {
        if let Some(usage) = usage.0.get_mut(&mark.trackSlug) {
            usage.completionCount += 1;
        }
    }
    Ok(Reply::ok(&usage))
}

pub async fn weekly(req: Req) -> Answer<impl Typed> {
    /// The report lists this many of the latest changes.
    const LATEST: usize = 10;
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "UserName"))]
    struct Named<'a> {
        name: &'a str,
    }
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "RecentMilestone"))]
    struct Recent<'a> {
        #[serde(flatten)]
        milestone: Visible,
        user: Named<'a>,
    }
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "InactiveLearner"))]
    struct Inactive<'a> {
        id: &'a str,
        name: &'a str,
    }
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "WeeklyReport"))]
    struct Week<'a> {
        windowDays: i64,
        modulesCompleted: usize,
        newEnrollments: usize,
        inactiveLearners: Vec<Inactive<'a>>,
        capstonesInProgress: usize,
        recentActivity: Vec<Recent<'a>>,
    }
    let since = days_ago(now_ms(), WEEK_DAYS);
    let db = &req.app.db;
    let (scope, marks) = Scope::with_marks(&req, None).await?;
    let recently = |mark: &Mark| mark.completedAt.is_some_and(|done| done >= since);
    let inactive = scope.learners.iter().zip(&marks).filter(|(_, marks)| {
        !marks
            .iter()
            .any(|mark| mark.updatedAt >= since || recently(mark))
    });

    let all = || marks.iter().flatten();
    let mut latest: Vec<&Mark> = all().collect();
    latest.sort_by_key(|mark| std::cmp::Reverse(mark.updatedAt));
    latest.truncate(LATEST);
    let ids: Vec<String> = latest.iter().map(|mark| mark.id.clone()).collect();
    // Only these are read in full: the rest would bring everyone's homework.
    let full = if ids.is_empty() {
        Vec::new()
    } else {
        scope.milestones(db, Which::These(&ids)).await?
    };
    let mut recent: Vec<Recent<'_>> = full
        .into_iter()
        .zip(&scope.learners)
        .flat_map(|(milestones, learner)| {
            milestones.into_iter().map(|milestone| Recent {
                milestone,
                user: Named {
                    name: &learner.name,
                },
            })
        })
        .collect();
    let place = |milestone: &Milestone| ids.iter().position(|id| *id == milestone.id);
    recent.sort_by_key(|recent| place(&recent.milestone.milestone));

    Ok(Reply::ok(&Week {
        windowDays: WEEK_DAYS,
        modulesCompleted: all().filter(|mark| recently(mark)).count(),
        newEnrollments: scope
            .enrollments
            .iter()
            .filter(|enrollment| enrollment.acceptedAt >= since)
            .count(),
        inactiveLearners: inactive
            .map(|(learner, _)| Inactive {
                id: &learner.id,
                name: &learner.name,
            })
            .collect(),
        capstonesInProgress: all()
            .filter(|mark| mark.moduleSlug == CAPSTONE && mark.status == "in_progress")
            .count(),
        recentActivity: recent,
    }))
}

#[derive(Debug, Default, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
struct ModuleStats {
    completed: u32,
    avgScore: Option<f64>,
    /// The completions with a visible score.
    count: u32,
}

impl ModuleStats {
    /// Node rounds the mean after every score, so the order of them matters.
    fn add(&mut self, score: Option<i32>) {
        self.completed += 1;
        if let Some(score) = score {
            let before = self.avgScore.unwrap_or(0.0) * f64::from(self.count);
            self.count += 1;
            self.avgScore = Some(js::round(
                (before + f64::from(score)) / f64::from(self.count),
            ));
        }
    }
}

pub async fn cohort(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "ReportCohort"))]
    struct About<'a> {
        id: &'a str,
        name: &'a str,
        sitePartner: Option<&'a str>,
        startDate: Option<Date>,
        endDate: Option<Date>,
        status: &'a str,
    }
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "CohortReport"))]
    struct Report<'a> {
        cohort: About<'a>,
        enrolledCount: usize,
        completedEnrollments: usize,
        moduleStats: Table<ModuleStats>,
    }
    let (scope, marks) = Scope::with_marks(&req, Some(req.params.get("id"))).await?;
    let mut stats: Table<ModuleStats> = Table::default();
    for mark in marks.into_iter().flatten() {
        // Under these names Node counts on what every object inherits, and the
        // answer leaves it out.
        if mark.status == COMPLETED && !js::is_inherited(&mark.moduleSlug) {
            stats.0.entry(mark.moduleSlug).or_default().add(mark.score);
        }
    }
    let cohort = &scope.cohorts[0];
    let completed = |status: &str| status == COMPLETED;
    Ok(Reply::ok(&Report {
        cohort: About {
            id: &cohort.id,
            name: &cohort.name,
            sitePartner: cohort.sitePartner.as_deref(),
            startDate: cohort.startDate,
            endDate: cohort.endDate,
            status: &cohort.status,
        },
        enrolledCount: scope.enrollments.len(),
        completedEnrollments: scope
            .enrollments
            .iter()
            .filter(|enrollment| completed(&enrollment.status))
            .count(),
        moduleStats: stats,
    }))
}

pub async fn outcomes(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "OutcomesReport"))]
    struct Outcomes {
        totalCohorts: usize,
        activeCohorts: usize,
        endedCohorts: usize,
        totalEnrolled: usize,
        modulesCompleted: usize,
        capstonesProduced: usize,
        externalCourseworkStarted: usize,
        averageScore: Option<f64>,
        scoredCompletions: usize,
    }
    let (scope, marks) = Scope::with_marks(&req, None).await?;
    let completed: Vec<&Mark> = marks
        .iter()
        .flatten()
        .filter(|mark| mark.status == COMPLETED)
        .collect();
    let of = |module: &str| completed.iter().filter(|m| m.moduleSlug == module).count();
    let cohorts = |status: &str| scope.cohorts.iter().filter(|c| c.status == status).count();
    Ok(Reply::ok(&Outcomes {
        totalCohorts: scope.cohorts.len(),
        activeCohorts: cohorts("active"),
        endedCohorts: cohorts("ended"),
        totalEnrolled: scope.enrollments.len(),
        modulesCompleted: completed.len(),
        capstonesProduced: of(CAPSTONE),
        externalCourseworkStarted: of(EXTERNAL_COURSE),
        averageScore: average_score(completed.iter().map(|mark| mark.score)),
        scoredCompletions: completed.iter().filter(|m| m.score.is_some()).count(),
    }))
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "ActivityDay"))]
struct Day {
    date: String,
    count: u32,
}

/// The moments counted by UTC day, over the days that end with today.
fn by_day(now: i64, moments: impl Iterator<Item = Date>) -> Vec<Day> {
    const DATE_LEN: usize = "2026-01-02".len();
    let mut days: Vec<Day> = (0..CHART_DAYS)
        .rev()
        .map(|ago| {
            let mut date = days_ago(now, ago).iso();
            date.truncate(DATE_LEN);
            Day { date, count: 0 }
        })
        .collect();
    let first = now.div_euclid(DAY_MS) - (CHART_DAYS - 1);
    for moment in moments {
        let day = usize::try_from(moment.ms().div_euclid(DAY_MS) - first);
        if let Some(day) = day.ok().and_then(|day| days.get_mut(day)) {
            day.count += 1;
        }
    }
    days
}

pub async fn engagement(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "EngagementReport"))]
    struct Engagement {
        totalLearners: usize,
        activeLast7Days: usize,
        activeLast30Days: usize,
        dailyActivity: Vec<Day>,
    }
    let (scope, marks) = Scope::with_marks(&req, None).await?;
    let now = now_ms();
    let active = |days| {
        let since = days_ago(now, days);
        let touched = |marks: &&Vec<Mark>| marks.iter().any(|mark| mark.updatedAt >= since);
        marks.iter().filter(touched).count()
    };
    Ok(Reply::ok(&Engagement {
        totalLearners: scope.learners.len(),
        activeLast7Days: active(WEEK_DAYS),
        activeLast30Days: active(CHART_DAYS),
        // When a milestone was last touched. A completion may be older than the
        // learner's consent.
        dailyActivity: by_day(now, marks.iter().flatten().map(|mark| mark.updatedAt)),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chart_has_thirty_utc_days_and_ends_today() {
        let at = |text| Date::parse(text).expect("a date");
        let now = at("2026-03-01T00:00:00.000Z").ms();
        let moments = [
            "2026-03-01T23:59:59.999Z",
            "2026-02-28T23:59:59.999Z",
            "2026-02-28T00:00:00.000Z",
            "2026-01-31T00:00:00.000Z",
            // Before the first day, and tomorrow.
            "2026-01-30T23:59:59.999Z",
            "2026-03-02T00:00:00.000Z",
        ];
        let days = by_day(now, moments.into_iter().map(at));
        assert_eq!(days.len(), 30);
        let busy: Vec<_> = days.iter().filter(|day| day.count > 0).collect();
        let busy: Vec<_> = busy.iter().map(|d| (d.date.as_str(), d.count)).collect();
        assert_eq!(
            busy,
            [("2026-01-31", 1), ("2026-02-28", 2), ("2026-03-01", 1)]
        );
    }

    #[test]
    fn a_mean_is_rounded_after_every_score() {
        let mut stats = ModuleStats::default();
        for score in [Some(1), None, Some(2), Some(2), Some(1)] {
            stats.add(score);
        }
        // 1, then 1.5 to 2, then 2, then 1.75 to 2: the true mean is 1.5.
        let want = ModuleStats {
            completed: 5,
            avgScore: Some(2.0),
            count: 4,
        };
        assert_eq!(stats, want);
    }
}
