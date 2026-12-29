//! `docs/ops/benchmark-attempt-inspection.sql` (#879), which the owner runs on the real database:
//! it finds every malformed attempt, says why, and leaves a good one alone.

use std::collections::BTreeMap;

use brightboost_parity::scratch::on_a_database;
use brightboost_server::release::{Mode, release};
use sqlx::{Connection as _, PgConnection, Row as _};

const QUERY: &str = include_str!("../../../docs/ops/benchmark-attempt-inspection.sql");

const CLASS: &str = r#"
INSERT INTO "User" (id, name, role, "updatedAt") VALUES ('t', 'T', 'teacher', now());
INSERT INTO "Course" (id, name, "teacherId", "joinCode", kind, "updatedAt")
VALUES ('c', 'Class', 't', 'JC879Q', 'class', now());
INSERT INTO "BenchmarkTemplate" (id, title, "gradeRange", subject, questions)
VALUES ('m', 'Readiness', 'K-2', 'STEM', '[
  {"id": "q1", "prompt": "1", "choices": ["a", "b", "c"], "correctIndex": 0, "skillTag": "count"},
  {"id": "q2", "prompt": "2", "choices": ["a", "b", "c"], "correctIndex": 1, "skillTag": "count"},
  {"id": "q3", "prompt": "3", "choices": ["a", "b"], "correctIndex": 1, "skillTag": "shape"},
  {"id": "q4", "prompt": "4", "choices": ["a", "b", "c", "d"], "correctIndex": 3, "skillTag": "shape"},
  {"id": "q5", "prompt": "5", "choices": ["a", "b"], "correctIndex": 0, "skillTag": "pattern"}]');
INSERT INTO "BenchmarkAssignment" (id, "courseId", "templateId", kind) VALUES ('s', 'c', 'm', 'PRE');
"#;

const BAD_INDEX: &str = "choice index out of range or not an integer";
/// Right, wrong, right, wrong, right: 3 of 5.
const GOOD: [(&str, &str); 5] = [
    ("q1", "0"),
    ("q2", "0"),
    ("q3", "1"),
    ("q4", "0"),
    ("q5", "0"),
];

/// Name, answers, score, total; then the reasons, the bad indexes and the score of a repair.
type Case = (
    &'static str,
    String,
    i32,
    i32,
    &'static str,
    i32,
    Option<i32>,
);
type Answers<'a> = Vec<(&'a str, &'a str)>;

/// The good answers, with one of them (from 1) replaced.
fn but<'a>(which: usize, answer: (&'a str, &'a str)) -> Answers<'a> {
    let mut answers = GOOD.to_vec();
    answers[which - 1] = answer;
    answers
}

fn json(answers: &Answers<'_>) -> String {
    let one = |(id, index): &(&str, &str)| {
        format!(r#"{{"questionId": "{id}", "selectedIndex": {index}}}"#)
    };
    format!(
        "[{}]",
        answers.iter().map(one).collect::<Vec<_>>().join(", ")
    )
}

/// What the query says of one attempt.
#[derive(Debug, PartialEq)]
struct Found {
    reasons: String,
    bad_index: i32,
    repair: Option<i32>,
}

#[tokio::test]
async fn every_malformed_attempt_is_found_with_its_reasons() {
    let twice = {
        let mut answers = but(1, ("q1", "1"));
        answers.insert(1, ("q1", "0"));
        answers
    };
    let cases: [Case; 11] = [
        ("valid", json(&GOOD.to_vec()), 3, 5, "", 0, None),
        // One correct answer ten times, scored 10 of 5.
        (
            "dup",
            json(&vec![("q1", "0"); 10]),
            10,
            5,
            "score above total, duplicate answers, missing question",
            0,
            None,
        ),
        (
            "unknown",
            json(&but(5, ("q9", "0"))),
            3,
            5,
            "unknown question id, missing question",
            0,
            None,
        ),
        (
            "incomplete",
            json(&GOOD[..4].to_vec()),
            2,
            5,
            "missing question",
            0,
            None,
        ),
        (
            "range",
            json(&but(3, ("q3", "2"))),
            2,
            5,
            BAD_INDEX,
            1,
            Some(2),
        ),
        // Neither a huge number nor a word may be cast.
        (
            "huge",
            json(&{
                let mut answers = but(1, ("q1", "1e20"));
                answers[1] = ("q2", r#""abc""#);
                answers
            }),
            2,
            5,
            BAD_INDEX,
            2,
            Some(2),
        ),
        // The text "1" is no index, though it reads like one.
        (
            "numstr",
            json(&but(1, ("q1", r#""1""#))),
            2,
            5,
            BAD_INDEX,
            1,
            Some(2),
        ),
        (
            "total",
            json(&GOOD.to_vec()),
            3,
            4,
            "total differs from template",
            0,
            Some(3),
        ),
        (
            "score",
            json(&GOOD.to_vec()),
            5,
            5,
            "score inconsistent with answers",
            0,
            Some(3),
        ),
        (
            "json",
            r#"{"not": "an array"}"#.to_owned(),
            0,
            5,
            "malformed json, missing question",
            0,
            None,
        ),
        // A repair keeps the first answer to a question, a wrong one, and not any that is right.
        ("first", json(&twice), 3, 5, "duplicate answers", 0, Some(2)),
    ];
    on_a_database(async move |database| {
        release(&database.url(), Mode::Apply)
            .await
            .expect("an up-to-date database");
        database.run(CLASS).await;
        let mut db = PgConnection::connect(&database.url())
            .await
            .expect("a connection");
        for (name, answers, score, total, ..) in &cases {
            sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
                r#"INSERT INTO "User" (id, name, role, "updatedAt") VALUES ('{name}', 'S', 'student', now());
                   INSERT INTO "BenchmarkAttempt"
                     (id, "assignmentId", "studentId", answers, score, "totalQuestions", "timeSpentS")
                   VALUES ('{name}', 's', '{name}', '{answers}', {score}, {total}, 30)"#
            )))
            .execute(&mut db)
            .await
            .expect(name);
        }
        let rows = sqlx::query(QUERY)
            .fetch_all(&mut db)
            .await
            .expect("the query runs");
        let found: BTreeMap<String, Found> = rows
            .iter()
            .map(|row| {
                let found = Found {
                    reasons: row.get("reasons"),
                    bad_index: row.get("bad_index"),
                    repair: row.get("repair_first_answer_score"),
                };
                (row.get("attempt_id"), found)
            })
            .collect();
        for (name, _, _, _, reasons, bad_index, repair) in &cases {
            let wanted = (!reasons.is_empty()).then(|| Found {
                reasons: (*reasons).to_owned(),
                bad_index: *bad_index,
                repair: *repair,
            });
            assert_eq!(found.get(*name), wanted.as_ref(), "{name}");
        }
        assert_eq!(found.len(), cases.len() - 1);
        db.close().await.expect("closed");
    })
    .await;
}
