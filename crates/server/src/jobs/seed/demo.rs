//! The demo accounts, their classes and what they have done so far. A person is named by their
//! email, or by their id where they have none, throughout `seed/demo.json`; a class and a cohort by
//! their join code.
//!
//! A list sorted by time needs rows of different times. Node wrote one row after another; a statement
//! here writes a table at once, and puts what such a list shows a millisecond apart.

use std::collections::{BTreeMap, HashMap};
use std::sync::LazyLock;

use serde::Deserialize;
use serde_json::value::RawValue;
use sqlx::PgConnection;
use tokio::task::JoinHandle;

use super::{Broken, ids};
use crate::db::Date;
use crate::http::reply::Stop;
use crate::js;
use crate::services::{passwords, player};

const DEMO: &str = include_str!("../../../../../seed/demo.json");

/// Each list as its statement reads it. The tests below hold the names between them together.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Demo {
    users: Box<RawValue>,
    courses: Box<RawValue>,
    enrollments: Box<RawValue>,
    progress: Box<RawValue>,
    avatars: Box<RawValue>,
    personal_bests: Box<RawValue>,
    creations: Box<RawValue>,
    pathways: Pathways,
    experiments: Box<RawValue>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Pathways {
    cohorts: Box<RawValue>,
    enrollments: Box<RawValue>,
    restarted_tracks: Box<RawValue>,
    milestones: Box<RawValue>,
    onboarded: Vec<Onboarded>,
}

/// Someone who has finished the welcome, with a badge for it and goals for today.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Onboarded {
    user: String,
    avatar_slug: String,
    mission_statement: String,
    daily_goal_level: String,
}

#[expect(
    clippy::expect_used,
    reason = "the file is compiled in and a test reads it"
)]
static ALL: LazyLock<Demo> = LazyLock::new(|| serde_json::from_str(DEMO).expect("seed/demo.json"));

/// The id of everyone the file names, as JSON from name to id. Join codes to ids likewise.
pub struct Names(String);

impl Names {
    fn new(pairs: impl IntoIterator<Item = (String, String)>) -> Self {
        let pairs: BTreeMap<String, String> = pairs.into_iter().collect();
        Self(js::stringify_string(&pairs))
    }
}

/// The hashes of the demo passwords. They take longer than everything else together, so they are
/// begun before the database answers.
pub struct Hashes(HashMap<String, JoinHandle<Result<String, Stop>>>);

impl Hashes {
    pub fn start() -> Self {
        #[derive(Deserialize)]
        struct User {
            password: Option<String>,
        }
        let users: Vec<User> = serde_json::from_str(ALL.users.get()).unwrap_or_default();
        let passwords = users.into_iter().filter_map(|user| user.password);
        Self(
            passwords
                .map(|password| {
                    let given = password.clone();
                    (
                        password,
                        tokio::spawn(async move { passwords::hash(&given).await }),
                    )
                })
                .collect(),
        )
    }

    async fn finish(self) -> Result<Names, Broken> {
        let mut done = Vec::new();
        for (password, hash) in self.0 {
            let hash = hash.await.map_err(|e| Broken::Said(e.to_string()))??;
            done.push((password, hash));
        }
        Ok(Names::new(done))
    }
}

const TEACHER: &str = "teacher@school.com";

/// The id of the teacher who owns the demo classes and every unit that is new.
pub fn teacher(people: &Names) -> Result<&str, Broken> {
    let found: Option<&str> = serde_json::from_str::<HashMap<&str, &str>>(&people.0)
        .ok()
        .and_then(|people| people.get(TEACHER).copied());
    found.ok_or_else(|| Broken::Said(format!("seed/demo.json has no {TEACHER}")))
}

/// Everyone, found by email, or by id where the file says so or gives no email. Of somebody who is
/// there already only the columns under `refresh` change.
pub async fn people(tx: &mut PgConnection, now: Date, hashes: Hashes) -> Result<Names, Broken> {
    let hashes = hashes.finish().await?;
    let rows = sqlx::query!(
        r#"WITH s AS (
             SELECT e.n, s.*, h.hash
             FROM json_array_elements($1::text::json) WITH ORDINALITY AS e(row, n),
                  json_to_record(e.row) AS s(id text, email text, "findById" bool, password text,
                    name text, role text, "userType" text, "ageBand" text, "birthYear" int,
                    grade int, "loginIcon" text, xp int, level text, streak int, refresh text[])
             LEFT JOIN json_each_text($2::text::json) AS h(password, hash)
                    ON h.password = s.password),
           found AS (
             SELECT s.n, COALESCE(a.id, b.id) IS NULL AS "isNew",
                    COALESCE(a.id, b.id, s.id, $3 || lpad(to_hex(s.n), 4, '0')) AS id
             FROM s
             LEFT JOIN "User" a ON a.id = s.id AND (s."findById" OR s.email IS NULL)
             LEFT JOIN "User" b ON b.email = s.email),
           refreshed AS (
             UPDATE "User" u
             SET password = CASE WHEN 'password' = ANY(s.refresh) THEN s.hash ELSE u.password END,
                 name = CASE WHEN 'name' = ANY(s.refresh) THEN s.name ELSE u.name END,
                 "loginIcon" = CASE WHEN 'loginIcon' = ANY(s.refresh)
                                    THEN s."loginIcon" ELSE u."loginIcon" END,
                 grade = CASE WHEN 'grade' = ANY(s.refresh) THEN s.grade ELSE u.grade END,
                 xp = CASE WHEN 'xp' = ANY(s.refresh) THEN s.xp ELSE u.xp END,
                 streak = CASE WHEN 'streak' = ANY(s.refresh) THEN s.streak ELSE u.streak END,
                 "userType" = CASE WHEN 'userType' = ANY(s.refresh)
                                   THEN s."userType" ELSE u."userType" END,
                 "ageBand" = CASE WHEN 'ageBand' = ANY(s.refresh)
                                  THEN s."ageBand" ELSE u."ageBand" END,
                 "birthYear" = CASE WHEN 'birthYear' = ANY(s.refresh)
                                    THEN s."birthYear" ELSE u."birthYear" END,
                 "updatedAt" = $4
             FROM s JOIN found f USING (n)
             WHERE u.id = f.id AND NOT f."isNew" AND cardinality(s.refresh) > 0),
           made AS (
             INSERT INTO "User" (id, email, password, name, role, "userType", "ageBand", "birthYear",
                                 grade, "loginIcon", xp, level, streak, "createdAt", "updatedAt")
             SELECT f.id, s.email, s.hash, s.name, s.role, COALESCE(s."userType", 'k8'),
                    s."ageBand", s."birthYear", s.grade, s."loginIcon", COALESCE(s.xp, 0),
                    COALESCE(s.level, 'Explorer'), COALESCE(s.streak, 0), $4, $4
             FROM s JOIN found f USING (n) WHERE f."isNew" ORDER BY s.n)
           SELECT COALESCE(s.email, s.id) AS "name!", f.id AS "id!" FROM s JOIN found f USING (n)"#,
        ALL.users.get(),
        hashes.0,
        ids(),
        now as Date
    )
    .fetch_all(tx)
    .await?;
    Ok(Names::new(rows.into_iter().map(|row| (row.name, row.id))))
}

pub async fn courses(
    tx: &mut PgConnection,
    now: Date,
    people: &Names,
) -> Result<Names, sqlx::Error> {
    let rows = sqlx::query!(
        r#"WITH s AS (
             SELECT e.n, s.*, t.id AS owner
             FROM json_array_elements($1::text::json) WITH ORDINALITY AS e(row, n),
                  json_to_record(e.row) AS s("joinCode" text, name text, teacher text,
                                             "gradeBand" text, refresh text[])
             JOIN json_each_text($2::text::json) AS t(name, id) ON t.name = s.teacher),
           refreshed AS (
             UPDATE "Course" c
             SET "gradeBand" = CASE WHEN 'gradeBand' = ANY(s.refresh)
                                    THEN s."gradeBand" ELSE c."gradeBand" END,
                 "teacherId" = CASE WHEN 'teacher' = ANY(s.refresh)
                                    THEN s.owner ELSE c."teacherId" END,
                 "updatedAt" = $4
             FROM s WHERE c."joinCode" = s."joinCode"
             RETURNING c."joinCode", c.id),
           made AS (
             INSERT INTO "Course" (id, name, "joinCode", "teacherId", "gradeBand", "createdAt",
                                   "updatedAt")
             SELECT $3 || lpad(to_hex(s.n), 4, '0'), s.name, s."joinCode", s.owner, s."gradeBand",
                    $4::timestamp + s.n * interval '1 millisecond', $4
             FROM s WHERE NOT EXISTS (SELECT 1 FROM "Course" c WHERE c."joinCode" = s."joinCode")
             ORDER BY s.n
             RETURNING "joinCode", id)
           SELECT "joinCode" AS "code!", id AS "id!" FROM refreshed
           UNION ALL SELECT "joinCode", id FROM made"#,
        ALL.courses.get(),
        people.0,
        ids(),
        now as Date
    )
    .fetch_all(tx)
    .await?;
    Ok(Names::new(rows.into_iter().map(|row| (row.code, row.id))))
}

/// Who is in which class, what they finished and what they made.
pub async fn classwork(
    tx: &mut PgConnection,
    now: Date,
    people: &Names,
    courses: &Names,
) -> Result<String, sqlx::Error> {
    enroll(tx, now, people, courses).await?;
    let done = sqlx::query!(
        r#"INSERT INTO "Progress" (id, "studentId", "activityId", "moduleSlug", status, "timeSpentS",
                                   "updatedAt")
           SELECT $3 || lpad(to_hex(e.n), 4, '0'), p.id, s.activity, s.module, 'COMPLETED',
                  s."timeSpentS", $4::timestamp + e.n * interval '1 millisecond'
           FROM json_array_elements($1::text::json) WITH ORDINALITY AS e(row, n),
                json_to_record(e.row) AS s(student text, activity text, module text, "timeSpentS" int)
           JOIN json_each_text($2::text::json) AS p(name, id) ON p.name = s.student
           ORDER BY e.n
           ON CONFLICT ("studentId", "activityId") DO UPDATE
           SET status = EXCLUDED.status, "timeSpentS" = EXCLUDED."timeSpentS",
               "updatedAt" = EXCLUDED."updatedAt""#,
        ALL.progress.get(),
        people.0,
        ids(),
        now as Date
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        r#"WITH s AS (
             SELECT e.n, s.*, p.id AS owner
             FROM json_array_elements($1::text::json) WITH ORDINALITY AS e(row, n),
                  json_to_record(e.row) AS s(student text, level int, xp int, speed int, control int,
                                             focus int, refresh bool)
             JOIN json_each_text($2::text::json) AS p(name, id) ON p.name = s.student),
           refreshed AS (
             UPDATE "Avatar" a
             SET level = s.level, xp = s.xp, speed = s.speed, control = s.control, focus = s.focus
             FROM s WHERE a."studentId" = s.owner AND s.refresh)
           INSERT INTO "Avatar" (id, "studentId", level, xp, speed, control, focus)
           SELECT $3 || lpad(to_hex(s.n), 4, '0'), s.owner, s.level, s.xp, s.speed, s.control, s.focus
           FROM s WHERE NOT EXISTS (SELECT 1 FROM "Avatar" a WHERE a."studentId" = s.owner)
           ORDER BY s.n"#,
        ALL.avatars.get(),
        people.0,
        ids()
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        r#"INSERT INTO "GamePersonalBest"
             (id, "studentId", "gameKey", "bestScore", "lastScore", "bestStreak",
              "bestRoundsCompleted", "playCount", "firstPlayedAt", "lastPlayedAt")
           SELECT $3 || lpad(to_hex(e.n), 4, '0'), p.id, s."gameKey", s."bestScore", s."lastScore",
                  s."bestStreak", s."bestRoundsCompleted", s."playCount", $4,
                  $4::timestamp + e.n * interval '1 millisecond'
           FROM json_array_elements($1::text::json) WITH ORDINALITY AS e(row, n),
                json_to_record(e.row) AS s(student text, "gameKey" text, "bestScore" int,
                  "lastScore" int, "bestStreak" int, "bestRoundsCompleted" int, "playCount" int)
           JOIN json_each_text($2::text::json) AS p(name, id) ON p.name = s.student
           ORDER BY e.n
           ON CONFLICT ("studentId", "gameKey") DO UPDATE
           SET "bestScore" = EXCLUDED."bestScore", "lastScore" = EXCLUDED."lastScore",
               "bestStreak" = EXCLUDED."bestStreak",
               "bestRoundsCompleted" = EXCLUDED."bestRoundsCompleted""#,
        ALL.personal_bests.get(),
        people.0,
        ids(),
        now as Date
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        r#"INSERT INTO "Creation" (id, "authorId", "courseId", type, title, content, status,
                                   encouragements, "createdAt", "updatedAt")
           SELECT s.id, p.id, c.id, s.type, s.content->>'name', s.content,
                  s.status::"CreationStatus", s.encouragements, $4, $4
           FROM json_array_elements($1::text::json) WITH ORDINALITY AS e(row, n),
                json_to_record(e.row) AS s(id text, author text, course text, type text, status text,
                                           encouragements int, content jsonb)
           JOIN json_each_text($2::text::json) AS p(name, id) ON p.name = s.author
           JOIN json_each_text($3::text::json) AS c(name, id) ON c.name = s.course
           ORDER BY e.n
           ON CONFLICT (id) DO UPDATE
           SET "authorId" = EXCLUDED."authorId", "courseId" = EXCLUDED."courseId",
               type = EXCLUDED.type, title = EXCLUDED.title, content = EXCLUDED.content,
               status = EXCLUDED.status, encouragements = EXCLUDED.encouragements,
               "updatedAt" = EXCLUDED."updatedAt""#,
        ALL.creations.get(),
        people.0,
        courses.0,
        now as Date
    )
    .execute(&mut *tx)
    .await?;
    let games = assign_games(tx, now).await?;
    Ok(format!(
        "seeded the demo classes: {} finished activities, {games} assigned games",
        done.rows_affected()
    ))
}

/// A learner marked `only` leaves every other class. The client shows grades 3 to 5 to whoever is
/// in one such class, so a second class would change what a demo account sees (#700).
async fn enroll(
    tx: &mut PgConnection,
    now: Date,
    people: &Names,
    courses: &Names,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        r#"WITH s AS (
             SELECT e.n, s."only", p.id AS student, c.id AS course
             FROM json_array_elements($1::text::json) WITH ORDINALITY AS e(row, n),
                  json_to_record(e.row) AS s(student text, course text, "only" bool)
             JOIN json_each_text($2::text::json) AS p(name, id) ON p.name = s.student
             JOIN json_each_text($3::text::json) AS c(name, id) ON c.name = s.course),
           left_behind AS (
             DELETE FROM "Enrollment" e USING s
             WHERE s."only" AND e."studentId" = s.student AND e."courseId" <> s.course)
           INSERT INTO "Enrollment" (id, "studentId", "courseId", "enrolledAt")
           SELECT $4 || lpad(to_hex(n), 4, '0'), student, course, $5 FROM s ORDER BY n
           ON CONFLICT ("studentId", "courseId") DO NOTHING"#,
        ALL.enrollments.get(),
        people.0,
        courses.0,
        ids(),
        now as Date
    )
    .execute(tx)
    .await?;
    Ok(())
}

/// The class that shows grades 3 to 5 gets the game of every family, in the order of their titles.
/// What a teacher added or locked there stays.
async fn assign_games(tx: &mut PgConnection, now: Date) -> Result<u64, sqlx::Error> {
    let assigned = sqlx::query!(
        r#"INSERT INTO "ClassModuleAssignment" (id, "courseId", "moduleVariantId", "orderIndex",
                                                "assignedAt")
           SELECT $3 || lpad(to_hex(g.place), 4, '0'), c.id, g.id, g.place - 1, $4
           FROM json_array_elements($1::text::json) AS e(row)
           JOIN "Course" c ON c."joinCode" = e.row->>'joinCode'
           CROSS JOIN (
             SELECT v.id, row_number() OVER (ORDER BY v.title, v.id) AS place
             FROM "ModuleVariant" v JOIN "ModuleFamily" f ON f.id = v."familyId"
             WHERE f.key = ANY($2) AND v.band = 'g3_5' AND v.version = 'playable-1') g
           WHERE (e.row->>'assignGames')::bool
           ORDER BY g.place
           ON CONFLICT ("courseId", "moduleVariantId") DO UPDATE
           SET "orderIndex" = EXCLUDED."orderIndex""#,
        ALL.courses.get(),
        &super::curriculum::family_keys(),
        ids(),
        now as Date
    )
    .execute(tx)
    .await?;
    Ok(assigned.rows_affected())
}

/// Cohorts, learners and their work in Pathways, and the experiment on the administrator's page.
pub async fn pathways(
    tx: &mut PgConnection,
    now: Date,
    people: &Names,
) -> Result<String, sqlx::Error> {
    let of = &ALL.pathways;
    let cohorts = cohorts(tx, now, people).await?;
    sqlx::query!(
        r#"INSERT INTO "PathwayEnrollment" AS old (id, "userId", "cohortId", status, source,
                                                   "enrolledAt", "acceptedAt")
           SELECT $4 || lpad(to_hex(e.n), 4, '0'), p.id, c.id, COALESCE(s.status, 'active'), s.source,
                  $5, s."acceptedAt"
           FROM json_array_elements($1::text::json) WITH ORDINALITY AS e(row, n),
                json_to_record(e.row) AS s(learner text, cohort text, status text, source text,
                                           "acceptedAt" timestamp)
           JOIN json_each_text($2::text::json) AS p(name, id) ON p.name = s.learner
           JOIN json_each_text($3::text::json) AS c(name, id) ON c.name = s.cohort
           ORDER BY e.n
           ON CONFLICT ("userId", "cohortId") DO UPDATE
           SET source = EXCLUDED.source, "acceptedAt" = EXCLUDED."acceptedAt",
               -- Only an ended cohort says how its learners ended.
               status = CASE EXCLUDED.status WHEN 'active' THEN old.status ELSE EXCLUDED.status END"#,
        of.enrollments.get(),
        people.0,
        cohorts.0,
        ids(),
        now as Date
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        r#"DELETE FROM "PathwayMilestone" m
           USING json_array_elements($1::text::json) AS e(row),
                 json_each_text($2::text::json) AS p(name, id)
           WHERE p.name = e.row->>'learner' AND m."userId" = p.id
             AND m."trackSlug" = e.row->>'track'"#,
        of.restarted_tracks.get(),
        people.0
    )
    .execute(&mut *tx)
    .await?;
    let work = sqlx::query!(
        r#"INSERT INTO "PathwayMilestone"
             (id, "userId", "trackSlug", "moduleSlug", status, score, "completedAt",
              "hookCompleted", "readingCompleted", "lessonCompleted", "practiceCompleted",
              "homeworkSubmitted", "homeworkResponse", "quizCompleted", "quizScore",
              "timeSpentMinutes", "createdAt", "updatedAt")
           SELECT $3 || lpad(to_hex(e.n), 4, '0'), p.id, s.track, s.module, s.status, s.score,
                  COALESCE(s."completedAt", $4::timestamp - make_interval(days => s."completedDaysAgo")),
                  true, true, true, s.status = 'completed', s.status = 'completed',
                  s."homeworkResponse", s."quizScore" IS NOT NULL, s."quizScore",
                  s."timeSpentMinutes", $4, $4
           FROM json_array_elements($1::text::json) WITH ORDINALITY AS e(row, n),
                json_to_record(e.row) AS s(learner text, track text, module text, status text,
                  score int, "completedAt" timestamp, "completedDaysAgo" int, "quizScore" int,
                  "homeworkResponse" text, "timeSpentMinutes" int)
           JOIN json_each_text($2::text::json) AS p(name, id) ON p.name = s.learner
           ORDER BY e.n
           ON CONFLICT ("userId", "trackSlug", "moduleSlug") DO UPDATE
           SET status = EXCLUDED.status, score = EXCLUDED.score,
               "completedAt" = EXCLUDED."completedAt", "hookCompleted" = true,
               "readingCompleted" = true, "lessonCompleted" = true,
               "practiceCompleted" = EXCLUDED."practiceCompleted",
               "homeworkSubmitted" = EXCLUDED."homeworkSubmitted",
               "homeworkResponse" = EXCLUDED."homeworkResponse",
               "quizCompleted" = EXCLUDED."quizCompleted", "quizScore" = EXCLUDED."quizScore",
               "timeSpentMinutes" = EXCLUDED."timeSpentMinutes", "updatedAt" = EXCLUDED."updatedAt""#,
        of.milestones.get(),
        people.0,
        ids(),
        now as Date
    )
    .execute(&mut *tx)
    .await?;
    onboard(tx, now, people).await?;
    sqlx::query!(
        r#"INSERT INTO "Experiment" (id, slug, name, hypothesis, metric, status, "trafficSplit",
                                     "createdBy", "createdAt")
           SELECT $3 || lpad(to_hex(e.n), 4, '0'), s.slug, s.name, s.hypothesis, s.metric, s.status,
                  s."trafficSplit", p.id, $4
           FROM json_array_elements($1::text::json) WITH ORDINALITY AS e(row, n),
                json_to_record(e.row) AS s(slug text, name text, hypothesis text, metric text,
                                           status text, "trafficSplit" int, "createdBy" text)
           JOIN json_each_text($2::text::json) AS p(name, id) ON p.name = s."createdBy"
           ORDER BY e.n
           ON CONFLICT (slug) DO NOTHING"#,
        ALL.experiments.get(),
        people.0,
        ids(),
        now as Date
    )
    .execute(tx)
    .await?;
    Ok(format!(
        "seeded Pathways: {} modules of work",
        work.rows_affected()
    ))
}

/// A later run gives a cohort its facilitator and status back; one that says `details` everything
/// but its name, band and tracks.
async fn cohorts(tx: &mut PgConnection, now: Date, people: &Names) -> Result<Names, sqlx::Error> {
    let rows = sqlx::query!(
        r#"WITH s AS (
             SELECT e.n, s.*, p.id AS owner, s.refresh = 'details' AS details
             FROM json_array_elements($1::text::json) WITH ORDINALITY AS e(row, n),
                  json_to_record(e.row) AS s("joinCode" text, name text, band text,
                    "sitePartner" text, facilitator text, "trackIds" text[], status text,
                    description text, "maxEnrollment" int, "startDate" timestamp,
                    "endDate" timestamp, notes jsonb, refresh text)
             JOIN json_each_text($2::text::json) AS p(name, id) ON p.name = s.facilitator),
           refreshed AS (
             UPDATE "PathwayCohort" c
             SET "facilitatorId" = s.owner, status = s.status,
                 description = CASE WHEN details THEN s.description ELSE c.description END,
                 "maxEnrollment" = CASE WHEN details THEN s."maxEnrollment"
                                        ELSE c."maxEnrollment" END,
                 "startDate" = CASE WHEN details THEN s."startDate" ELSE c."startDate" END,
                 "endDate" = CASE WHEN details THEN s."endDate" ELSE c."endDate" END,
                 "sitePartner" = CASE WHEN details THEN s."sitePartner" ELSE c."sitePartner" END,
                 notes = CASE WHEN details THEN s.notes ELSE c.notes END,
                 "updatedAt" = $4
             FROM s WHERE c."joinCode" = s."joinCode"
             RETURNING c."joinCode", c.id),
           made AS (
             INSERT INTO "PathwayCohort"
               (id, name, band, "sitePartner", "facilitatorId", "trackIds", "joinCode", status,
                description, "maxEnrollment", "startDate", "endDate", notes, "createdAt",
                "updatedAt")
             SELECT $3 || lpad(to_hex(s.n), 4, '0'), s.name, s.band, s."sitePartner", s.owner,
                    s."trackIds", s."joinCode", s.status, s.description, s."maxEnrollment",
                    s."startDate", s."endDate", s.notes,
                    $4::timestamp + s.n * interval '1 millisecond', $4
             FROM s
             WHERE NOT EXISTS (SELECT 1 FROM "PathwayCohort" c WHERE c."joinCode" = s."joinCode")
             ORDER BY s.n
             RETURNING "joinCode", id)
           SELECT "joinCode" AS "code!", id AS "id!" FROM refreshed
           UNION ALL SELECT "joinCode", id FROM made"#,
        ALL.pathways.cohorts.get(),
        people.0,
        ids(),
        now as Date
    )
    .fetch_all(tx)
    .await?;
    Ok(Names::new(rows.into_iter().map(|row| (row.code, row.id))))
}

/// The welcome is done again on every run, so that a demo opens the same way each time. The badge
/// and the goals of a day are made once: somebody may have worked on them.
async fn onboard(tx: &mut PgConnection, now: Date, people: &Names) -> Result<(), sqlx::Error> {
    const BADGE: &str = "getting_started";
    let all = &ALL.pathways.onboarded;
    let list =
        |of: fn(&Onboarded) -> &String| all.iter().map(|o| of(o).clone()).collect::<Vec<_>>();
    let goals = |o: &Onboarded| js::stringify_string(&player::targets(Some(&o.daily_goal_level)));
    sqlx::query!(
        r#"WITH s AS (
             SELECT s.*, p.id AS person
             FROM unnest($1::text[], $2::text[], $3::text[], $4::text[], $5::text[])
                  WITH ORDINALITY AS s(name, avatar, mission, level, goals, n)
             JOIN json_each_text($6::text::json) AS p(name, id) ON p.name = s.name),
           welcomed AS (
             INSERT INTO "PathwayOnboarding"
               ("userId", "avatarChosen", "avatarSlug", "skillsTourViewed", "skillsTourSkipped",
                "missionStatement", "dailyGoalLevel", "toolboxIntroSeen", "startedAt",
                "completedAt")
             SELECT person, true, avatar, true, false, mission, level, false, $8, $8 FROM s
             ORDER BY n
             ON CONFLICT ("userId") DO UPDATE
             SET "avatarChosen" = true, "avatarSlug" = EXCLUDED."avatarSlug",
                 "skillsTourViewed" = true, "skillsTourSkipped" = false,
                 "missionStatement" = EXCLUDED."missionStatement",
                 "dailyGoalLevel" = EXCLUDED."dailyGoalLevel", "toolboxIntroSeen" = false,
                 "completedAt" = EXCLUDED."completedAt"),
           earned AS (
             INSERT INTO "PathwayBadge" (id, "userId", slug, metadata, "earnedAt")
             SELECT $7 || lpad(to_hex(n), 4, '0'), person, $9,
                    '{"backfilled": true, "source": "seed"}', $8
             FROM s ORDER BY n
             ON CONFLICT ("userId", slug) DO NOTHING)
           INSERT INTO "PathwayDailyGoal" (id, "userId", date, goals, "createdAt", "updatedAt")
           SELECT $7 || lpad(to_hex(n), 4, '0'), person, $10, goals::jsonb, $8, $8 FROM s ORDER BY n
           ON CONFLICT ("userId", date) DO NOTHING"#,
        &list(|o| &o.user),
        &list(|o| &o.avatar_slug),
        &list(|o| &o.mission_statement),
        &list(|o| &o.daily_goal_level),
        &all.iter().map(goals).collect::<Vec<_>>(),
        people.0,
        ids(),
        now as Date,
        BADGE,
        now.0.date()
    )
    .execute(tx)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use serde_json::Value;

    use super::*;

    /// The keys each statement reads, and those a row must have.
    const LISTS: [(&str, &str, &str); 13] = [
        (
            "/users",
            "id email findById password userType ageBand birthYear grade loginIcon xp level streak",
            "name role refresh",
        ),
        (
            "/courses",
            "assignGames",
            "joinCode name teacher gradeBand refresh",
        ),
        ("/enrollments", "only", "student course"),
        ("/progress", "", "student activity module timeSpentS"),
        (
            "/avatars",
            "",
            "student level xp speed control focus refresh",
        ),
        (
            "/personalBests",
            "",
            "student gameKey bestScore lastScore bestStreak bestRoundsCompleted playCount",
        ),
        (
            "/creations",
            "",
            "id author course type status encouragements content",
        ),
        (
            "/pathways/cohorts",
            "",
            "joinCode name band sitePartner facilitator trackIds status description maxEnrollment \
             startDate endDate notes refresh",
        ),
        (
            "/pathways/enrollments",
            "status",
            "learner cohort source acceptedAt",
        ),
        ("/pathways/restartedTracks", "", "learner track"),
        (
            "/pathways/milestones",
            "score completedAt completedDaysAgo quizScore homeworkResponse",
            "learner track module status timeSpentMinutes",
        ),
        (
            "/pathways/onboarded",
            "",
            "user avatarSlug missionStatement dailyGoalLevel",
        ),
        (
            "/experiments",
            "",
            "slug name hypothesis metric status trafficSplit createdBy",
        ),
    ];

    fn rows<'a>(file: &'a Value, list: &str) -> &'a Vec<Value> {
        file.pointer(list)
            .and_then(Value::as_array)
            .expect("a list")
    }

    /// What is wrong with the file: a statement drops a row whose names it cannot find, and does
    /// not see a key it does not know.
    fn problems(file: &Value) -> Vec<String> {
        let mut out = Vec::new();
        for (list, may, must) in LISTS {
            let (may, must) = (
                may.split_whitespace().collect::<HashSet<_>>(),
                must.split_whitespace().collect::<HashSet<_>>(),
            );
            for row in rows(file, list).iter().filter_map(Value::as_object) {
                let keys: HashSet<&str> = row.keys().map(String::as_str).collect();
                out.extend(
                    must.difference(&keys)
                        .map(|k| format!("{list}: {k} is missing")),
                );
                let known: HashSet<_> = may.union(&must).copied().collect();
                out.extend(
                    keys.difference(&known)
                        .map(|k| format!("{list}: nothing reads {k}")),
                );
            }
        }
        let named = |list: &str, keys: &[&str]| -> Vec<String> {
            let name = |row: &Value| {
                let text = |key: &&str| row.get(key)?.as_str().map(str::to_owned);
                keys.iter().find_map(text)
            };
            rows(file, list).iter().filter_map(name).collect()
        };
        let people = named("/users", &["email", "id"]);
        let classes = named("/courses", &["joinCode"]);
        let cohorts = named("/pathways/cohorts", &["joinCode"]);
        for (list, key, known) in [
            ("/courses", "teacher", &people),
            ("/enrollments", "student", &people),
            ("/enrollments", "course", &classes),
            ("/progress", "student", &people),
            ("/avatars", "student", &people),
            ("/personalBests", "student", &people),
            ("/creations", "author", &people),
            ("/creations", "course", &classes),
            ("/pathways/cohorts", "facilitator", &people),
            ("/pathways/enrollments", "learner", &people),
            ("/pathways/enrollments", "cohort", &cohorts),
            ("/pathways/restartedTracks", "learner", &people),
            ("/pathways/milestones", "learner", &people),
            ("/pathways/onboarded", "user", &people),
            ("/experiments", "createdBy", &people),
        ] {
            let unknown = named(list, &[key])
                .into_iter()
                .filter(|n| !known.contains(n));
            out.extend(unknown.map(|n| format!("{list}: nobody and nothing is called {n}")));
        }
        out
    }

    #[test]
    fn every_name_and_key_of_the_file_is_known() {
        let file: Value = serde_json::from_str(DEMO).unwrap();
        assert_eq!(problems(&file), Vec::<String>::new());
        assert!(teacher(&Names::new([(TEACHER.to_owned(), "t".to_owned())])).is_ok());
        assert!(!ALL.users.get().is_empty());

        // Planted: a name nobody has, and a key nothing reads.
        let planted = DEMO
            .replacen(r#""student": "star-luna""#, r#""student": "star-lunar""#, 1)
            .replacen(r#""loginIcon""#, r#""loginicon""#, 1);
        let found = problems(&serde_json::from_str(&planted).unwrap());
        assert_eq!(found.len(), 2, "{found:?}");
    }

    /// #698: the class whose children sign in with a picture. A PIN would change how.
    #[test]
    fn the_picture_login_class_has_children_with_pictures() {
        let file: Value = serde_json::from_str(DEMO).unwrap();
        let class = rows(&file, "/courses")
            .iter()
            .find(|c| c["joinCode"] == "STARS1");
        assert_eq!(class.unwrap()["gradeBand"], "k2");
        let children: Vec<_> = rows(&file, "/users")
            .iter()
            .filter(|u| u.get("email").is_none())
            .collect();
        assert_eq!(children.len(), 3);
        for child in children {
            assert!(child.get("loginIcon").is_some() && child.get("password").is_none());
        }
    }
}
