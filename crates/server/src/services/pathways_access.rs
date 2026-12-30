//! `backend/src/services/pathwaysAccess.ts`: what a learner has agreed to share
//! with a cohort, and what its facilitator may therefore see (#874).
//!
//! A facilitator sees a learner only through a trusted enrollment: active or
//! completed, and accepted by the learner. Each track the learner consented to
//! carries the moment its sharing began. Work touched since then is visible;
//! of older work, only what provably happened since.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::LazyLock;

use aws_lc_rs::digest;
use serde::Serialize;

use crate::db::{Date, Db, Json, rows};
use crate::http::reply::{Stop, refuse};
use crate::http::route::Req;
use crate::js::{self, Js};
use crate::zod::{Schema, string};

pub const NO_COHORT: &str = "Cohort not found";
const NO_LEARNER: &str = "Learner not found in your cohorts";
pub const COMPLETED: &str = "completed";
const TRUSTED: [&str; 2] = ["active", COMPLETED];

static MOMENT: LazyLock<Schema> = LazyLock::new(|| string().datetime_with_offset());

/// `new Date(text)` for the ISO forms, date alone or with a time and an offset.
fn moment(text: &str) -> Option<Date> {
    if MOMENT.accepts(text) {
        return Date::parse(text);
    }
    let midnight = format!("{text}T00:00Z");
    MOMENT.accepts(&midnight).then(|| Date::parse(&midnight))?
}

/// A list answers to its indexes, as it does in JavaScript.
fn own_text<'a>(value: &'a Js, key: &str) -> Option<&'a str> {
    match value {
        Js::Arr(items) => items.get(js::array_index(key)? as usize)?.as_str(),
        other => other.get(key)?.as_str(),
    }
}

/// When sharing began for each listed track the learner consented to, never
/// before the acceptance. Without a snapshot nothing is shared yet.
fn boundaries<'a>(
    tracks: &'a [String],
    accepted: Date,
    snapshot: Option<&'a Js>,
) -> impl Iterator<Item = (&'a str, Date)> {
    tracks.iter().filter_map(move |track| {
        let since = moment(own_text(snapshot?, track)?);
        Some((track.as_str(), since.unwrap_or(accepted).max(accepted)))
    })
}

/// Whether a trusted row with this snapshot shares anything at all.
pub fn has_boundary(tracks: &[String], snapshot: Option<&Json>) -> bool {
    snapshot.map(Json::value).is_some_and(|snapshot| {
        tracks
            .iter()
            .any(|track| own_text(&snapshot, track).is_some())
    })
}

#[derive(Debug)]
pub struct Cohort {
    pub id: String,
    pub name: String,
    pub band: String,
    pub sitePartner: Option<String>,
    pub startDate: Option<Date>,
    pub endDate: Option<Date>,
    pub status: String,
    pub trackIds: Vec<String>,
}

/// A trusted enrollment that shares at least one track.
#[derive(Debug)]
pub struct Enrollment {
    pub id: String,
    /// Index into [`Scope::cohorts`].
    pub cohort: usize,
    /// Index into [`Scope::learners`].
    pub learner: usize,
    pub status: String,
    pub enrolledAt: Date,
    pub acceptedAt: Date,
    pub source: String,
    /// How far Cyber Skills 101 got; read by [`Scope::of_cohort_with_onboarding`].
    pub onboarding: Option<String>,
}

#[derive(Debug)]
pub struct Learner {
    pub id: String,
    pub name: String,
    pub email: Option<String>,
    pub ageBand: Option<String>,
    /// The earliest acceptance in scope.
    pub since: Date,
    /// The earliest boundary of each track. A milestone that any relationship
    /// admits, the earliest admits, and it is shown as of that one.
    tracks: Vec<(String, Date)>,
}

impl Learner {
    fn boundary(&self, track: &str) -> Option<Date> {
        let found = self.tracks.iter().find(|(name, _)| name == track);
        found.map(|(_, since)| *since)
    }
}

/// All a facilitator may look at. Nothing else about a learner is loaded.
#[derive(Debug, Default)]
pub struct Scope {
    pub cohorts: Vec<Cohort>,
    pub enrollments: Vec<Enrollment>,
    /// In the order their first enrollment comes in.
    pub learners: Vec<Learner>,
}

impl Scope {
    /// Every cohort of the signed-in facilitator.
    pub async fn of_facilitator(req: &Req) -> Result<Self, Stop> {
        Ok(Self::load(req, None, None).await?.0)
    }

    /// Every cohort of the facilitator, or the path's, with [`Mark`]s for each
    /// learner in one statement: all that counts and averages need, without the
    /// work itself.
    pub async fn with_marks(
        req: &Req,
        cohort: Option<&str>,
    ) -> Result<(Self, Vec<Vec<Mark>>), Stop> {
        let (scope, rows) = Self::load(req, cohort, Some(More::Marks)).await?;
        let marks = scope.admit(rows, |row, since| {
            let mut mark = Mark {
                id: row.mark,
                trackSlug: row.trackSlug,
                moduleSlug: row.moduleSlug,
                status: row.state,
                score: row.score,
                completedAt: row.completedAt,
                updatedAt: row.updatedAt,
            };
            if row.createdAt < since {
                let Mark {
                    status,
                    score,
                    completedAt,
                    ..
                } = &mut mark;
                withhold(status, score, completedAt, since);
            }
            mark
        });
        Ok((scope, marks))
    }

    /// The cohort in the path's `:id`, if it is the facilitator's.
    pub async fn of_cohort(req: &Req) -> Result<Self, Stop> {
        Ok(Self::load(req, Some(req.params.get("id")), None).await?.0)
    }

    pub async fn of_cohort_with_onboarding(req: &Req) -> Result<Self, Stop> {
        let id = Some(req.params.get("id"));
        Ok(Self::load(req, id, Some(More::Onboarding)).await?.0)
    }

    async fn load(
        req: &Req,
        cohort: Option<&str>,
        more: Option<More>,
    ) -> Result<(Self, Vec<MarkRow>), Stop> {
        struct Trusted {
            id: String,
            userId: String,
            status: String,
            enrolledAt: Date,
            acceptedAt: Date,
            source: String,
            snapshot: Option<Json>,
            name: String,
            email: Option<String>,
            ageBand: Option<String>,
            onboarding: Option<String>,
        }
        let only = cohort.map(|id| vec![id.to_owned()]);
        // Rows without an order of their own come in the order they are read, so
        // each table is read by the predicate Node reads it by, and numbered.
        // The milestones come with the first cohort; [`Scope::admit`] drops those of
        // learners who share nothing.
        // It joins the caller's account: a row is also the word that the session
        // is live, and without one the pipeline asks.
        let me = req.user()?;
        let rows = sqlx::query!(
            r#"WITH mine AS MATERIALIZED (
                 SELECT c.* FROM (
                   SELECT *, row_number() OVER () AS n FROM "PathwayCohort"
                   WHERE "facilitatorId" = $1 AND ($2::text[] IS NULL OR id = ANY($2))) c
                 JOIN "User" me ON me.id = $1
                   AND ($6 OR (me.role = $4 AND me."sessionVersion" = $5))),
               trusted AS MATERIALIZED (
                 SELECT *, row_number() OVER () AS n FROM "PathwayEnrollment"
                 WHERE status IN ('active', 'completed') AND "acceptedAt" IS NOT NULL
                   AND "cohortId" = ANY(COALESCE($2, ARRAY(SELECT id FROM mine))))
               SELECT c.id AS cohort, c.name AS "cohortName", c.band, c."sitePartner",
                      c."startDate" AS "startDate: Date", c."endDate" AS "endDate: Date",
                      c.status AS "cohortStatus", COALESCE(c."trackIds", '{}') AS "trackIds!",
                      e.*, m.*
               FROM mine c, LATERAL (
                 SELECT array_agg(e.id) AS id, array_agg("userId") AS "userId",
                        array_agg(status) AS status,
                        array_agg("enrolledAt") AS "enrolledAt: Vec<Date>",
                        array_agg("acceptedAt") AS "acceptedAt: Vec<Date>",
                        array_agg(source) AS source,
                        array_agg("trackBoundaries"::text) AS "snapshot: Vec<Option<Json>>",
                        array_agg(name) AS name, array_agg(email) AS "email: Vec<Option<String>>",
                        array_agg("ageBand") AS "ageBand: Vec<Option<String>>",
                        array_agg(onboarding) AS "onboarding: Vec<Option<String>>"
                 FROM (SELECT t.*, u.name, u.email, u."ageBand",
                              CASE WHEN o."completedAt" IS NOT NULL THEN 'completed'
                                   WHEN o."avatarChosen" OR o."skillsTourViewed" THEN 'in_progress'
                              END AS onboarding
                       FROM trusted t JOIN "User" u ON u.id = t."userId"
                       LEFT JOIN "PathwayOnboarding" o ON $3 AND o."userId" = t."userId"
                       WHERE t."cohortId" = c.id ORDER BY t.n) e) e, LATERAL (
                 SELECT array_agg(id) AS mark, array_agg("userId") AS whose,
                        array_agg("trackSlug") AS "trackSlug",
                        array_agg("moduleSlug") AS "moduleSlug", array_agg(status) AS state,
                        array_agg(score) AS "score: Vec<Option<i32>>",
                        array_agg("completedAt") AS "completedAt: Vec<Option<Date>>",
                        array_agg("createdAt") AS "createdAt: Vec<Date>",
                        array_agg("updatedAt") AS "updatedAt: Vec<Date>"
                 FROM "PathwayMilestone"
                 WHERE $7 AND c.n = 1 AND "userId" = ANY(ARRAY(SELECT "userId" FROM trusted))
                   AND "updatedAt" >= (SELECT min("acceptedAt") FROM trusted)) m
               ORDER BY c.n"#,
            me.id,
            only.as_deref(),
            more == Some(More::Onboarding),
            me.role.as_str(),
            me.version,
            req.session.is_settled(),
            more == Some(More::Marks)
        )
        .fetch_all(&req.app.db)
        .await?;
        if !rows.is_empty() {
            req.session.settle();
        }
        if cohort.is_some() && rows.is_empty() {
            return refuse(404, NO_COHORT);
        }
        let (mut scope, mut marks) = (Self::default(), Vec::new());
        let mut index: HashMap<String, usize> = HashMap::new();
        for row in rows {
            let cohort = scope.cohorts.len();
            let tracks = &row.trackIds;
            let trusted = rows!(row => Trusted {
                id, userId, status, enrolledAt, acceptedAt, source, snapshot, name, email, ageBand,
                onboarding
            });
            for trusted in trusted {
                let acceptedAt = trusted.acceptedAt;
                let snapshot = trusted.snapshot.map(|text| text.value());
                let mut shared = boundaries(tracks, acceptedAt, snapshot.as_ref()).peekable();
                if shared.peek().is_none() {
                    continue;
                }
                let learner = *index.entry(trusted.userId).or_insert_with_key(|id| {
                    scope.learners.push(Learner {
                        id: id.clone(),
                        name: trusted.name,
                        email: trusted.email,
                        ageBand: trusted.ageBand,
                        since: acceptedAt,
                        tracks: Vec::new(),
                    });
                    scope.learners.len() - 1
                });
                let known = &mut scope.learners[learner];
                known.since = known.since.min(acceptedAt);
                for (track, since) in shared {
                    match known.tracks.iter_mut().find(|(name, _)| name == track) {
                        Some((_, earliest)) => *earliest = since.min(*earliest),
                        None => known.tracks.push((track.to_owned(), since)),
                    }
                }
                scope.enrollments.push(Enrollment {
                    id: trusted.id,
                    cohort,
                    learner,
                    status: trusted.status,
                    enrolledAt: trusted.enrolledAt,
                    acceptedAt,
                    source: trusted.source,
                    onboarding: trusted.onboarding,
                });
            }
            marks.extend(rows!(row => MarkRow {
                mark, whose, trackSlug, moduleSlug, state, score, completedAt, createdAt, updatedAt
            }));
            scope.cohorts.push(Cohort {
                id: row.cohort,
                name: row.cohortName,
                band: row.band,
                sitePartner: row.sitePartner,
                startDate: row.startDate,
                endDate: row.endDate,
                status: row.cohortStatus,
                trackIds: row.trackIds,
            });
        }
        Ok((scope, marks))
    }

    /// Where the learner is in [`Scope::learners`], if they share anything.
    pub fn find(&self, learner: &str) -> Result<usize, Stop> {
        let found = self.learners.iter().position(|l| l.id == learner);
        found.map_or_else(|| refuse(404, NO_LEARNER), Ok)
    }

    pub fn learner_ids(&self) -> Vec<String> {
        self.learners.iter().map(|l| l.id.clone()).collect()
    }

    /// Sorts what was read into one list per learner and drops what no
    /// relationship admits. The rest goes to `show` with its boundary.
    fn admit<R: Touched, T>(
        &self,
        rows: impl IntoIterator<Item = R>,
        show: impl Fn(R, Date) -> T,
    ) -> Vec<Vec<T>> {
        let index: HashMap<&str, usize> = self
            .learners
            .iter()
            .enumerate()
            .map(|(i, l)| (l.id.as_str(), i))
            .collect();
        let mut out: Vec<Vec<T>> = self.learners.iter().map(|_| Vec::new()).collect();
        for row in rows {
            let found = {
                let about = row.about();
                let learner = index.get(about.learner).copied();
                learner.and_then(|i| {
                    let since = self.learners[i].boundary(about.track)?;
                    let touched = about.createdAt >= since || about.updatedAt >= since;
                    touched.then_some((i, since))
                })
            };
            if let Some((learner, since)) = found {
                out[learner].push(show(row, since));
            }
        }
        out
    }

    /// Nothing older can be visible.
    fn earliest(&self) -> Option<Date> {
        self.learners.iter().map(|l| l.since).min()
    }

    /// Per learner, their visible milestones in full.
    pub async fn milestones(
        &self,
        db: &Db,
        which: Which<'_>,
    ) -> Result<Vec<Vec<Visible>>, sqlx::Error> {
        let boundaries = || self.learners.iter().flat_map(|l| &l.tracks);
        let latest = boundaries().map(|(_, since)| *since).max();
        let (Some(earliest), Some(latest)) = (self.earliest(), latest) else {
            return Ok(Vec::new());
        };
        let (learner, ids) = match which {
            Which::All => (None, None),
            Which::Of(learner) => (Some(learner), None),
            Which::These(ids) => (None, Some(ids)),
        };
        // An event proves an act for its module and for the track it was
        // recorded with, and the latest of a kind decides whether one is recent
        // enough. Work begun after every boundary needs no proof.
        //
        // One learner's rows are picked after they are numbered: which index
        // the scan takes, and so their order, depends on whom it looks for.
        let found = sqlx::query!(
            r#"SELECT array_agg(id) AS id, array_agg("userId") AS "userId",
                      array_agg("trackSlug") AS "trackSlug",
                      array_agg("moduleSlug") AS "moduleSlug", array_agg(status) AS status,
                      array_agg(score) AS "score: Vec<Option<i32>>",
                      array_agg("completedAt") AS "completedAt: Vec<Option<Date>>",
                      array_agg(artifacts::text) AS "artifacts: Vec<Option<Json>>",
                      array_agg("createdAt") AS "createdAt: Vec<Option<Date>>",
                      array_agg("updatedAt") AS "updatedAt: Vec<Date>",
                      array_agg("hookCompleted") AS "hookCompleted",
                      array_agg("readingCompleted") AS "readingCompleted",
                      array_agg("lessonCompleted") AS "lessonCompleted",
                      array_agg("practiceCompleted") AS "practiceCompleted",
                      array_agg("homeworkSubmitted") AS "homeworkSubmitted",
                      array_agg("homeworkResponse") AS "homeworkResponse: Vec<Option<String>>",
                      array_agg("quizCompleted") AS "quizCompleted",
                      array_agg("quizScore") AS "quizScore: Vec<Option<i32>>",
                      array_agg("timeSpentMinutes") AS "timeSpentMinutes: Vec<Option<i32>>",
                      array_agg(hook) AS "hook: Vec<Option<Date>>",
                      array_agg(reading) AS "reading: Vec<Option<Date>>",
                      array_agg(lesson) AS "lesson: Vec<Option<Date>>",
                      array_agg(practice) AS "practice: Vec<Option<Date>>",
                      array_agg(homework) AS "homework: Vec<Option<Date>>",
                      array_agg(quiz) AS "quiz: Vec<Option<Date>>",
                      array_agg(answer) AS "answer: Vec<Option<Date>>"
               FROM (SELECT m.*, p.*
                     FROM (SELECT *, row_number() OVER () AS n FROM "PathwayMilestone"
                           WHERE "userId" = ANY($1) AND "updatedAt" >= $2
                             AND ($4::text[] IS NULL OR id = ANY($4))) m
                     LEFT JOIN LATERAL (
                       SELECT max("createdAt") FILTER (WHERE section = '"hook"') AS hook,
                              max("createdAt") FILTER (WHERE section = '"reading"') AS reading,
                              max("createdAt") FILTER (WHERE section = '"lesson"') AS lesson,
                              max("createdAt") FILTER (WHERE section = '"practice"') AS practice,
                              max("createdAt") FILTER (WHERE section = '"homework"') AS homework,
                              max("createdAt") FILTER (WHERE source = 'quiz') AS quiz,
                              max("createdAt") FILTER (WHERE source = 'homework') AS answer
                       FROM (SELECT source, "createdAt",
                                    CASE WHEN source = 'section' THEN metadata->'section' END AS section
                             FROM "PathwayXpEvent"
                             WHERE m."createdAt" < $5 AND "userId" = m."userId"
                               AND source IN ('section', 'quiz', 'homework')
                               AND "sourceRefId" = m."moduleSlug"
                               AND metadata->'trackSlug' = to_jsonb(m."trackSlug")) e) p ON true
                     WHERE $3::text IS NULL OR m."userId" = $3
                     ORDER BY m.n) m"#,
            &self.learner_ids(),
            earliest.0,
            learner,
            ids,
            latest.0
        )
        .fetch_one(db)
        .await?;
        let milestones = rows!(found => Milestone {
            id, userId, trackSlug, moduleSlug, status, score, completedAt, artifacts, createdAt,
            updatedAt, hookCompleted, readingCompleted, lessonCompleted, practiceCompleted,
            homeworkSubmitted, homeworkResponse, quizCompleted, quizScore, timeSpentMinutes
        });
        let proofs =
            rows!(found => Proof { hook, reading, lesson, practice, homework, quiz, answer });
        let rows = milestones.zip(proofs);
        Ok(self.admit(rows, |(milestone, proof), since| {
            milestone.shown_since(since, &proof)
        }))
    }
}

/// What a scope is loaded with.
#[derive(Clone, Copy, PartialEq)]
enum More {
    Onboarding,
    Marks,
}

struct MarkRow {
    mark: String,
    whose: String,
    trackSlug: String,
    moduleSlug: String,
    state: String,
    score: Option<i32>,
    completedAt: Option<Date>,
    createdAt: Date,
    updatedAt: Date,
}

impl Touched for MarkRow {
    fn about(&self) -> About<'_> {
        About {
            learner: &self.whose,
            track: &self.trackSlug,
            createdAt: self.createdAt,
            updatedAt: self.updatedAt,
        }
    }
}

/// Which milestones to read in full.
#[derive(Clone, Copy, Debug)]
pub enum Which<'a> {
    All,
    /// One learner's.
    Of(&'a str),
    /// Those with these ids, in no order.
    These(&'a [String]),
}

/// What decides whether a milestone is admitted.
struct About<'a> {
    learner: &'a str,
    track: &'a str,
    createdAt: Date,
    updatedAt: Date,
}

trait Touched {
    fn about(&self) -> About<'_>;
}

impl Touched for (Milestone, Proof) {
    fn about(&self) -> About<'_> {
        let m = &self.0;
        About {
            learner: &m.userId,
            track: &m.trackSlug,
            createdAt: m.createdAt.unwrap_or(m.updatedAt),
            updatedAt: m.updatedAt,
        }
    }
}

/// How far a visible milestone got.
#[derive(Debug)]
pub struct Mark {
    pub id: String,
    pub trackSlug: String,
    pub moduleSlug: String,
    pub status: String,
    pub score: Option<i32>,
    pub completedAt: Option<Date>,
    pub updatedAt: Date,
}

/// Of work begun before `since`: a score is never shown, and a completion only
/// if it happened since.
fn withhold(
    status: &mut String,
    score: &mut Option<i32>,
    completedAt: &mut Option<Date>,
    since: Date,
) {
    *score = None;
    if status == COMPLETED && completedAt.is_some_and(|done| done >= since) {
        return;
    }
    *completedAt = None;
    if status != "not_started" {
        "in_progress".clone_into(status);
    }
}

/// A row of `PathwayMilestone`. Only a withheld one lacks its beginning and its
/// minutes.
#[derive(Clone, Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Milestone {
    pub id: String,
    pub userId: String,
    pub trackSlug: String,
    pub moduleSlug: String,
    pub status: String,
    pub score: Option<i32>,
    pub completedAt: Option<Date>,
    pub artifacts: Option<Json>,
    pub createdAt: Option<Date>,
    pub updatedAt: Date,
    pub hookCompleted: bool,
    pub readingCompleted: bool,
    pub lessonCompleted: bool,
    pub practiceCompleted: bool,
    pub homeworkSubmitted: bool,
    pub homeworkResponse: Option<String>,
    pub quizCompleted: bool,
    pub quizScore: Option<i32>,
    pub timeSpentMinutes: Option<i32>,
}

/// When the learner's own events last recorded each act.
#[derive(Clone, Copy, Debug, Default)]
struct Proof {
    hook: Option<Date>,
    reading: Option<Date>,
    lesson: Option<Date>,
    practice: Option<Date>,
    homework: Option<Date>,
    quiz: Option<Date>,
    /// The written homework was handed in.
    answer: Option<Date>,
}

/// A milestone as a facilitator may see it.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "VisibleMilestone"))]
pub struct Visible {
    #[serde(flatten)]
    pub milestone: Milestone,
    historyWithheld: bool,
}

impl Milestone {
    fn shown_since(mut self, since: Date, proof: &Proof) -> Visible {
        let historyWithheld = self.createdAt.is_none_or(|begun| begun < since);
        if historyWithheld {
            let proved = |act: Option<Date>| act.is_some_and(|at| at >= since);
            withhold(
                &mut self.status,
                &mut self.score,
                &mut self.completedAt,
                since,
            );
            self.artifacts = None;
            self.createdAt = None;
            self.hookCompleted &= proved(proof.hook);
            self.readingCompleted &= proved(proof.reading);
            self.lessonCompleted &= proved(proof.lesson);
            self.practiceCompleted &= proved(proof.practice);
            if !(self.homeworkSubmitted && proved(proof.answer)) {
                self.homeworkResponse = None;
            }
            self.homeworkSubmitted &= proved(proof.answer) || proved(proof.homework);
            self.quizCompleted &= proved(proof.quiz);
            self.quizScore = None;
            self.timeSpentMinutes = None;
        }
        Visible {
            milestone: self,
            historyWithheld,
        }
    }
}

/// The mean of the scores that can be seen. A withheld one is no zero.
pub fn average_score(scores: impl Iterator<Item = Option<i32>>) -> Option<f64> {
    let (sum, count) = scores
        .flatten()
        .fold((0.0, 0.0), |(sum, n), s| (sum + f64::from(s), n + 1.0));
    (count > 0.0).then(|| js::round(sum / count))
}

/// The latest of the milestones' completions, or last changes without one.
pub fn last_active(moments: impl Iterator<Item = (Option<Date>, Date)>) -> Option<Date> {
    moments.map(|(done, updated)| done.unwrap_or(updated)).max()
}

/// A learner's own enrollment, as far as consent goes.
#[derive(Debug)]
pub struct Relation {
    pub status: String,
    pub source: String,
    pub acceptedAt: Option<Date>,
    pub snapshot: Option<Js>,
}

impl Relation {
    pub fn is_trusted(&self) -> bool {
        self.trusted_since().is_some()
    }

    fn trusted_since(&self) -> Option<Date> {
        self.acceptedAt
            .filter(|_| TRUSTED.contains(&self.status.as_str()))
    }

    /// Since when each listed track is shared. Nothing is for an untrusted row.
    fn shares(&self, tracks: &[String]) -> HashMap<String, Date> {
        let snapshot = self.snapshot.as_ref();
        self.trusted_since()
            .into_iter()
            .flat_map(|accepted| boundaries(tracks, accepted, snapshot))
            .map(|(track, since)| (track.to_owned(), since))
            .collect()
    }

    /// For the learner's own home page.
    pub fn summary(&self, tracks: &[String]) -> Consent {
        let shared = self.shares(tracks);
        Consent {
            accepted: self.trusted_since().is_some(),
            newTracks: tracks
                .iter()
                .filter(|track| !shared.contains_key(*track))
                .cloned()
                .collect(),
        }
    }
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Consent {
    accepted: bool,
    /// Listed by the cohort and not shared by the learner.
    newTracks: Vec<String>,
}

/// A cohort as a join code shows it.
#[derive(Debug)]
pub struct Offer {
    pub id: String,
    pub name: String,
    pub band: String,
    pub sitePartner: Option<String>,
    pub trackIds: Vec<String>,
    pub facilitator: String,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
struct PreviewCohort<'a> {
    id: &'a str,
    name: &'a str,
    band: &'a str,
    sitePartner: Option<&'a str>,
    facilitatorName: Option<&'a str>,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
struct PreviewTrack<'a> {
    slug: &'a str,
    consentedSince: Option<Date>,
    requested: bool,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
struct PreviewEnrollment<'a> {
    state: &'static str,
    acceptedAt: Option<Date>,
    source: Option<&'a str>,
}

/// What confirming would share, for the learner to read first.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "ConsentPreview"))]
pub struct Preview<'a> {
    cohort: PreviewCohort<'a>,
    tracks: Vec<PreviewTrack<'a>>,
    enrollment: PreviewEnrollment<'a>,
    newSharing: Vec<&'a str>,
    canConfirm: bool,
    reason: Option<&'static str>,
    version: String,
}

impl<'a> Preview<'a> {
    pub fn new(user: &str, offer: &'a Offer, row: Option<&'a Relation>) -> Self {
        let source = row.map(|row| row.source.as_str());
        let state = match row {
            None => "none",
            Some(row) if row.status == "revoked" => {
                // Nothing about the cohort as it is now, only that it ended.
                return Self {
                    cohort: PreviewCohort {
                        id: &offer.id,
                        name: &offer.name,
                        band: &offer.band,
                        sitePartner: None,
                        facilitatorName: None,
                    },
                    tracks: Vec::new(),
                    enrollment: PreviewEnrollment {
                        state: "revoked",
                        acceptedAt: None,
                        source,
                    },
                    newSharing: Vec::new(),
                    canConfirm: false,
                    reason: Some("enrollment_revoked"),
                    version: String::new(),
                };
            }
            Some(row) if row.trusted_since().is_some() => "trusted",
            Some(_) => "legacy",
        };
        let shared = row.map(|row| row.shares(&offer.trackIds));
        let track = |slug: &'a String| {
            let consentedSince = shared.as_ref().and_then(|all| all.get(slug)).copied();
            PreviewTrack {
                slug,
                consentedSince,
                requested: consentedSince.is_none(),
            }
        };
        let tracks: Vec<_> = offer.trackIds.iter().map(track).collect();
        let newSharing: Vec<_> = tracks
            .iter()
            .filter(|t| t.requested)
            .map(|t| t.slug)
            .collect();
        let canConfirm = !newSharing.is_empty();
        Self {
            cohort: PreviewCohort {
                id: &offer.id,
                name: &offer.name,
                band: &offer.band,
                // A code alone does not show the partner.
                sitePartner: row.and(offer.sitePartner.as_deref()),
                facilitatorName: Some(&offer.facilitator),
            },
            tracks,
            enrollment: PreviewEnrollment {
                state,
                acceptedAt: row.and_then(|row| row.acceptedAt),
                source,
            },
            newSharing,
            canConfirm,
            reason: (!canConfirm).then_some("nothing_new"),
            version: consent_version(user, offer, row),
        }
    }
}

impl Preview<'_> {
    /// Whether there is anything to confirm.
    pub fn asks(&self) -> bool {
        self.canConfirm
    }

    /// What a confirmation must name.
    pub fn version(&self) -> &str {
        &self.version
    }
}

/// The snapshot to store: every text that was there, and `now` for each track
/// that has none.
pub fn with_boundaries(kept: Option<&Js>, tracks: &[String], now: Date) -> js::Obj {
    let mut all = js::Obj::new();
    match kept {
        Some(Js::Obj(kept)) => {
            for (track, since) in kept.iter().filter(|(_, since)| since.as_str().is_some()) {
                all.set(track, since.clone());
            }
        }
        // A list is an object with its indexes as names.
        Some(Js::Arr(kept)) => {
            let kept = kept.iter().enumerate();
            for (index, since) in kept.filter(|(_, since)| since.as_str().is_some()) {
                all.set(index.to_string(), since.clone());
            }
        }
        _ => {}
    }
    for track in tracks {
        if !all.contains_key(track) {
            all.set(track, now.iso());
        }
    }
    all.remove("__proto__");
    all
}

/// How `Array.prototype.sort` and `<` compare text.
fn by_utf16(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

/// Names exactly what a preview showed, so a confirmation can cover no more. A
/// mismatch only ever refuses; it is no secret.
fn consent_version(user: &str, offer: &Offer, row: Option<&Relation>) -> String {
    let mut tracks: Vec<&String> = offer.trackIds.iter().collect();
    tracks.sort_by(|a, b| by_utf16(a, b));
    let snapshot = row.and_then(|row| row.snapshot.as_ref()?.as_obj());
    let mut shared: Vec<(&String, &str)> = snapshot
        .into_iter()
        .flat_map(js::Obj::iter)
        .filter_map(|(track, since)| Some((track, since.as_str()?)))
        .collect();
    shared.sort_by(|(a, _), (b, _)| by_utf16(a, b));
    let text = js::stringify(&(
        user,
        &offer.id,
        tracks,
        row.map(|row| &row.status),
        row.and_then(|row| row.acceptedAt),
        shared,
    ));
    let hash = digest::digest(&digest::SHA256, &text);
    hash.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> Date {
        Date::parse(text).expect("a date")
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    fn shared(tracks: &[&str], snapshot: &str) -> Vec<(String, String)> {
        let accepted = at("2026-01-02T03:04:05.678Z");
        let snapshot = js::parse(snapshot).expect("JSON");
        boundaries(&names(tracks), accepted, Some(&snapshot))
            .map(|(track, since)| (track.to_owned(), since.iso()))
            .collect()
    }

    #[test]
    fn a_track_is_shared_from_its_boundary_and_never_before_acceptance() {
        let accepted = "2026-01-02T03:04:05.678Z";
        for (snapshot, since) in [
            (
                r#"{"a":"2026-02-01T00:00:00.000Z"}"#,
                Some("2026-02-01T00:00:00.000Z"),
            ),
            (r#"{"a":"2026-02-01"}"#, Some("2026-02-01T00:00:00.000Z")),
            (r#"{"a":"2020-01-01T00:00:00.000Z"}"#, Some(accepted)),
            (r#"{"a":"not a date"}"#, Some(accepted)),
            (r#"{"a":5}"#, None),
            (r#"{"b":"2026-02-01T00:00:00.000Z"}"#, None),
            (r#"["a"]"#, None),
            ("null", None),
        ] {
            let want: Vec<_> = since
                .into_iter()
                .map(|since| ("a".to_owned(), since.to_owned()))
                .collect();
            assert_eq!(shared(&["a"], snapshot), want, "{snapshot}");
        }
        // A list has its indexes for keys.
        assert_eq!(shared(&["0", "00", "1"], r#"["x"]"#).len(), 1);
        assert_eq!(boundaries(&names(&["a"]), at(accepted), None).count(), 0);
    }

    fn milestone(begun: &str) -> Milestone {
        Milestone {
            id: "m".into(),
            userId: "u".into(),
            trackSlug: "t".into(),
            moduleSlug: "x".into(),
            status: COMPLETED.into(),
            score: Some(90),
            completedAt: Some(at("2026-01-10T00:00:00.000Z")),
            artifacts: Some(Json("{}".into())),
            createdAt: Some(at(begun)),
            updatedAt: at("2026-01-12T00:00:00.000Z"),
            hookCompleted: true,
            readingCompleted: true,
            lessonCompleted: true,
            practiceCompleted: true,
            homeworkSubmitted: true,
            homeworkResponse: Some("mine".into()),
            quizCompleted: true,
            quizScore: Some(4),
            timeSpentMinutes: Some(12),
        }
    }

    #[test]
    fn work_begun_after_consent_is_shown_whole() {
        let begun = "2026-01-08T00:00:00.000Z";
        let shown = milestone(begun).shown_since(at(begun), &Proof::default());
        assert!(!shown.historyWithheld);
        assert_eq!(shown.milestone.score, Some(90));
        assert_eq!(shown.milestone.homeworkResponse.as_deref(), Some("mine"));
    }

    #[test]
    fn of_older_work_only_what_is_proved_is_shown() {
        let since = at("2026-01-09T00:00:00.000Z");
        let early = Some(at("2026-01-08T23:59:59.999Z"));
        let begun = "2026-01-01T00:00:00.000Z";

        let shown = milestone(begun).shown_since(since, &Proof::default());
        let m = &shown.milestone;
        assert!(shown.historyWithheld);
        assert_eq!((m.status.as_str(), m.score), (COMPLETED, None));
        assert!(m.artifacts.is_none() && m.createdAt.is_none() && m.timeSpentMinutes.is_none());
        assert!(m.quizScore.is_none() && m.homeworkResponse.is_none());
        assert!(!m.hookCompleted && !m.quizCompleted && !m.homeworkSubmitted);

        let proof = Proof {
            hook: Some(since),
            reading: early,
            homework: Some(since),
            quiz: Some(since),
            ..Proof::default()
        };
        let m = milestone(begun).shown_since(since, &proof).milestone;
        assert!(m.hookCompleted && !m.readingCompleted && m.quizCompleted);
        // The section proves the homework, but not the text that was written.
        assert!(m.homeworkSubmitted && m.homeworkResponse.is_none());

        let proof = Proof {
            answer: Some(since),
            ..Proof::default()
        };
        let m = milestone(begun).shown_since(since, &proof).milestone;
        assert_eq!(m.homeworkResponse.as_deref(), Some("mine"));

        // Completed before: all that is known is that it was touched since.
        let late = at("2026-01-11T00:00:00.000Z");
        let m = milestone(begun).shown_since(late, &proof).milestone;
        assert_eq!((m.status.as_str(), m.completedAt), ("in_progress", None));
        let mut idle = milestone(begun);
        idle.status = "not_started".into();
        assert_eq!(
            idle.shown_since(late, &proof).milestone.status,
            "not_started"
        );
    }

    #[test]
    fn a_withheld_score_is_no_zero() {
        assert_eq!(average_score([None, None].into_iter()), None);
        assert_eq!(
            average_score([Some(80), None, Some(71)].into_iter()),
            Some(76.0)
        );
        assert_eq!(average_score([Some(0)].into_iter()), Some(0.0));
    }

    /// Printed by Node's `buildConsentPreview`.
    #[test]
    fn previews_and_their_versions_are_nodes() {
        let offer = Offer {
            id: "c1".into(),
            name: "C".into(),
            band: "launch".into(),
            sitePartner: Some("S".into()),
            trackIds: names(&["b", "a", "10"]),
            facilitator: "F".into(),
        };
        let print = |row: Option<&Relation>| js::stringify_string(&Preview::new("u1", &offer, row));
        assert_eq!(
            print(None),
            r#"{"cohort":{"id":"c1","name":"C","band":"launch","sitePartner":null,"facilitatorName":"F"},"tracks":[{"slug":"b","consentedSince":null,"requested":true},{"slug":"a","consentedSince":null,"requested":true},{"slug":"10","consentedSince":null,"requested":true}],"enrollment":{"state":"none","acceptedAt":null,"source":null},"newSharing":["b","a","10"],"canConfirm":true,"reason":null,"version":"39efbd0657ca14b6d7b7c3bac5c31edfa736b476fe0baf41327ca2a22f3d03de"}"#
        );
        let mut row = Relation {
            status: "active".into(),
            source: "join_code".into(),
            acceptedAt: Some(at("2026-01-02T03:04:05.678Z")),
            snapshot: js::parse(
                r#"{"a":"2026-02-01T00:00:00.000Z","z":"x","b":"2020-01-01T00:00:00.000Z","n":5}"#,
            )
            .ok(),
        };
        assert_eq!(
            print(Some(&row)),
            r#"{"cohort":{"id":"c1","name":"C","band":"launch","sitePartner":"S","facilitatorName":"F"},"tracks":[{"slug":"b","consentedSince":"2026-01-02T03:04:05.678Z","requested":false},{"slug":"a","consentedSince":"2026-02-01T00:00:00.000Z","requested":false},{"slug":"10","consentedSince":null,"requested":true}],"enrollment":{"state":"trusted","acceptedAt":"2026-01-02T03:04:05.678Z","source":"join_code"},"newSharing":["10"],"canConfirm":true,"reason":null,"version":"fabecc7096e08579a8631822c456084ea394d9557e68045ab612073701cf585d"}"#
        );
        row.acceptedAt = None;
        row.snapshot = None;
        assert!(print(Some(&row)).contains(
            r#""state":"legacy","acceptedAt":null,"source":"join_code"},"newSharing":["b","a","10"],"canConfirm":true,"reason":null,"version":"7edacd03399978c34b9e37c5dfcb25b45e88bc1785a81c3f1ca58b129f13d646""#
        ));
        row.status = "revoked".into();
        assert_eq!(
            print(Some(&row)),
            r#"{"cohort":{"id":"c1","name":"C","band":"launch","sitePartner":null,"facilitatorName":null},"tracks":[],"enrollment":{"state":"revoked","acceptedAt":null,"source":"join_code"},"newSharing":[],"canConfirm":false,"reason":"enrollment_revoked","version":""}"#
        );
    }
}
