//! XP and badges for work in Pathways that was done before there were any
//! (`backend/scripts/backfill-gamification.cjs`). What is there already stays, by its source and what it
//! is for, so a second run pays nothing.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::Serialize;
use sqlx::{Connection as _, PgConnection};

use super::ids;
use super::target::{COULD_NOT_RUN, REFUSED, Refusal};
use crate::db::{Date, connect};
use crate::js;
use crate::services::gamification::{badge, level};
use crate::services::player::xp;

/// Learners of one transaction. Whoever earns something meanwhile waits for it, so it is short; and
/// everything they can earn has a number in the four digits that `ids` leaves.
const TOGETHER: usize = 100;

/// A quiz keeps its score and not its answers, so the script takes it for one of four questions.
const QUIZ_QUESTIONS: i32 = 4;
const XP_PER_ANSWER: i32 = 5;
const HIGHEST_SCORE: f64 = 100.0;

const CAPSTONE: &str = "capstone-security-plan";
const PASSWORD_LAB: &str = "password-strength";
const PHISHING_LAB: &str = "phishing-showdown";
const PHISHING_HUNTER_SCORE: i32 = 90;
/// How many solved challenges earn a badge.
const FLAGS: [(usize, &str); 3] = [(1, "first_flag"), (5, "flag_hunter"), (15, "flag_legend")];
/// Solved challenges of one category that make a master of it.
const MASTER: usize = 6;
/// Categories with a solved challenge that make a generalist.
const GENERALIST: usize = 4;

/// What a solved challenge is worth, whatever the catalog says today.
fn solve_xp(difficulty: &str) -> i32 {
    match difficulty {
        "easy" => 10,
        "medium" => 25,
        "hard" => 50,
        _ => 100,
    }
}

#[derive(Debug, Default)]
struct Milestone {
    track: String,
    module: String,
    is_completed: bool,
    /// Whether each of [`SECTIONS`] is done.
    sections: Vec<bool>,
    quiz_score: Option<i32>,
}

const SECTIONS: [&str; 6] = [
    "hookCompleted",
    READING,
    "lessonCompleted",
    "practiceCompleted",
    HOMEWORK,
    QUIZ,
];
const READING: &str = "readingCompleted";
const HOMEWORK: &str = "homeworkSubmitted";
const QUIZ: &str = "quizCompleted";

impl Milestone {
    fn has(&self, section: &str) -> bool {
        let mut all = SECTIONS.iter().zip(&self.sections);
        all.any(|(name, done)| *name == section && *done)
    }
}

#[derive(Debug)]
struct Attempt {
    lab: String,
    score: i32,
    hints: i32,
}

#[derive(Debug)]
struct Solve {
    challenge: String,
    category: String,
    difficulty: String,
}

/// All a learner has done, and has been paid for.
#[derive(Debug, Default)]
struct History {
    milestones: Vec<Milestone>,
    attempts: Vec<Attempt>,
    solves: Vec<Solve>,
    paid: HashSet<(String, String)>,
    badges: HashSet<String>,
    /// The sum of every XP event.
    total: i64,
}

#[derive(Debug, PartialEq, Serialize)]
struct Event {
    learner: String,
    source: &'static str,
    about: String,
    amount: i32,
    metadata: serde_json::Value,
}

#[derive(Debug, PartialEq, Serialize)]
struct Badge {
    learner: String,
    slug: String,
}

#[derive(Debug, Default)]
struct Earned {
    events: Vec<Event>,
    badges: Vec<Badge>,
}

/// Pays a learner in memory, in the order in which the script did.
struct Payer<'a> {
    learner: &'a str,
    history: &'a mut History,
    earned: Earned,
}

impl Payer<'_> {
    fn event(
        &mut self,
        source: &'static str,
        about: &str,
        amount: i32,
        metadata: serde_json::Value,
    ) {
        let is_new = (self.history.paid).insert((source.to_owned(), about.to_owned()));
        if is_new {
            self.history.total += i64::from(amount);
            self.earned.events.push(Event {
                learner: self.learner.to_owned(),
                source,
                about: about.to_owned(),
                amount,
                metadata,
            });
        }
    }

    fn badge(&mut self, slug: &str) {
        let Some(known) = badge(slug) else { return };
        if self.history.badges.insert(slug.to_owned()) {
            let metadata = serde_json::json!({ "badgeName": slug, "backfilled": true });
            self.event("badge_earned", slug, known.xp, metadata);
            self.earned.badges.push(Badge {
                learner: self.learner.to_owned(),
                slug: slug.to_owned(),
            });
        }
    }
}

fn pay(learner: &str, history: &mut History) -> Earned {
    use serde_json::json;
    let milestones = std::mem::take(&mut history.milestones);
    let attempts = std::mem::take(&mut history.attempts);
    let solves = std::mem::take(&mut history.solves);
    let mut to = Payer {
        learner,
        history,
        earned: Earned::default(),
    };

    for m in &milestones {
        let of_track = json!({ "trackSlug": m.track, "backfilled": true });
        for section in SECTIONS.into_iter().filter(|section| m.has(section)) {
            let about = format!("{}:{section}", m.module);
            to.event("section", &about, xp::SECTION, of_track.clone());
        }
        if let Some(score) = m.quiz_score.filter(|_| m.has(QUIZ)) {
            let part = f64::from(score) / HIGHEST_SCORE * f64::from(QUIZ_QUESTIONS);
            #[expect(
                clippy::cast_possible_truncation,
                reason = "a small part of a stored i32"
            )]
            let correct = (js::round(part) as i32).min(QUIZ_QUESTIONS);
            let amount = xp::QUIZ + correct * XP_PER_ANSWER;
            let metadata = json!({ "score": score, "backfilled": true });
            to.event("quiz", &m.module, amount, metadata);
        }
        if m.has(HOMEWORK) {
            let metadata = json!({ "backfilled": true });
            to.event("homework", &m.module, xp::HOMEWORK, metadata);
        }
        if m.is_completed {
            to.event("module_complete", &m.module, xp::MODULE, of_track);
        }
    }
    if milestones.iter().any(|m| m.is_completed) {
        to.badge("cyber_curious");
    }
    if milestones.iter().any(|m| m.has(READING)) {
        to.badge("reader");
    }
    if milestones
        .iter()
        .any(|m| m.module == CAPSTONE && m.has(HOMEWORK))
    {
        to.badge("capstone_creator");
    }

    // The bonus for beating one's own score cannot be told from this, and is not paid.
    for a in &attempts {
        let metadata = json!({ "score": a.score, "backfilled": true });
        to.event("lab_complete", &a.lab, xp::LAB, metadata);
    }
    if attempts.iter().any(|a| a.lab == PASSWORD_LAB) {
        to.badge("password_pro");
    }
    if attempts
        .iter()
        .any(|a| a.lab == PHISHING_LAB && a.score >= PHISHING_HUNTER_SCORE)
    {
        to.badge("phishing_hunter");
    }
    if attempts.iter().any(|a| a.hints == 0 && a.score > 0) {
        to.badge("sandbox_survivor");
    }

    // Categories in the order of their first challenge.
    let mut categories: Vec<(&str, usize)> = Vec::new();
    for s in &solves {
        let metadata =
            json!({ "category": s.category, "difficulty": s.difficulty, "backfilled": true });
        to.event("ctf_solve", &s.challenge, solve_xp(&s.difficulty), metadata);
        let known = categories.iter_mut().find(|(name, _)| *name == s.category);
        match known {
            Some((_, count)) => *count += 1,
            None => categories.push((&s.category, 1)),
        }
    }
    for (_, slug) in FLAGS.into_iter().filter(|(n, _)| solves.len() >= *n) {
        to.badge(slug);
    }
    for (category, _) in categories.iter().filter(|(_, count)| *count >= MASTER) {
        to.badge(&format!("{category}_master"));
    }
    if categories.len() >= GENERALIST {
        to.badge("cyber_generalist");
    }
    to.earned
}

/// Pays everybody who has work in Pathways. A learner is named by id only.
pub async fn backfill(url: Option<&str>, mut say: impl FnMut(&str)) -> Result<(), Refusal> {
    let could_not = |reason| Refusal {
        code: COULD_NOT_RUN,
        reason,
    };
    let url = url.filter(|url| !js::trim(url).is_empty());
    let url = url.ok_or_else(|| could_not("DATABASE_URL is not set.".to_owned()))?;
    let mut db = connect(url).await.map_err(could_not)?;
    let learners = learners(&mut db)
        .await
        .map_err(|e| could_not(e.to_string()))?;
    let (mut xp, mut badges, mut failed) = (0, 0, 0);
    for some in learners.chunks(TOGETHER) {
        match pay_all(&mut db, some).await {
            Ok(paid) => {
                for one in &paid {
                    xp += one.xp;
                    badges += one.badges;
                    say(&format!(
                        "{}: +{} XP, total {}, level {}, {} new badges",
                        one.learner, one.xp, one.total, one.level, one.badges
                    ));
                }
            }
            Err(e) => {
                failed += some.len();
                say(&format!("not paid, because of {e}: {}", some.join(", ")));
            }
        }
    }
    let paid = learners.len() - failed;
    say(&format!(
        "{paid} learners looked at: +{xp} XP, {badges} new badges"
    ));
    if failed > 0 {
        return Err(Refusal {
            code: REFUSED,
            reason: format!("{failed} learners were left as they were"),
        });
    }
    Ok(())
}

/// Everybody with work in Pathways.
async fn learners(db: &mut PgConnection) -> Result<Vec<String>, sqlx::Error> {
    let mut tx = db.begin().await?;
    let learners = sqlx::query_scalar!(
        r#"SELECT id FROM "User" u
           WHERE EXISTS (SELECT 1 FROM "PathwayMilestone" WHERE "userId" = u.id)
              OR EXISTS (SELECT 1 FROM "PathwayLabAttempt" WHERE "userId" = u.id)
              OR EXISTS (SELECT 1 FROM "PathwayCtfSolve" WHERE "userId" = u.id)
           ORDER BY id"#
    )
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(learners)
}

struct Paid {
    learner: String,
    xp: i64,
    total: i64,
    level: u8,
    badges: usize,
}

async fn pay_all(db: &mut PgConnection, learners: &[String]) -> Result<Vec<Paid>, sqlx::Error> {
    let now = Date::now();
    let mut tx = db.begin().await?;
    // An act that is played at the same time finds the row changed, and is played again.
    sqlx::query!(
        r#"INSERT INTO "PathwayGamification" ("userId", "updatedAt")
           SELECT id, $2 FROM unnest($1::text[]) AS l(id) ORDER BY id
           ON CONFLICT ("userId") DO NOTHING"#,
        learners,
        now as Date
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        r#"SELECT 1 AS one FROM "PathwayGamification" WHERE "userId" = ANY($1)
           ORDER BY "userId" FOR UPDATE"#,
        learners
    )
    .fetch_all(&mut *tx)
    .await?;
    let mut histories = read(&mut tx, learners).await?;
    let mut all = Earned::default();
    let mut paid = Vec::new();
    for (learner, history) in &mut histories {
        let before = history.total;
        let earned = pay(learner, history);
        paid.push(Paid {
            learner: learner.clone(),
            xp: history.total - before,
            total: history.total,
            level: level(history.total),
            badges: earned.badges.len(),
        });
        all.events.extend(earned.events);
        all.badges.extend(earned.badges);
    }
    write(&mut tx, now, &all, &paid).await?;
    tx.commit().await?;
    Ok(paid)
}

async fn read(
    tx: &mut PgConnection,
    learners: &[String],
) -> Result<BTreeMap<String, History>, sqlx::Error> {
    let mut all: HashMap<String, History> = HashMap::new();
    let milestones = sqlx::query!(
        r#"SELECT "userId", "trackSlug", "moduleSlug", status = 'completed' AS "done!", "quizScore",
                  ARRAY["hookCompleted", "readingCompleted", "lessonCompleted", "practiceCompleted",
                        "homeworkSubmitted", "quizCompleted"] AS "sections!"
           FROM "PathwayMilestone" WHERE "userId" = ANY($1)
           -- Node asked for no order and got the one of this index.
           ORDER BY "userId", "trackSlug", "moduleSlug""#,
        learners
    );
    for row in milestones.fetch_all(&mut *tx).await? {
        all.entry(row.userId)
            .or_default()
            .milestones
            .push(Milestone {
                track: row.trackSlug,
                module: row.moduleSlug,
                is_completed: row.done,
                sections: row.sections,
                quiz_score: row.quizScore,
            });
    }
    let attempts = sqlx::query!(
        r#"SELECT "userId", "labSlug", score, "hintsUsed" FROM "PathwayLabAttempt"
           WHERE "userId" = ANY($1) ORDER BY "completedAt", ctid"#,
        learners
    );
    for row in attempts.fetch_all(&mut *tx).await? {
        all.entry(row.userId).or_default().attempts.push(Attempt {
            lab: row.labSlug,
            score: row.score,
            hints: row.hintsUsed,
        });
    }
    let solves = sqlx::query!(
        r#"SELECT "userId", "challengeSlug", category, difficulty FROM "PathwayCtfSolve"
           WHERE "userId" = ANY($1) ORDER BY "solvedAt", ctid"#,
        learners
    );
    for row in solves.fetch_all(&mut *tx).await? {
        all.entry(row.userId).or_default().solves.push(Solve {
            challenge: row.challengeSlug,
            category: row.category,
            difficulty: row.difficulty,
        });
    }
    let events = sqlx::query!(
        r#"SELECT "userId", source, "sourceRefId", amount FROM "PathwayXpEvent"
           WHERE "userId" = ANY($1)"#,
        learners
    );
    for row in events.fetch_all(&mut *tx).await? {
        let history = all.entry(row.userId).or_default();
        history.total += i64::from(row.amount);
        if let Some(about) = row.sourceRefId {
            history.paid.insert((row.source, about));
        }
    }
    let badges = sqlx::query!(
        r#"SELECT "userId", slug FROM "PathwayBadge" WHERE "userId" = ANY($1)"#,
        learners
    );
    for row in badges.fetch_all(&mut *tx).await? {
        all.entry(row.userId).or_default().badges.insert(row.slug);
    }
    Ok(all.into_iter().collect())
}

async fn write(
    tx: &mut PgConnection,
    now: Date,
    earned: &Earned,
    paid: &[Paid],
) -> Result<(), sqlx::Error> {
    let learners: Vec<String> = paid.iter().map(|one| one.learner.clone()).collect();
    let totals: Vec<i64> = paid.iter().map(|one| one.total).collect();
    let levels: Vec<i32> = paid.iter().map(|one| one.level.into()).collect();
    sqlx::query!(
        r#"WITH paid AS (
             INSERT INTO "PathwayXpEvent" (id, "userId", amount, source, "sourceRefId", metadata,
                                           "createdAt")
             SELECT $3 || lpad(to_hex(e.n), 4, '0'), s.learner, s.amount, s.source, s.about, s.metadata,
                    $5
             FROM json_array_elements($1::text::json) WITH ORDINALITY AS e(row, n),
                  json_to_record(e.row) AS s(learner text, amount int, source text, about text,
                                             metadata jsonb)
             ORDER BY e.n),
           given AS (
             INSERT INTO "PathwayBadge" (id, "userId", slug, metadata, "earnedAt")
             SELECT $4 || lpad(to_hex(e.n), 4, '0'), s.learner, s.slug, 'null'::jsonb, $5
             FROM json_array_elements($2::text::json) WITH ORDINALITY AS e(row, n),
                  json_to_record(e.row) AS s(learner text, slug text)
             ORDER BY e.n)
           UPDATE "PathwayGamification" g
           SET "totalXp" = t.total::int, "currentLevel" = t.level, "updatedAt" = $5
           FROM unnest($6::text[], $7::bigint[], $8::int[]) AS t(learner, total, level)
           WHERE g."userId" = t.learner"#,
        js::stringify_string(&earned.events),
        js::stringify_string(&earned.badges),
        ids(),
        ids(),
        now as Date,
        &learners,
        &totals,
        &levels
    )
    .execute(tx)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slugs(earned: &Earned) -> Vec<&str> {
        earned.badges.iter().map(|b| b.slug.as_str()).collect()
    }

    fn milestone(module: &str, done: &[&str]) -> Milestone {
        Milestone {
            module: module.to_owned(),
            track: "cyber-launch".to_owned(),
            sections: SECTIONS.iter().map(|name| done.contains(name)).collect(),
            ..Milestone::default()
        }
    }

    fn solves(counts: &[(usize, &str)]) -> History {
        let some = |&(count, category): &(usize, &str)| {
            let category = category.to_owned();
            (0..count).map(move |n| Solve {
                challenge: format!("{category}-{n}"),
                category: category.clone(),
                difficulty: "easy".to_owned(),
            })
        };
        History {
            solves: counts.iter().flat_map(some).collect(),
            ..History::default()
        }
    }

    #[test]
    fn a_quiz_is_worth_what_its_score_says() {
        for (score, amount) in [(0, 25), (12, 25), (13, 30), (50, 35), (100, 45), (400, 45)] {
            let mut history = History {
                milestones: vec![Milestone {
                    quiz_score: Some(score),
                    ..milestone("m", &[QUIZ])
                }],
                ..History::default()
            };
            let earned = pay("a", &mut history);
            let quiz = earned.events.iter().find(|event| event.source == "quiz");
            assert_eq!(quiz.map(|event| event.amount), Some(amount), "{score}");
        }
    }

    #[test]
    fn the_capstone_badge_is_for_its_homework() {
        for (module, done, has) in [
            (CAPSTONE, HOMEWORK, true),
            (CAPSTONE, READING, false),
            ("another", HOMEWORK, false),
        ] {
            let mut history = History {
                milestones: vec![Milestone {
                    is_completed: true,
                    ..milestone(module, &[done])
                }],
                ..History::default()
            };
            let earned = pay("a", &mut history);
            let badge = slugs(&earned).contains(&"capstone_creator");
            assert_eq!(badge, has, "{module} {done}");
        }
    }

    #[test]
    fn badges_come_at_their_counts() {
        for (counts, want) in [
            (vec![(4, "web")], vec!["first_flag"]),
            (vec![(5, "web")], vec!["first_flag", "flag_hunter"]),
            (vec![(6, "made-up")], vec!["first_flag", "flag_hunter"]),
            (
                vec![(6, "web"), (1, "forensics"), (1, "networks"), (1, "x")],
                vec![
                    "first_flag",
                    "flag_hunter",
                    "web_master",
                    "cyber_generalist",
                ],
            ),
        ] {
            assert_eq!(slugs(&pay("a", &mut solves(&counts))), want, "{counts:?}");
        }
    }

    #[test]
    fn nothing_is_paid_twice() {
        // The same module in two tracks is one module.
        let mut history = History {
            milestones: vec![milestone("m", &[READING]), milestone("m", &[READING])],
            ..History::default()
        };
        history.badges.insert("reader".to_owned());
        let earned = pay("a", &mut history);
        assert_eq!((earned.events.len(), earned.badges.len()), (1, 0));
        assert_eq!(history.total, i64::from(xp::SECTION));
    }
}
