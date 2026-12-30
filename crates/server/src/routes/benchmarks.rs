//! `backend/src/routes/benchmarks.ts` and `services/benchmarkPrerequisites.ts`:
//! the same questions before and after a class's modules.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use icu_collator::options::CollatorOptions;
use icu_collator::{Collator, CollatorBorrowed};
use serde::Serialize;

use super::schemas::time_spent;
use crate::auth::Role;
use crate::db::{Date, Json, cuid, rows};
use crate::http::reply::{Answer, OrFail, Reply, Stop, Typed, refuse};
use crate::http::route::{Req, Route, get, patch, post};
use crate::js::{self, Js, Obj, one_decimal, percent};
use crate::services::rewards::int;
use crate::zod::{Issue, Schema, array, enumeration, number, object, string};

const NO_COURSE: &str = "Course not found";
const NO_ASSIGNMENT: &str = "Assignment not found";
const NOT_ENROLLED: &str = "Not enrolled in this course";
const CLOSED: &str = "Benchmark is closed";
const FIRST_COMES_FIRST: &str = "Complete the PRE benchmark first";
/// Many times the questions of the longest benchmark.
const ANSWERS_MAX: usize = 200;
const QUESTION_ID_MAX: usize = 100;
/// Far more choices than a question has.
const CHOICE_MAX: usize = 100;

static ASSIGN: LazyLock<Schema> = LazyLock::new(|| {
    object([
        ("templateId", string().min(1)),
        ("kind", enumeration(&["PRE", "POST"])),
    ])
});
static STATUS: LazyLock<Schema> =
    LazyLock::new(|| object([("status", enumeration(&["OPEN", "CLOSED"]))]));
static ANSWERS: LazyLock<Schema> = LazyLock::new(|| {
    let answer = object([
        ("questionId", string().min(1).max(QUESTION_ID_MAX)),
        ("selectedIndex", number().int().min(0).max(CHOICE_MAX)),
    ]);
    object([
        ("answers", array(answer).min(1).max(ANSWERS_MAX)),
        ("timeSpentS", time_spent()),
    ])
});

pub fn routes() -> Vec<Route> {
    vec![
        get("/api/teacher/benchmark-templates", templates)
            .role(Role::Teacher)
            .reads(),
        post("/api/teacher/courses/:courseId/benchmarks", assign)
            .role(Role::Teacher)
            .reads(),
        get("/api/teacher/courses/:courseId/benchmarks", of_course)
            .role(Role::Teacher)
            .reads(),
        patch("/api/teacher/courses/:courseId/benchmarks/:id", set_status)
            .role(Role::Teacher)
            .reads(),
        get("/api/teacher/courses/:courseId/benchmarks/growth", growth)
            .role(Role::Teacher)
            .reads(),
        get("/api/student/courses/:courseId/benchmarks", of_student)
            .role(Role::Student)
            .reads(),
        get("/api/student/benchmarks/:assignmentId", questions)
            .role(Role::Student)
            .reads(),
        post("/api/student/benchmarks/:assignmentId/submit", submit)
            .role(Role::Student)
            .reads(),
    ]
}

/// A body that does not fit, answered with everything wrong with it, once it is
/// known whose class it is.
async fn refuse_body<T>(req: &Req, issues: &[Issue], failed: &str) -> Answer<T> {
    let course = sqlx::query_scalar!(
        r#"SELECT 1 AS "one!" FROM "Course" WHERE id = $1 AND "teacherId" = $2"#,
        req.params.get("courseId"),
        req.user()?.id
    )
    .fetch_optional(&req.app.db);
    match req.beside_session(course).await?.or_fail(failed)? {
        Some(_) => refuse_all(issues),
        None => refuse(404, NO_COURSE),
    }
}

fn refuse_all<T>(issues: &[Issue]) -> Answer<T> {
    #[derive(Serialize)]
    struct Refused<'a> {
        error: &'a [Issue],
    }
    Ok(Reply::refusal(400, &Refused { error: issues }))
}

async fn assign(req: Req) -> Answer<impl Typed> {
    const FAILED: &str = "Failed to assign benchmark";
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "NewBenchmark"))]
    struct Assignment {
        id: String,
        courseId: String,
        templateId: String,
        #[cfg_attr(test, ts(type = "BenchmarkKind"))]
        kind: String,
        #[cfg_attr(test, ts(type = "BenchmarkStatus"))]
        status: String,
        createdAt: Date,
    }
    let body = match ASSIGN.parse(&req.body) {
        Ok(body) => body,
        Err(issues) => return refuse_body(&req, &issues, FAILED).await,
    };
    let text = |key| body.get(key).and_then(Js::as_str);
    let user = req.user()?;
    let made = sqlx::query!(
        r#"WITH course AS (
             SELECT id FROM "Course" WHERE id = $5 AND "teacherId" = $1 AND ($4 OR EXISTS (
               SELECT 1 FROM "User" WHERE id = $1 AND role = $2 AND "sessionVersion" = $3))
           ), made AS (
             INSERT INTO "BenchmarkAssignment" (id, "courseId", "templateId", kind, "createdAt")
             SELECT $6, course.id, t.id, $8::text::"BenchmarkKind", $9
             FROM course, "BenchmarkTemplate" t WHERE t.id = $7
             RETURNING *)
           SELECT course.id AS course, made.id AS "id?", made."templateId" AS "templateId?",
                  made.kind::text, made.status::text, made."createdAt" AS "createdAt?: Date"
           FROM course LEFT JOIN made ON true"#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled(),
        req.params.get("courseId"),
        cuid(),
        text("templateId").map(js::storable),
        text("kind"),
        Date::now().0
    );
    let row = match req.proven(made.fetch_optional(&req.app.db)).await {
        Err(sqlx::Error::Database(error)) if error.is_unique_violation() => {
            return refuse(
                409,
                "This benchmark is already assigned for this course and kind",
            );
        }
        row => row.or_fail(FAILED)?,
    };
    let Some(row) = row else {
        return refuse(404, NO_COURSE);
    };
    let assignment = (|| {
        Some(Assignment {
            id: row.id?,
            courseId: row.course,
            templateId: row.templateId?,
            kind: row.kind?,
            status: row.status?,
            createdAt: row.createdAt?,
        })
    })();
    match assignment {
        Some(assignment) => Ok(Reply::json(201, &assignment)),
        None if !body.is_storable() => refuse(500, FAILED),
        None => refuse(404, "Template not found"),
    }
}

/// Opens or closes a benchmark.
async fn set_status(req: Req) -> Answer<impl Typed> {
    const FAILED: &str = "Failed to update benchmark";
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS))]
    struct Done {
        ok: bool,
    }
    let body = match STATUS.parse(&req.body) {
        Ok(body) => body,
        Err(issues) => return refuse_body(&req, &issues, FAILED).await,
    };
    let (user, assignment) = (req.user()?, req.params.get("id"));
    let done = sqlx::query_scalar!(
        r#"WITH course AS (
             SELECT id FROM "Course" WHERE id = $5 AND "teacherId" = $1 AND ($4 OR EXISTS (
               SELECT 1 FROM "User" WHERE id = $1 AND role = $2 AND "sessionVersion" = $3))
           ), done AS (
             UPDATE "BenchmarkAssignment" a SET status = $7::text::"BenchmarkStatus"
             FROM course WHERE a.id = $6 AND a."courseId" = course.id
             RETURNING a.id)
           SELECT EXISTS (SELECT 1 FROM done) AS "done!" FROM course"#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled(),
        req.params.get("courseId"),
        js::storable(assignment),
        body.get("status").and_then(Js::as_str)
    );
    match req
        .proven(done.fetch_optional(&req.app.db))
        .await
        .or_fail(FAILED)?
    {
        Some(true) => Ok(Reply::ok(&Done { ok: true })),
        Some(false) if !js::is_storable(assignment) => refuse(500, FAILED),
        Some(false) => refuse(404, NO_ASSIGNMENT),
        None => refuse(404, NO_COURSE),
    }
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "BenchmarkTemplate"))]
struct Template {
    id: String,
    title: String,
    gradeRange: String,
    subject: String,
}

async fn templates(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "ListedBenchmarkTemplate"))]
    struct Listed {
        id: String,
        title: String,
        gradeRange: String,
        subject: String,
        createdAt: Date,
    }
    let user = req.user()?;
    let templates = sqlx::query_as!(
        Listed,
        r#"SELECT id, title, "gradeRange", subject, "createdAt" AS "createdAt: Date"
           FROM "BenchmarkTemplate"
           WHERE ($4 OR EXISTS (
             SELECT 1 FROM "User" WHERE id = $1 AND role = $2 AND "sessionVersion" = $3))
           ORDER BY "createdAt" ASC"#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled()
    )
    .fetch_all(&req.app.db);
    let templates = req.proven(templates).await;
    let templates = templates.or_fail("Failed to fetch templates")?;
    Ok(Reply::ok(&templates))
}

async fn of_course(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "CourseBenchmark"))]
    struct Summary {
        id: String,
        #[cfg_attr(test, ts(type = "BenchmarkKind"))]
        kind: String,
        #[cfg_attr(test, ts(type = "BenchmarkStatus"))]
        status: String,
        template: Template,
        enrolledCount: i64,
        completedCount: usize,
        avgScore: Option<f64>,
        avgPercent: Option<f64>,
        createdAt: Date,
    }
    // Scores are added in the order they are stored, as Node adds them.
    let user = req.user()?;
    let rows = sqlx::query!(
        r#"SELECT (SELECT count(*) FROM "Enrollment" e WHERE e."courseId" = c.id) AS "enrolled!",
                  a.id AS "id?", a.kind::text, a.status::text,
                  a."createdAt" AS "createdAt?: Date", t.id AS "template?", t.title AS "title?",
                  t."gradeRange" AS "gradeRange?", t.subject AS "subject?",
                  done.scores AS "scores!", done.totals AS "totals!"
           FROM "Course" c
           LEFT JOIN "BenchmarkAssignment" a ON a."courseId" = c.id
           LEFT JOIN "BenchmarkTemplate" t ON t.id = a."templateId"
           LEFT JOIN LATERAL (
             SELECT COALESCE(array_agg(score), '{}') AS scores,
                    COALESCE(array_agg("totalQuestions"), '{}') AS totals
             FROM "BenchmarkAttempt" WHERE "assignmentId" = a.id) done ON true
           WHERE c.id = $1 AND c."teacherId" = $2 AND ($5 OR EXISTS (
             SELECT 1 FROM "User" WHERE id = $2 AND role = $3 AND "sessionVersion" = $4))
           ORDER BY a."createdAt" ASC"#,
        req.params.get("courseId"),
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled()
    )
    .fetch_all(&req.app.db);
    let rows = req.proven(rows).await;
    let rows = rows.or_fail("Failed to fetch benchmarks")?;
    if rows.is_empty() {
        return refuse(404, NO_COURSE);
    }
    let summaries = rows.into_iter().filter_map(|row| {
        let count = row.scores.len();
        let score: i32 = row.scores.iter().sum();
        let shares = row.scores.iter().zip(&row.totals);
        let shares: f64 = shares.fold(0.0, |sum, (s, t)| sum + f64::from(*s) / f64::from(*t));
        Some(Summary {
            id: row.id?,
            kind: row.kind?,
            status: row.status?,
            template: Template {
                id: row.template?,
                title: row.title?,
                gradeRange: row.gradeRange?,
                subject: row.subject?,
            },
            enrolledCount: row.enrolled,
            completedCount: count,
            avgScore: (count > 0).then(|| one_decimal(f64::from(score) / count as f64)),
            avgPercent: row
                .totals
                .first()
                .filter(|total| **total > 0)
                .map(|_| percent(shares / count as f64)),
            createdAt: row.createdAt?,
        })
    });
    Ok(Reply::ok(&summaries.collect::<Vec<_>>()))
}

/// Sorts as `a.localeCompare(b)` does in English. A key is made once for each
/// name; comparing two names takes the collator as long as making one key.
fn sort_by_name<T>(list: &mut [T], name: impl Fn(&T) -> &str) {
    list.sort_by_cached_key(|item| {
        let mut key = Vec::new();
        if let Some(english) = collator() {
            let Ok(()) = english.write_sort_key_to(name(item), &mut key);
        }
        key
    });
}

fn collator() -> Option<&'static CollatorBorrowed<'static>> {
    static ENGLISH: LazyLock<Option<CollatorBorrowed<'static>>> = LazyLock::new(|| {
        Collator::try_new(
            icu_locale_core::locale!("en").into(),
            CollatorOptions::default(),
        )
        .ok()
    });
    ENGLISH.as_ref()
}

#[derive(Default, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "BenchmarkGrowth"))]
struct Growth {
    templateId: Option<String>,
    templateTitle: Option<String>,
    preAssignmentId: Option<String>,
    postAssignmentId: Option<String>,
    hasPreAssignment: bool,
    hasPostAssignment: bool,
    hasPreAttempts: bool,
    hasPostAttempts: bool,
    classSummary: Option<ClassSummary>,
    students: Vec<Learner>,
    skills: Vec<Skill>,
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "BenchmarkGrowthOfClass"))]
struct ClassSummary {
    enrolledCount: usize,
    preCompleted: usize,
    postCompleted: usize,
    avgPrePercent: Option<f64>,
    avgPostPercent: Option<f64>,
    delta: Option<f64>,
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "BenchmarkGrowthOfStudent"))]
struct Learner {
    id: String,
    name: String,
    preScore: Option<i32>,
    postScore: Option<i32>,
    totalQuestions: i32,
    prePercent: Option<f64>,
    postPercent: Option<f64>,
    delta: Option<f64>,
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "BenchmarkGrowthOfSkill"))]
struct Skill {
    skillTag: Js,
    preCorrectRate: Option<f64>,
    postCorrectRate: Option<f64>,
    delta: Option<f64>,
    questionCount: usize,
}

struct Attempt {
    student: String,
    score: i32,
    total: i32,
    answers: Js,
}

/// One of a class's two benchmarks and what came in for it.
#[derive(Default)]
struct Side {
    assignment: Option<String>,
    attempts: Vec<Attempt>,
}

impl Side {
    /// Each learner's score and what it is out of.
    fn by_student(&self) -> HashMap<&str, (i32, i32)> {
        let attempts = self.attempts.iter();
        attempts
            .map(|a| (a.student.as_str(), (a.score, a.total)))
            .collect()
    }

    fn average(&self) -> Option<f64> {
        let count = self.attempts.len();
        let sum = self.attempts.iter().fold(0.0, |sum, a| {
            sum + f64::from(a.score) / f64::from(a.total) * 100.0
        });
        (count > 0).then(|| one_decimal(sum / count as f64))
    }
}

/// What came in for one skill, before and after.
struct Tally<'a> {
    tag: &'a Js,
    /// Right answers and all answers.
    before: (f64, f64),
    after: (f64, f64),
    questions: Vec<Option<&'a Js>>,
}

fn change(before: Option<f64>, after: Option<f64>) -> Option<f64> {
    let (before, after) = before.zip(after)?;
    Some(one_decimal(after - before))
}

async fn growth(req: Req) -> Answer<Growth> {
    /// An assignment, with an attempt if there is one.
    struct Row {
        assignment: String,
        before: bool,
        student: Option<String>,
        score: Option<i32>,
        total: Option<i32>,
        answers: Option<Json>,
    }
    const FAILED: &str = "Failed to fetch growth report";
    let (db, user) = (&req.app.db, req.user()?);
    let course = req.params.get("courseId");
    let asked = req.query.get("templateId").filter(|id| id.truthy());
    let wanted = asked
        .and_then(js::to_string)
        .filter(|id| js::is_storable(id));
    let is_unreadable = asked.is_some() && wanted.is_none();
    // The template asked for or else the latest assigned, the roster, and what
    // came in: one array for each column.
    let found = sqlx::query!(
        r#"SELECT chosen.id AS template, t.title AS "title?", r.students, r.names, b.*
           FROM "Course" c
           CROSS JOIN LATERAL (
             SELECT COALESCE($3::text, (SELECT "templateId" FROM "BenchmarkAssignment"
                                        WHERE "courseId" = c.id
                                        ORDER BY "createdAt" DESC LIMIT 1)) AS id) chosen
           LEFT JOIN "BenchmarkTemplate" t ON t.id = chosen.id
           CROSS JOIN LATERAL (
             SELECT array_agg(e."studentId") AS students, array_agg(s.name) AS names
             FROM "Enrollment" e CROSS JOIN LATERAL (
               SELECT name FROM "User" WHERE id = e."studentId" OFFSET 0) s
             WHERE e."courseId" = c.id) r
           CROSS JOIN LATERAL (
             SELECT array_agg(a.id) AS assignment, array_agg(a.kind = 'PRE') AS before,
                    array_agg(t."studentId") AS "student: Vec<Option<String>>",
                    array_agg(t.score) AS "score: Vec<Option<i32>>",
                    array_agg(t."totalQuestions") AS "total: Vec<Option<i32>>",
                    array_agg(t.answers) AS "answers: Vec<Option<Json>>"
             FROM "BenchmarkAssignment" a
             LEFT JOIN LATERAL (
               SELECT "studentId", score, "totalQuestions", answers::text
               FROM "BenchmarkAttempt" WHERE "assignmentId" = a.id OFFSET 0) t ON true
             WHERE a."courseId" = c.id AND a."templateId" = chosen.id) b
           WHERE c.id = $1 AND c."teacherId" = $2 AND ($6 OR EXISTS (
             SELECT 1 FROM "User" WHERE id = $2 AND role = $4 AND "sessionVersion" = $5))"#,
        course,
        user.id,
        wanted,
        user.role.as_str(),
        user.version,
        req.session.is_settled()
    )
    .fetch_optional(db);
    let Some(found) = req.proven(found).await.or_fail(FAILED)? else {
        return refuse(404, NO_COURSE);
    };
    // A course that is not there comes before a parameter that cannot be looked for.
    if is_unreadable {
        return refuse(500, FAILED);
    }
    let Some(template) = found.template else {
        return Ok(Reply::ok(&Growth::default()));
    };
    let Some(title) = found.title else {
        return refuse(404, "Template not found");
    };
    let (mut pre, mut post) = (Side::default(), Side::default());
    let rows = rows!(found => Row { assignment, before, student, score, total, answers });
    for row in rows {
        let side = if row.before { &mut pre } else { &mut post };
        side.assignment.get_or_insert(row.assignment);
        if let (Some(student), Some(score), Some(total)) = (row.student, row.score, row.total) {
            let answers = row.answers.map_or(Js::Null, |json| json.value());
            if answers.as_arr().is_none() {
                return refuse(500, FAILED);
            }
            side.attempts.push(Attempt {
                student,
                score,
                total,
                answers,
            });
        }
    }

    let (before, after) = (pre.by_student(), post.by_student());
    let ids = found.students.into_iter().flatten();
    let roster = ids.zip(found.names.into_iter().flatten());
    let mut students: Vec<Learner> = roster
        .map(|(id, name)| {
            let (before, after) = (before.get(id.as_str()), after.get(id.as_str()));
            let total = before.or(after).map_or(0, |(_, total)| *total);
            let share = |attempt: Option<&(i32, i32)>| {
                let (score, _) = attempt.filter(|_| total > 0)?;
                Some(percent(f64::from(*score) / f64::from(total)))
            };
            let (pre, post) = (share(before), share(after));
            Learner {
                name,
                preScore: before.map(|(score, _)| *score),
                postScore: after.map(|(score, _)| *score),
                totalQuestions: total,
                prePercent: pre,
                postPercent: post,
                delta: change(pre, post),
                id,
            }
        })
        .collect();
    sort_by_name(&mut students, |student| &student.name);

    let unknown = Js::from("unknown");
    let mut tallies: Vec<Tally<'_>> = Vec::new();
    for (side, is_before) in [(&pre, true), (&post, false)] {
        let answers = side.attempts.iter().filter_map(|a| a.answers.as_arr());
        for answer in answers.flatten() {
            let own = answer.get("skillTag").filter(|tag| !tag.is_null());
            let tag = own.unwrap_or(&unknown);
            let at = tallies.iter().position(|tally| tally.tag == tag);
            let at = at.unwrap_or_else(|| {
                tallies.push(Tally {
                    tag,
                    before: (0.0, 0.0),
                    after: (0.0, 0.0),
                    questions: Vec::new(),
                });
                tallies.len() - 1
            });
            let tally = &mut tallies[at];
            let (right, all) = if is_before {
                &mut tally.before
            } else {
                &mut tally.after
            };
            *all += 1.0;
            *right += f64::from(u8::from(answer.get("isCorrect").is_some_and(Js::truthy)));
            // An answer without a tag counts for "unknown", its question does not.
            let question = answer.get("questionId");
            if own.is_some() && !tally.questions.contains(&question) {
                tally.questions.push(question);
            }
        }
    }
    let skills = tallies.into_iter().map(|tally| {
        let rate = |(right, all): (f64, f64)| (all > 0.0).then(|| percent(right / all));
        let (before, after) = (rate(tally.before), rate(tally.after));
        Skill {
            skillTag: tally.tag.clone(),
            preCorrectRate: before,
            postCorrectRate: after,
            delta: change(before, after),
            questionCount: tally.questions.len(),
        }
    });
    let skills = skills.collect();
    Ok(Reply::ok(&Growth {
        templateId: Some(template),
        templateTitle: Some(title),
        hasPreAssignment: pre.assignment.is_some(),
        hasPostAssignment: post.assignment.is_some(),
        hasPreAttempts: !pre.attempts.is_empty(),
        hasPostAttempts: !post.attempts.is_empty(),
        classSummary: Some(ClassSummary {
            enrolledCount: students.len(),
            preCompleted: pre.attempts.len(),
            postCompleted: post.attempts.len(),
            avgPrePercent: pre.average(),
            avgPostPercent: post.average(),
            delta: change(pre.average(), post.average()),
        }),
        preAssignmentId: pre.assignment,
        postAssignmentId: post.assignment,
        students,
        skills,
    }))
}

/// A class's open benchmarks. The second waits for the learner's first (#889);
/// closing the first does not undo it.
async fn of_student(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "OwnBenchmarkAttempt"))]
    struct Taken {
        id: String,
        score: i32,
        totalQuestions: i32,
        createdAt: Date,
    }
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "StudentBenchmark"))]
    struct Benchmark {
        id: String,
        #[cfg_attr(test, ts(type = "BenchmarkKind"))]
        kind: String,
        template: Template,
        completed: bool,
        attempt: Option<Taken>,
        locked: bool,
    }
    let user = req.user()?;
    let rows = sqlx::query!(
        r#"SELECT a.id AS "id?", a.kind::text, t.id AS "template?", t.title AS "title?",
                  t."gradeRange" AS "gradeRange?", t.subject AS "subject?", mine.id AS "attempt?",
                  mine.score AS "score?", mine."totalQuestions" AS "total?",
                  mine."createdAt" AS "takenAt?: Date",
                  a.kind = 'POST' AND NOT EXISTS (
                    SELECT 1 FROM "BenchmarkAttempt" done
                    JOIN "BenchmarkAssignment" pre ON pre.id = done."assignmentId"
                    WHERE done."studentId" = $1 AND pre."courseId" = $2 AND pre.kind = 'PRE'
                      AND pre."templateId" = a."templateId") AS "locked?"
           FROM (SELECT 1 FROM "Enrollment" WHERE "studentId" = $1 AND "courseId" = $2) enrolled
           LEFT JOIN "BenchmarkAssignment" a ON a."courseId" = $2 AND a.status = 'OPEN'
           LEFT JOIN "BenchmarkTemplate" t ON t.id = a."templateId"
           LEFT JOIN "BenchmarkAttempt" mine
             ON mine."assignmentId" = a.id AND mine."studentId" = $1
           WHERE ($5 OR EXISTS (
             SELECT 1 FROM "User" WHERE id = $1 AND role = $3 AND "sessionVersion" = $4))
           ORDER BY a."createdAt" ASC"#,
        user.id,
        req.params.get("courseId"),
        user.role.as_str(),
        user.version,
        req.session.is_settled()
    )
    .fetch_all(&req.app.db);
    let rows = req.proven(rows).await;
    let rows = rows.or_fail("Failed to fetch benchmarks")?;
    if rows.is_empty() {
        return refuse(403, NOT_ENROLLED);
    }
    let benchmarks = rows.into_iter().filter_map(|row| {
        let attempt = (|| {
            Some(Taken {
                id: row.attempt?,
                score: row.score?,
                totalQuestions: row.total?,
                createdAt: row.takenAt?,
            })
        })();
        Some(Benchmark {
            id: row.id?,
            kind: row.kind?,
            template: Template {
                id: row.template?,
                title: row.title?,
                gradeRange: row.gradeRange?,
                subject: row.subject?,
            },
            completed: attempt.is_some(),
            attempt,
            locked: row.locked?,
        })
    });
    Ok(Reply::ok(&benchmarks.collect::<Vec<_>>()))
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "BenchmarkAttempt"))]
struct Stored {
    id: String,
    assignmentId: String,
    studentId: String,
    answers: Json,
    score: i32,
    totalQuestions: i32,
    timeSpentS: i32,
    createdAt: Date,
}

/// `services/benchmarkScoring.ts`: every question once, with a choice it has, or
/// nothing is stored (#879). So a score is never above the number of questions.
/// The answers are stored in the template's order.
fn score(questions: &[Js], given: &[Js]) -> Result<(i32, Vec<Obj>), &'static str> {
    let mut chosen = HashMap::new();
    for answer in given {
        let id = answer.get("questionId").and_then(Js::as_str);
        if chosen.insert(id, answer.get("selectedIndex")).is_some() {
            return Err("Each question may be answered once");
        }
    }
    let id = |question: &'_ Js| question.get("id").and_then(Js::as_str).map(str::to_owned);
    let known: HashSet<_> = questions.iter().map(id).collect();
    if !chosen
        .keys()
        .all(|id| known.contains(&id.map(str::to_owned)))
    {
        return Err("Answer for an unknown question");
    }
    let mut score = 0;
    let mut answers = Vec::with_capacity(questions.len());
    for question in questions {
        let id = question.get("id").and_then(Js::as_str);
        let Some(index) = chosen.get(&id).copied().flatten().and_then(Js::as_f64) else {
            return Err("Every question must be answered");
        };
        let choices = question.get("choices").and_then(Js::as_arr);
        if index >= choices.map_or(0, <[Js]>::len) as f64 {
            return Err("Answer choice is out of range");
        }
        let correct = question.get("correctIndex").and_then(Js::as_f64) == Some(index);
        score += i32::from(correct);
        let tag = question.get("skillTag").filter(|tag| **tag != Js::Null);
        let mut answer = Obj::new();
        answer.set("questionId", id);
        answer.set("selectedIndex", index);
        answer.set("isCorrect", correct);
        answer.set("skillTag", tag.cloned().unwrap_or_else(|| "unknown".into()));
        answers.push(answer);
    }
    Ok((score, answers))
}

/// Stores a learner's answers, once. What the page asked for earlier proves
/// nothing here: whether it is open, and whose turn it is, is read again.
async fn submit(req: Req) -> Answer<Stored> {
    const FAILED: &str = "Failed to submit benchmark";
    let student = &req.user()?.id;
    let row = sqlx::query!(
        r#"SELECT a.id, a.status = 'OPEN' AS "open!", t.questions::text AS "questions!: Json",
                  EXISTS (SELECT 1 FROM "Enrollment" e
                          WHERE e."studentId" = $2 AND e."courseId" = a."courseId") AS "enrolled!",
                  a.kind = 'PRE' OR EXISTS (
                    SELECT 1 FROM "BenchmarkAttempt" done
                    JOIN "BenchmarkAssignment" pre ON pre.id = done."assignmentId"
                    WHERE done."studentId" = $2 AND pre."courseId" = a."courseId"
                      AND pre.kind = 'PRE' AND pre."templateId" = a."templateId") AS "ready!"
           FROM "BenchmarkAssignment" a JOIN "BenchmarkTemplate" t ON t.id = a."templateId"
           WHERE a.id = $1"#,
        req.params.get("assignmentId"),
        student
    )
    .fetch_optional(&req.app.db);
    let Some(row) = req.beside_session(row).await?.or_fail(FAILED)? else {
        return refuse(404, NO_ASSIGNMENT);
    };
    if !row.open {
        return refuse(400, CLOSED);
    }
    if !row.enrolled {
        return refuse(403, NOT_ENROLLED);
    }
    let body = match ANSWERS.parse(&req.body) {
        Ok(body) => body,
        Err(issues) => return refuse_all(&issues),
    };
    if !row.ready {
        return refuse(403, FIRST_COMES_FIRST);
    }
    let questions = row.questions.value();
    let Some(questions) = questions.as_arr() else {
        return refuse(500, FAILED);
    };
    if questions.is_empty() {
        return refuse(400, "Benchmark has no questions");
    }
    let given = body.get("answers").and_then(Js::as_arr).unwrap_or_default();
    let (score, answers) = match score(questions, given) {
        Ok(scored) => scored,
        Err(error) => return refuse(400, error),
    };
    let total = i32::try_from(questions.len())
        .map_err(|_| Stop::Unexpected("more questions than an integer counts".to_owned()))?;
    let stored = sqlx::query_as!(
        Stored,
        r#"INSERT INTO "BenchmarkAttempt"
             (id, "assignmentId", "studentId", answers, score, "totalQuestions", "timeSpentS",
              "createdAt")
           VALUES ($1, $2, $3, $4::text::jsonb, $5, $6, $7, $8)
           RETURNING id, "assignmentId", "studentId", answers::text AS "answers!: Json", score,
                     "totalQuestions", "timeSpentS", "createdAt" AS "createdAt: Date""#,
        cuid(),
        row.id,
        student,
        js::stringify_string(&answers),
        score,
        total,
        int(body.get("timeSpentS")),
        Date::now().0
    )
    .fetch_one(&req.app.db)
    .await;
    match stored {
        Ok(attempt) => Ok(Reply::json(201, &attempt)),
        Err(sqlx::Error::Database(error)) if error.is_unique_violation() => {
            refuse(409, "Already submitted")
        }
        Err(error) => Err(error).or_fail(FAILED),
    }
}

async fn questions(req: Req) -> Answer<impl Typed> {
    const FAILED: &str = "Failed to fetch questions";
    #[derive(Serialize)]
    struct Taken {
        error: &'static str,
        attempt: Stored,
    }
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "BenchmarkQuestions"))]
    struct Questions {
        assignmentId: String,
        #[cfg_attr(test, ts(type = "BenchmarkKind"))]
        kind: String,
        templateTitle: String,
        questions: Vec<Obj>,
    }
    let user = req.user()?;
    let row = sqlx::query!(
        r#"SELECT a.id, a.kind::text AS "kind!", a.status = 'OPEN' AS "open!", t.title,
                  t.questions::text AS "questions!: Json",
                  EXISTS (SELECT 1 FROM "Enrollment" e
                          WHERE e."studentId" = $2 AND e."courseId" = a."courseId") AS "enrolled!",
                  EXISTS (SELECT 1 FROM "BenchmarkAttempt" done
                          JOIN "BenchmarkAssignment" pre ON pre.id = done."assignmentId"
                          WHERE done."studentId" = $2 AND pre."courseId" = a."courseId"
                            AND pre.kind = 'PRE' AND pre."templateId" = a."templateId") AS "ready!",
                  mine.id AS "attempt?", mine.answers::text AS "answers: Json",
                  mine.score AS "score?", mine."totalQuestions" AS "total?",
                  mine."timeSpentS" AS "seconds?", mine."createdAt" AS "takenAt?: Date"
           FROM "BenchmarkAssignment" a JOIN "BenchmarkTemplate" t ON t.id = a."templateId"
           LEFT JOIN "BenchmarkAttempt" mine
             ON mine."assignmentId" = a.id AND mine."studentId" = $2
           WHERE a.id = $1 AND ($5 OR EXISTS (
             SELECT 1 FROM "User" WHERE id = $2 AND role = $3 AND "sessionVersion" = $4))"#,
        req.params.get("assignmentId"),
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled()
    )
    .fetch_optional(&req.app.db);
    let Some(row) = req.proven(row).await.or_fail(FAILED)? else {
        return refuse(404, NO_ASSIGNMENT);
    };
    if !row.open {
        return refuse(400, CLOSED);
    }
    if !row.enrolled {
        return refuse(403, NOT_ENROLLED);
    }
    if let (Some(id), Some(answers), Some(score), Some(total), Some(seconds), Some(takenAt)) = (
        row.attempt,
        row.answers,
        row.score,
        row.total,
        row.seconds,
        row.takenAt,
    ) {
        let attempt = Stored {
            id,
            assignmentId: row.id,
            studentId: user.id.clone(),
            answers,
            score,
            totalQuestions: total,
            timeSpentS: seconds,
            createdAt: takenAt,
        };
        let taken = Taken {
            error: "Already completed",
            attempt,
        };
        return Ok(Reply::refusal(409, &taken));
    }
    if row.kind == "POST" && !row.ready {
        return refuse(403, FIRST_COMES_FIRST);
    }
    // The right answer stays here.
    let stored = row.questions.value();
    let Some(stored) = stored.as_arr() else {
        return refuse(500, FAILED);
    };
    let questions = stored.iter().map(|question| {
        let shown = ["id", "prompt", "choices", "skillTag"];
        let shown = shown.into_iter();
        shown
            .filter_map(|key| Some((key, question.get(key)?.clone())))
            .collect()
    });
    Ok(Reply::ok(&Questions {
        assignmentId: row.id,
        kind: row.kind,
        templateTitle: row.title,
        questions: questions.collect(),
    }))
}

#[cfg(test)]
mod tests {
    use super::sort_by_name;

    #[test]
    fn names_sort_as_node_sorts_them() {
        let mut names = [
            "Zoe", "émile", "Emil", "emil", "Ángel", "Andy", "ana", "_x", "Ñu", "nz", "10", "9",
        ];
        sort_by_name(&mut names, |name| name);
        let node = [
            "_x", "10", "9", "ana", "Andy", "Ángel", "emil", "Emil", "émile", "Ñu", "nz", "Zoe",
        ];
        assert_eq!(names, node);
    }
}
