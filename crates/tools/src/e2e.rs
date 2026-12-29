//! `cargo bright seed --e2e`: the accounts, the class and the quiz the browser tests sign in to, and
//! their removal with `--reset`. Everybody here has an address at `@e2e.invalid`, which no mail can
//! reach, and a reset takes nothing that belongs to anybody else.

use brightboost_server::{
    db::connect,
    db::{Date, cuid},
    jobs::target::{COULD_NOT_RUN, REFUSED, Refusal, describe, is_local, is_test_name},
    js,
    services::passwords,
};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use sqlx::{Connection as _, PgConnection};

/// What the browser tests expect to find. They read the same file.
const CONTRACT: &str = include_str!("../../../cypress/fixtures/seed-contract.json");
const DOMAIN: &str = "@e2e.invalid";
const QUESTIONS: usize = 3;
const MODULE: &str = "e2e-quiz-module";
const JOIN_CODE: &str = "E2E001";
const ICONS: [&str; 3] = ["🐱", "🐶", "🦊"];
const TRACK: &str = "cyber-launch";

#[derive(Deserialize)]
struct Contract {
    teacher: Named,
    students: Vec<Named>,
    activity: Quiz,
    pathways: Pathways,
}

#[derive(Deserialize)]
struct Named {
    name: String,
}

#[derive(Deserialize)]
struct Quiz {
    title: String,
    questions: Vec<Box<RawValue>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pathways {
    facilitator_email: String,
    learners: Learners,
    cohorts: Vec<Cohort>,
    private_homework: String,
    legacy_score: i32,
}

/// Three learners who differ only in what they agreed to (#874).
#[derive(Deserialize)]
struct Learners {
    legacy: String,
    trusted: String,
    revoked: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Cohort {
    join_code: String,
    name: String,
}

/// The variables that decide, as they are set.
#[derive(Clone, Debug, Default)]
pub struct Settings {
    pub database_url: Option<String>,
    pub teacher_email: Option<String>,
    pub teacher_password: Option<String>,
}

impl Settings {
    pub fn from_env() -> Self {
        Self {
            database_url: std::env::var("DATABASE_URL").ok(),
            teacher_email: std::env::var("E2E_TEACHER_EMAIL").ok(),
            teacher_password: std::env::var("E2E_TEACHER_PASSWORD").ok(),
        }
    }

    /// A test database on this machine, by its name and its address: either alone proves nothing.
    fn database(&self) -> Result<&str, Refusal> {
        let url = self.database_url.as_deref().unwrap_or_default();
        if url.trim().is_empty() {
            return could_not("DATABASE_URL is not set.");
        }
        let Some((host, name)) = describe(url) else {
            return could_not("refusing: DATABASE_URL is not a URL. No writes performed.");
        };
        let target = format!("target host={host} database={name}: ");
        if !is_test_name(&name) {
            return refused(format!(
                "{target}refusing: database \"{name}\" is not a designated test database (its name must \
                 have test or e2e as a word, as brightboost_test has). No writes performed."
            ));
        }
        if !is_local(url) {
            return refused(format!(
                "{target}Refusing to run against production-shaped DATABASE_URL. No writes performed."
            ));
        }
        Ok(url)
    }

    fn teacher(&self) -> Result<(&str, &str), Refusal> {
        let given = |value: &'_ Option<String>| value.as_deref().is_some_and(|v| !v.is_empty());
        if !given(&self.teacher_email) {
            return could_not("E2E_TEACHER_EMAIL required.");
        }
        let email = self.teacher_email.as_deref().unwrap_or_default();
        if !email.ends_with(DOMAIN) {
            return refused(format!(
                "E2E_TEACHER_EMAIL must use the non-routable {DOMAIN} domain. No writes performed."
            ));
        }
        if !given(&self.teacher_password) {
            return could_not("E2E_TEACHER_EMAIL and E2E_TEACHER_PASSWORD are required.");
        }
        Ok((email, self.teacher_password.as_deref().unwrap_or_default()))
    }
}

fn could_not<T>(reason: impl Into<String>) -> Result<T, Refusal> {
    Err(Refusal {
        code: COULD_NOT_RUN,
        reason: reason.into(),
    })
}

fn refused<T>(reason: impl Into<String>) -> Result<T, Refusal> {
    Err(Refusal {
        code: REFUSED,
        reason: reason.into(),
    })
}

fn contract(text: &str) -> Result<Contract, Refusal> {
    let contract: Contract = match serde_json::from_str(text) {
        Ok(contract) => contract,
        Err(e) => return could_not(format!("seed-contract.json: {e}")),
    };
    if contract.activity.questions.len() != QUESTIONS {
        return could_not(format!(
            "seed-contract.json must define exactly {QUESTIONS} questions."
        ));
    }
    if contract.students.len() != ICONS.len() {
        return could_not(format!(
            "seed-contract.json must define exactly {} students.",
            ICONS.len()
        ));
    }
    Ok(contract)
}

/// Checks everything first, then does the reset and the seed in one transaction.
pub async fn seed(
    settings: &Settings,
    reset: bool,
    mut say: impl FnMut(&str),
) -> Result<(), Refusal> {
    let url = settings.database()?;
    let (email, password) = settings.teacher()?;
    let contract = contract(CONTRACT)?;
    let mut db = connect(url).await.or_else(could_not)?;
    let hash = match passwords::hash(password).await {
        Ok(hash) => hash,
        Err(e) => return could_not(format!("{e:?}")),
    };
    let mut said = Vec::new();
    let written = async {
        let mut tx = db.begin().await?;
        if reset {
            said.push("Resetting E2E records…".to_owned());
            clear(&mut tx, email, &contract, &mut said).await?;
        }
        let done = write(&mut tx, email, &hash, &contract).await?;
        tx.commit().await?;
        said.extend(done);
        Ok(())
    };
    let written = written.await;
    said.iter().for_each(|line| say(line));
    written.or_else(|e: sqlx::Error| refused(format!("the seed failed: {e}. Nothing was changed.")))
}

/// Takes back what our students finished, and leaves the rest: a running server keeps a module in memory
/// for minutes, so a test that wants a fresh start on it cannot have a new one from [`seed`].
pub async fn forget(settings: &Settings, mut say: impl FnMut(&str)) -> Result<(), Refusal> {
    let url = settings.database()?;
    let mut db = connect(url).await.or_else(could_not)?;
    let done = sqlx::query!(
        r#"DELETE FROM "Progress" p USING "Enrollment" e, "Course" c, "User" t
           WHERE e."studentId" = p."studentId" AND c.id = e."courseId" AND t.id = c."teacherId"
             AND c."joinCode" = $1 AND t.email LIKE '%' || $2"#,
        JOIN_CODE,
        DOMAIN
    )
    .execute(&mut db)
    .await;
    match done {
        Ok(done) => {
            say(&format!("progressDeleted={}", done.rows_affected()));
            Ok(())
        }
        Err(e) => refused(format!("{e}. Nothing was changed.")),
    }
}

/// Runs each statement with the same list of ids.
macro_rules! delete {
    ($tx:ident, $ids:expr, $($statement:literal)+) => {{
        let ids: &[String] = $ids;
        $(sqlx::query!($statement, ids).execute(&mut *$tx).await?;)+
    }};
}

async fn clear(
    tx: &mut PgConnection,
    teacher: &str,
    contract: &Contract,
    said: &mut Vec<String>,
) -> Result<(), sqlx::Error> {
    clear_pathways(tx, &contract.pathways).await?;

    // The join code alone does not make a class ours.
    let coded = sqlx::query!(
        r#"SELECT c.id, COALESCE(u.email LIKE '%' || $2, false) AS "ours!"
           FROM "Course" c JOIN "User" u ON u.id = c."teacherId" WHERE c."joinCode" = $1"#,
        JOIN_CODE,
        DOMAIN
    )
    .fetch_all(&mut *tx)
    .await?;
    for other in coded.iter().filter(|course| !course.ours) {
        said.push(format!(
            "SKIPPING {JOIN_CODE} course {}: its teacher is not {DOMAIN}. No delete performed for this course.",
            other.id
        ));
    }
    let mut courses: Vec<String> = coded
        .into_iter()
        .filter(|course| course.ours)
        .map(|course| course.id)
        .collect();
    let own = sqlx::query_scalar!(
        r#"SELECT c.id FROM "Course" c JOIN "User" u ON u.id = c."teacherId" WHERE u.email = $1"#,
        teacher
    );
    courses.extend(own.fetch_all(&mut *tx).await?);
    delete!(tx, &courses,
        r#"DELETE FROM "Assignment" WHERE "courseId" = ANY($1)"#
        r#"DELETE FROM "PulseResponse" WHERE "courseId" = ANY($1)"#
        r#"DELETE FROM "BenchmarkAttempt" a USING "BenchmarkAssignment" b
           WHERE b.id = a."assignmentId" AND b."courseId" = ANY($1)"#
        r#"DELETE FROM "BenchmarkAssignment" WHERE "courseId" = ANY($1)"#
        r#"DELETE FROM "ClassModuleAssignment" WHERE "courseId" = ANY($1)"#
        r#"DELETE FROM "Creation" WHERE "courseId" = ANY($1)"#
        r#"DELETE FROM "Enrollment" WHERE "courseId" = ANY($1)"#
        r#"DELETE FROM "Course" WHERE id = ANY($1)"#);

    // A lesson holds on to its unit, so the lessons go before anything of the teacher's.
    let units = sqlx::query_scalar!(
        r#"SELECT u.id FROM "Unit" u JOIN "Module" m ON m.id = u."moduleId" WHERE m.slug = $1"#,
        MODULE
    )
    .fetch_all(&mut *tx)
    .await?;
    delete!(tx, &units,
        r#"DELETE FROM "Activity" a USING "Lesson" l WHERE l.id = a."lessonId" AND l."unitId" = ANY($1)"#
        r#"DELETE FROM "Lesson" WHERE "unitId" = ANY($1)"#
        r#"DELETE FROM "Activity" WHERE "unitId" = ANY($1)"#
        r#"DELETE FROM "Unit" WHERE id = ANY($1)"#);
    delete!(
        tx,
        &[MODULE.to_owned()],
        r#"DELETE FROM "Module" WHERE slug = ANY($1)"#
    );
    delete!(tx, &[teacher.to_owned()],
        r#"DELETE FROM "Unit" u USING "User" t WHERE t.id = u."teacherId" AND t.email = ANY($1)"#
        r#"DELETE FROM "User" WHERE email = ANY($1)"#);

    let names: Vec<String> = contract.students.iter().map(|s| s.name.clone()).collect();
    let students = sqlx::query_scalar!(
        r#"SELECT id FROM "User" WHERE name = ANY($1) AND role = 'student'"#,
        &names
    )
    .fetch_all(&mut *tx)
    .await?;
    delete!(tx, &students,
        r#"DELETE FROM "Enrollment" WHERE "studentId" = ANY($1)"#
        r#"DELETE FROM "Progress" WHERE "studentId" = ANY($1)"#
        r#"DELETE FROM "User" WHERE id = ANY($1)"#);
    Ok(())
}

/// Only the cohorts with our codes whose facilitator is ours, and the four people by their address.
async fn clear_pathways(tx: &mut PgConnection, pathways: &Pathways) -> Result<(), sqlx::Error> {
    let of = &pathways.learners;
    let emails: Vec<String> = [
        &pathways.facilitator_email,
        &of.legacy,
        &of.trusted,
        &of.revoked,
    ]
    .into_iter()
    .cloned()
    .collect();
    let codes: Vec<String> = pathways
        .cohorts
        .iter()
        .map(|c| c.join_code.clone())
        .collect();
    let people = sqlx::query_scalar!(r#"SELECT id FROM "User" WHERE email = ANY($1)"#, &emails)
        .fetch_all(&mut *tx)
        .await?;
    let cohorts = sqlx::query_scalar!(
        r#"SELECT c.id FROM "PathwayCohort" c JOIN "User" u ON u.id = c."facilitatorId"
           WHERE c."joinCode" = ANY($1) AND u.email LIKE '%' || $2"#,
        &codes,
        DOMAIN
    )
    .fetch_all(&mut *tx)
    .await?;
    delete!(tx, &people,
        r#"DELETE FROM "PathwayXpEvent" WHERE "userId" = ANY($1)"#
        r#"DELETE FROM "PathwayBadge" WHERE "userId" = ANY($1)"#
        r#"DELETE FROM "PathwayDailyGoal" WHERE "userId" = ANY($1)"#
        r#"DELETE FROM "PathwayGamification" WHERE "userId" = ANY($1)"#
        r#"DELETE FROM "PathwayOnboarding" WHERE "userId" = ANY($1)"#
        r#"DELETE FROM "PathwayMilestone" WHERE "userId" = ANY($1)"#
        r#"DELETE FROM "PathwayEnrollment" WHERE "userId" = ANY($1)"#);
    delete!(tx, &cohorts,
        r#"DELETE FROM "PathwayInvite" WHERE "cohortId" = ANY($1)"#
        r#"DELETE FROM "PathwayEnrollment" WHERE "cohortId" = ANY($1)"#
        r#"DELETE FROM "PathwayCohort" WHERE id = ANY($1)"#);
    delete!(tx, &people, r#"DELETE FROM "User" WHERE id = ANY($1)"#);
    Ok(())
}

/// What the activity stores, in this order.
#[derive(Serialize)]
struct Content {
    #[serde(rename = "type")]
    kind: &'static str,
    slides: [(); 0],
    questions: Vec<js::Js>,
}

async fn write(
    tx: &mut PgConnection,
    email: &str,
    hash: &str,
    contract: &Contract,
) -> Result<[String; 10], sqlx::Error> {
    let now = Date::now();
    let [teacher, course, module, unit, lesson, activity] = std::array::from_fn(|_| cuid());
    let students: Vec<String> = contract.students.iter().map(|_| cuid()).collect();
    let names: Vec<String> = contract.students.iter().map(|s| s.name.clone()).collect();
    let icons = ICONS.map(str::to_owned);
    let questions = contract.activity.questions.iter();
    let content = Content {
        kind: "story_quiz",
        slides: [],
        questions: questions.filter_map(|q| js::parse(q.get()).ok()).collect(),
    };
    sqlx::query!(
        r#"WITH teacher AS (
             INSERT INTO "User" (id, name, email, password, role, "createdAt", "updatedAt")
             VALUES ($1, $2, $3, $4, 'teacher', $5, $5) RETURNING id),
           course AS (
             INSERT INTO "Course" (id, name, "teacherId", "joinCode", "gradeBand", "createdAt",
                                   "updatedAt")
             VALUES ($6, 'E2E Class', $1, $7, 'k2', $5, $5)),
           student AS (
             INSERT INTO "User" (id, name, email, role, "loginIcon", "createdAt", "updatedAt")
             SELECT s.id, name, 'student' || n || $11, 'student', icon, $5, $5
             FROM teacher, -- so that the teacher is stored first
                  unnest($8::text[], $9::text[], $10::text[]) WITH ORDINALITY AS s(id, name, icon, n)
             ORDER BY n
             RETURNING id)
           INSERT INTO "Enrollment" (id, "studentId", "courseId", "enrolledAt")
           SELECT $12 || lpad(to_hex(row_number() OVER ()), 4, '0'), id, $6, $5 FROM student"#,
        teacher,
        contract.teacher.name,
        email,
        hash,
        now as Date,
        course,
        JOIN_CODE,
        &students,
        &names,
        &icons,
        DOMAIN,
        brightboost_server::jobs::ids()
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        r#"WITH module AS (
             INSERT INTO "Module" (id, slug, title, description, level, published)
             VALUES ($1, $2, 'E2E Quiz Module', 'Deterministic E2E quiz module', 'K-2', true)),
           unit AS (
             INSERT INTO "Unit" (id, "moduleId", title, "order", "teacherId")
             VALUES ($3, $1, 'E2E Unit', 1, $4)),
           lesson AS (
             INSERT INTO "Lesson" (id, "unitId", title, "order") VALUES ($5, $3, 'E2E Lesson', 1))
           INSERT INTO "Activity" (id, "lessonId", "unitId", title, kind, "order", content)
           VALUES ($6, $5, $3, $7, 'INFO', 1, $8)"#,
        module,
        MODULE,
        unit,
        teacher,
        lesson,
        activity,
        contract.activity.title,
        js::stringify_string(&content)
    )
    .execute(&mut *tx)
    .await?;
    let pathways = write_pathways(tx, now, hash, &contract.pathways).await?;
    Ok([
        "Seed complete.".to_owned(),
        format!("  teacherId={teacher}"),
        format!("  courseId={course}"),
        format!("  studentIds={}", students.join(",")),
        format!("  lessonId={lesson}"),
        format!("  activityId={activity}"),
        pathways,
        "  Export for Cypress:".to_owned(),
        format!("    CYPRESS_STUDENT_ID={}", students[0]),
        format!("    CYPRESS_LESSON_ID={lesson}"),
    ])
}

/// A facilitator, two cohorts with fixed codes, and the three learners.
async fn write_pathways(
    tx: &mut PgConnection,
    now: Date,
    hash: &str,
    pathways: &Pathways,
) -> Result<String, sqlx::Error> {
    let [facilitator, legacy, trusted, revoked] = std::array::from_fn(|_| cuid());
    let cohorts: Vec<String> = pathways.cohorts.iter().map(|_| cuid()).collect();
    let codes: Vec<String> = pathways
        .cohorts
        .iter()
        .map(|c| c.join_code.clone())
        .collect();
    let names: Vec<String> = pathways.cohorts.iter().map(|c| c.name.clone()).collect();
    let of = &pathways.learners;
    let learners = [legacy.clone(), trusted.clone(), revoked.clone()];
    let emails = [of.legacy.clone(), of.trusted.clone(), of.revoked.clone()];
    let called = [
        "E2E Legacy Learner",
        "E2E Trusted Learner",
        "E2E Revoked Learner",
    ];
    sqlx::query!(
        r#"WITH facilitator AS (
             INSERT INTO "User" (id, name, email, password, role, "createdAt", "updatedAt")
             VALUES ($1, 'E2E Facilitator', $2, $3, 'teacher', $4, $4) RETURNING id),
           learner AS (
             INSERT INTO "User" (id, name, email, password, role, "userType", "ageBand", "birthYear",
                                 "createdAt", "updatedAt")
             SELECT s.id, name, email, $3, 'student', 'pathways', 'launch', 2009, $4, $4
             FROM facilitator, unnest($5::text[], $6::text[], $7::text[]) WITH ORDINALITY AS s(id, name, email, n)
             ORDER BY n)
           INSERT INTO "PathwayCohort" (id, name, band, "facilitatorId", "trackIds", "joinCode",
                                        status, "createdAt", "updatedAt")
           SELECT id, name, 'launch', $1, ARRAY[$8], code, 'active', $4, $4
           FROM unnest($9::text[], $10::text[], $11::text[]) WITH ORDINALITY AS c(id, name, code, n)
           ORDER BY n"#,
        facilitator,
        pathways.facilitator_email,
        hash,
        now as Date,
        &learners,
        &called.map(str::to_owned),
        &emails,
        TRACK,
        &cohorts,
        &names,
        &codes
    )
    .execute(&mut *tx)
    .await?;
    // The first has work from before anybody asked for consent. The second agreed on 2026-08-01, to
    // the one track there was. The third was removed by the facilitator, and the code is no way back.
    sqlx::query!(
        r#"WITH enrolled AS (
             INSERT INTO "PathwayEnrollment" (id, "userId", "cohortId", status, source, "enrolledAt",
                                              "acceptedAt", "revokedAt", "trackBoundaries")
             VALUES ($1 || '0001', $2, $5, 'active', 'legacy', $6, NULL, NULL, NULL),
                    ($1 || '0002', $3, $5, 'active', 'join_code', $6, '2026-08-01 12:00', NULL,
                     jsonb_build_object($7::text, '2026-08-01T12:00:00.000Z')),
                    ($1 || '0003', $4, $5, 'revoked', 'join_code', $6, '2026-07-01', '2026-07-15',
                     jsonb_build_object($7::text, '2026-07-01T00:00:00.000Z'))),
           worked AS (
             INSERT INTO "PathwayMilestone" (id, "userId", "trackSlug", "moduleSlug", status, score,
                                             "completedAt", "createdAt", "updatedAt",
                                             "homeworkSubmitted", "homeworkResponse")
             VALUES ($1 || '0004', $2, $7, 'cyber-foundations', 'completed', $8, '2026-01-15',
                     '2026-01-10', '2026-01-15', true, $9))
           INSERT INTO "PathwayOnboarding" ("userId", "avatarChosen", "skillsTourViewed", "startedAt",
                                            "completedAt")
           VALUES ($3, true, true, $6, '2026-08-01 12:05'), ($4, true, true, $6, '2026-07-01 00:05')"#,
        brightboost_server::jobs::ids(),
        legacy,
        trusted,
        revoked,
        cohorts[0],
        now as Date,
        TRACK,
        pathways.legacy_score,
        pathways.private_homework
    )
    .execute(&mut *tx)
    .await?;
    Ok(format!(
        "  pathways: facilitator={facilitator} cohorts={} learners={}",
        cohorts.join(","),
        learners.join(",")
    ))
}

#[cfg(test)]
mod tests;
