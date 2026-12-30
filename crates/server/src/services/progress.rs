//! `backend/src/services/progress.ts` and `reedlight.ts`.

use std::collections::{HashMap, HashSet};

use brightboost_shared::progression::advanced::{ADVANCED_ACTIVITIES, REEDLIGHT_ACTIVITY_ID};
use brightboost_shared::progression::reedlight::Condition;
use brightboost_shared::progression::stem_set_ids::STEM_SET_3_IDS;
use serde::Serialize;

use super::modules::{Activity, Lesson, Module, Unit};
use crate::db::Db;
use crate::http::reply::{Stop, refuse};

/// What a learner has finished, and the specialty they chose.
#[derive(Debug, Default)]
pub struct Standing {
    pub completed: HashSet<String>,
    pub specialty: Option<String>,
}

pub async fn standing(db: &Db, student: &str) -> Result<Standing, sqlx::Error> {
    let row = sqlx::query!(
        r#"SELECT ARRAY(SELECT "activityId" FROM "Progress"
                        WHERE "studentId" = $1 AND status = 'COMPLETED') AS "completed!",
                  (SELECT archetype::text FROM "Avatar"
                   WHERE "studentId" = $1 AND stage = 'SPECIALIZED') AS specialty"#,
        student
    )
    .fetch_one(db)
    .await?;
    Ok(Standing {
        completed: row.completed.into_iter().collect(),
        specialty: row.specialty,
    })
}

/// Whether an activity, its lesson or its module is one of the advanced ones.
pub fn is_advanced(activity: &str, slug: &str, lesson: &str) -> bool {
    ADVANCED_ACTIVITIES
        .iter()
        .any(|a| a.activity_id == activity || a.slug == slug || a.lesson_id == lesson)
}

/// The one prerequisite the server enforces: an advanced lesson needs its
/// specialty, all of Set 3 and the activity before it. It is bound to the
/// activity's own ids, so a forged slug cannot skip it.
pub fn check_advanced(
    standing: &Standing,
    activity: &str,
    activity_lesson: &str,
    slug: &str,
    lesson: &str,
) -> Result<(), Stop> {
    let Some(advanced) = ADVANCED_ACTIVITIES.iter().find(|a| {
        a.activity_id == activity
            || a.slug == slug
            || a.lesson_id == lesson
            || a.lesson_id == activity_lesson
    }) else {
        return Ok(());
    };
    if activity != advanced.activity_id
        || slug != advanced.slug
        || lesson != advanced.lesson_id
        || activity_lesson != advanced.lesson_id
    {
        return refuse(400, "Activity does not belong to this advanced lesson");
    }
    let done = |id: &str| standing.completed.contains(id);
    if advanced.prerequisite.is_some_and(|id| !done(id)) {
        return refuse(
            403,
            match advanced.specialty {
                "AI" => "Finish SparBots before starting Lantern Grove",
                "QUANTUM" => "Finish Qubit Cove before starting Lupa's Lagoon",
                _ => "Finish BioTrail before starting Reedlight Expedition",
            },
        );
    }
    if standing.specialty.as_deref() != Some(advanced.specialty)
        || !STEM_SET_3_IDS.iter().all(|id| done(id))
    {
        return refuse(
            403,
            "Complete Set 3 and choose the matching specialty before playing",
        );
    }
    Ok(())
}

/// The learner's grade band and the conditions they have reported in it, or
/// `None` for a learner in no class.
pub async fn reedlight_journal(
    db: &Db,
    student: &str,
) -> Result<Option<(String, Vec<&'static str>)>, sqlx::Error> {
    let row = sqlx::query!(
        r#"WITH band AS (
             SELECT CASE WHEN bool_or(c."gradeBand" = 'g3_5') THEN 'g3_5' ELSE 'k2' END AS name
             FROM "Enrollment" e JOIN "Course" c ON c.id = e."courseId"
             WHERE e."studentId" = $1 HAVING count(*) > 0)
           SELECT band.name AS "band!",
                  ARRAY(SELECT f."conditionId" FROM "ReedlightFinding" f
                        JOIN "Progress" p ON p.id = f."progressId"
                        WHERE p."studentId" = $1 AND p."activityId" = $2
                          AND f."gradeBand" = band.name) AS "conditions!"
           FROM band"#,
        student,
        REEDLIGHT_ACTIVITY_ID
    )
    .fetch_optional(db)
    .await?;
    Ok(row.map(|row| {
        let names = Condition::ALL.iter().map(|c| c.name());
        let done = names.filter(|name| row.conditions.iter().any(|c| c == name));
        (row.band, done.collect())
    }))
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ActivityProgress {
    #[cfg_attr(test, ts(type = "ProgressStatus"))]
    status: String,
    timeSpentS: i32,
}

pub async fn progress_in(
    db: &Db,
    student: &str,
    slug: &str,
) -> Result<HashMap<String, ActivityProgress>, sqlx::Error> {
    let rows = sqlx::query!(
        r#"SELECT "activityId", status::text AS "status!", "timeSpentS"
           FROM "Progress" WHERE "studentId" = $1 AND "moduleSlug" = $2"#,
        student,
        slug
    )
    .fetch_all(db)
    .await?;
    let rows = rows.into_iter().map(|p| {
        let progress = ActivityProgress {
            status: p.status,
            timeSpentS: p.timeSpentS,
        };
        (p.activityId, progress)
    });
    Ok(rows.collect())
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "ActivityWithProgress"))]
struct ActivityView<'a> {
    #[serde(flatten)]
    activity: &'a Activity,
    userProgress: Option<&'a ActivityProgress>,
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "LessonWithProgress"))]
struct LessonView<'a> {
    id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    unitId: Option<&'a str>,
    title: &'a str,
    order: i32,
    activities: Vec<ActivityView<'a>>,
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "UnitWithProgress"))]
struct UnitView<'a> {
    id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    moduleId: Option<&'a str>,
    title: &'a str,
    order: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    teacherId: Option<&'a str>,
    lessons: Vec<LessonView<'a>>,
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "ModuleWithProgress"))]
struct ModuleView<'a> {
    title: &'a str,
    units: Vec<UnitView<'a>>,
}

/// A module's structure with the learner's progress on every activity.
#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "ModuleProgress"))]
pub struct Aggregated<'a> {
    module: ModuleView<'a>,
}

impl<'a> Aggregated<'a> {
    pub fn new(module: &'a Module, progress: &'a HashMap<String, ActivityProgress>) -> Self {
        let activity = |activity: &'a Activity| ActivityView {
            userProgress: progress.get(&activity.id),
            activity,
        };
        let lesson = |l: &'a Lesson| LessonView {
            id: &l.id,
            unitId: l.unitId.as_deref(),
            title: &l.title,
            order: l.order,
            activities: l.activities.iter().map(activity).collect(),
        };
        let unit = |u: &'a Unit| UnitView {
            id: &u.id,
            moduleId: u.moduleId.as_deref(),
            title: &u.title,
            order: u.order,
            teacherId: u.teacherId.as_deref(),
            lessons: u.lessons.iter().map(lesson).collect(),
        };
        Self {
            module: ModuleView {
                title: &module.title,
                units: module.units.iter().map(unit).collect(),
            },
        }
    }
}
