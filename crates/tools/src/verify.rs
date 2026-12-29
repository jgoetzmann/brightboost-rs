//! `cargo bright verify <url>`: step 3 of the cutover in `docs/port/HANDBOOK.md`, against a server that
//! is running somewhere. It knows nothing about which server that is. It signs in with four test
//! accounts, reads what each role opens first, finishes one activity and looks at the reward, and ends
//! the learner's session.
//!
//! Neither server has a request for signing out: the client forgets its token. What ends a session is a
//! change of how somebody signs in, so the teacher gives the learner a new PIN, and the token from
//! before must be refused.

use std::time::Duration;

use brightboost_server::{
    db::uuid_v4,
    jobs::target::{COULD_NOT_RUN, REFUSED, Refusal},
    services::outbound::Outbound,
};
use brightboost_shared::progression::{
    advanced::ADVANCED_ACTIVITIES, stem_set_ids::RETIRED_DATA_DASH_SLUG,
};
use http_body_util::Full;
use hyper::{Method, Request, header};
use serde_json::{Value, json};

use crate::args::Args;

pub const OPTIONS: &[&str] = &["admin", "teacher", "student", "learner"];

/// Longer than any answer may take, so that a server that hangs is a failed step.
const PATIENCE: Duration = Duration::from_secs(30);
/// What an activity is worth, for grades K to 2 and for 3 to 5, and the bonus of a level.
const ACTIVITY_XP: [i64; 2] = [50, 60];
const LEVEL_XP: i64 = 100;
const SECONDS_PLAYED: u32 = 45;
/// Paid by its own page only, for a run the engine has checked.
const GREAT_WORK_ACTIVITY_ID: &str = "great-work";
/// What a token gets that was good once. 403 alone could be about the page.
const DEAD_TOKEN: &str = "forbidden_invalid_token";
/// Drawn if the class has no icon for the learner yet.
const ICON: &str = "⭐";

const STUDENT_PAGES: &[&str] = &[
    "/api/get-progress",
    "/api/user/xp",
    "/api/profile",
    "/api/student/courses",
    "/api/student/assigned-modules",
    "/api/student/assignments",
    "/api/student/stats",
    "/api/game/personal-bests",
    "/api/avatar/specialty-status",
];
const TEACHER_PAGES: &[&str] = &[
    "/api/teacher/courses",
    "/api/profile",
    "/api/teacher/prep",
    "/api/teacher/resources",
    "/api/teacher/reports/impact",
    "/api/teacher/pd-sessions",
    "/api/teacher/faculty-board",
    "/api/teacher/benchmark-templates",
    "/api/pathways/cohorts",
    "/api/pathways/facilitator/learners",
    "/api/pathways/facilitator/reports/weekly",
];
const LEARNER_PAGES: &[&str] = &[
    "/api/pathways/student/home",
    "/api/pathways/student/milestones",
    "/api/pathways/student/labs",
    "/api/pathways/student/invitations",
    "/api/pathways/gamification/me",
    "/api/pathways/gamification/me/badges",
    "/api/pathways/challenges",
    "/api/pathways/onboarding/me",
    "/api/pathways/glossary/me/stats",
];
const ADMIN_PAGES: &[&str] = &["/api/admin/metrics", "/api/experiments"];

/// A page of somebody else, which must be refused.
const STUDENT_NOT: &[&str] = &["/api/teacher/courses", "/api/admin/metrics"];
const TEACHER_NOT: &[&str] = &["/api/admin/metrics"];

#[derive(Clone)]
struct Account {
    email: String,
    password: String,
}

/// One test account of each role, as `email:password`.
#[derive(Clone)]
struct Accounts {
    admin: Account,
    teacher: Account,
    /// In a class of that teacher.
    student: Account,
    learner: Account,
}

impl Accounts {
    /// From the options or the environment. An error names what is missing, never what was given.
    fn new(args: &Args) -> Result<Self, String> {
        let account = |name: &str, given: String| match given.split_once(':') {
            Some((email, password)) if !email.is_empty() && !password.is_empty() => Ok(Account {
                email: email.to_owned(),
                password: password.to_owned(),
            }),
            _ => Err(format!(
                "no {name}: give --{name} EMAIL:PASSWORD, or set BB_VERIFY_{}",
                name.to_uppercase()
            )),
        };
        Ok(Self {
            admin: account("admin", args.or_env("admin", "BB_VERIFY_ADMIN", ""))?,
            teacher: account("teacher", args.or_env("teacher", "BB_VERIFY_TEACHER", ""))?,
            student: account("student", args.or_env("student", "BB_VERIFY_STUDENT", ""))?,
            learner: account("learner", args.or_env("learner", "BB_VERIFY_LEARNER", ""))?,
        })
    }
}

/// Somebody who is signed in.
struct Session {
    token: String,
    id: String,
    name: String,
}

struct Activity {
    id: String,
    module: String,
    lesson: String,
}

struct Server {
    url: String,
    http: Outbound,
}

type Step<T> = Result<T, String>;

impl Server {
    async fn send(
        &self,
        method: Method,
        path: &str,
        token: Option<&str>,
        body: Option<&Value>,
    ) -> Step<(u16, Value)> {
        let mut request = Request::builder()
            .method(method.clone())
            .uri(format!("{}{path}", self.url));
        if let Some(token) = token {
            request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        if body.is_some() {
            request = request.header(header::CONTENT_TYPE, "application/json");
        }
        let text = body.map(Value::to_string).unwrap_or_default();
        let request = request.body(Full::from(text)).map_err(|e| e.to_string())?;
        let answer = tokio::time::timeout(PATIENCE, self.http.send(request)).await;
        let (status, text) = answer
            .map_err(|_| format!("{method} {path}: no answer in {} s", PATIENCE.as_secs()))?
            .map_err(|e| format!("{method} {path}: {e}"))?;
        // What is not JSON is null, and no step takes that for an answer.
        Ok((
            status.as_u16(),
            serde_json::from_slice(&text).unwrap_or_default(),
        ))
    }

    /// An answer 200 with JSON in it. Anything else is told by its status: a body may hold a name.
    async fn good(
        &self,
        method: Method,
        path: &str,
        token: Option<&str>,
        body: Option<&Value>,
    ) -> Step<Value> {
        let (status, answer) = self.send(method.clone(), path, token, body).await?;
        match status {
            200 if !answer.is_null() => Ok(answer),
            200 => Err(format!("{method} {path}: 200 without JSON")),
            _ => Err(format!("{method} {path}: status {status}")),
        }
    }

    async fn read(&self, path: &str, session: &Session) -> Step<Value> {
        self.good(Method::GET, path, Some(&session.token), None)
            .await
    }

    async fn refuses(&self, path: &str, token: Option<&str>, want: u16) -> Step<()> {
        let (status, _) = self.send(Method::GET, path, token, None).await?;
        if status == want {
            Ok(())
        } else {
            Err(format!("GET {path}: status {status}, must be {want}"))
        }
    }

    async fn is_up(&self) -> Step<()> {
        for path in ["/health", "/api/ready"] {
            let (status, _) = self.send(Method::GET, path, None, None).await?;
            if status != 200 {
                return Err(format!("GET {path}: status {status}"));
            }
        }
        self.refuses("/api/get-progress", None, 401).await
    }

    async fn sign_in(&self, account: &Account, role: &str, kind: Option<&str>) -> Step<Session> {
        let body = json!({ "email": account.email, "password": account.password });
        let answer = self
            .good(Method::POST, "/api/login", None, Some(&body))
            .await?;
        let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
        let user = &answer["user"];
        let is = |key: &str, want: &str| {
            let has = text(&user[key]);
            if has == want {
                Ok(())
            } else {
                Err(format!(
                    "the account has the {key} {has:?}, must have {want:?}"
                ))
            }
        };
        is("role", role)?;
        kind.map_or(Ok(()), |kind| is("userType", kind))?;
        let session = Session {
            token: text(&answer["token"]),
            id: text(&user["id"]),
            name: text(&user["name"]),
        };
        if session.token.is_empty() || session.id.is_empty() {
            return Err("POST /api/login: no token".to_owned());
        }
        Ok(session)
    }

    /// Asked once only: a server takes twenty sign-ins from one address in fifteen minutes.
    async fn refuses_a_wrong_password(&self, account: &Account) -> Step<()> {
        let wrong = json!({ "email": account.email, "password": format!("{}.", account.password) });
        match self
            .send(Method::POST, "/api/login", None, Some(&wrong))
            .await?
        {
            (401, _) => Ok(()),
            (status, _) => Err(format!("a wrong password: status {status}, must be 401")),
        }
    }

    async fn pages(&self, session: &Session, pages: &[&str], not: &[&str]) -> Step<()> {
        for path in pages {
            self.read(path, session).await?;
        }
        for path in not {
            self.refuses(path, Some(&session.token), 403).await?;
        }
        Ok(())
    }

    /// An activity anybody may play and this learner has not finished.
    async fn unfinished(&self, student: &Session) -> Step<Activity> {
        let progress = self.read("/api/get-progress", student).await?;
        let rows = progress["progress"]
            .as_array()
            .ok_or("no list of progress")?;
        let is_done = |id: &str| {
            rows.iter()
                .any(|row| row["activityId"] == id && row["status"] == "COMPLETED")
        };
        let modules = self.read("/api/modules", student).await?;
        let modules = modules.as_array().ok_or("GET /api/modules: no list")?;
        for slug in modules.iter().filter_map(|module| module["slug"].as_str()) {
            let is_special = slug == RETIRED_DATA_DASH_SLUG
                || ADVANCED_ACTIVITIES.iter().any(|a| a.slug == slug);
            if is_special {
                continue;
            }
            let path = format!("/api/module/{slug}?structure=true");
            let module = self.read(&path, student).await?;
            for lesson in inside(&module, "units").flat_map(|unit| inside(unit, "lessons")) {
                for activity in inside(lesson, "activities") {
                    let (Some(id), Some(lesson)) = (activity["id"].as_str(), lesson["id"].as_str())
                    else {
                        return Err(format!("GET {path}: an activity without an id"));
                    };
                    if id != GREAT_WORK_ACTIVITY_ID && !is_done(id) {
                        return Ok(Activity {
                            id: id.to_owned(),
                            module: slug.to_owned(),
                            lesson: lesson.to_owned(),
                        });
                    }
                }
            }
        }
        Err("the student has finished every activity: use another test account".to_owned())
    }

    async fn avatar(&self, student: &Session) -> Step<[i64; 2]> {
        let answer = self.read("/api/avatar/me", student).await?;
        standing(&answer["avatar"]).ok_or_else(|| "GET /api/avatar/me: no avatar".to_owned())
    }

    /// Finishes an activity twice: the first pays, the second is the same play again and pays nothing.
    async fn finish(&self, student: &Session) -> Step<String> {
        let activity = self.unfinished(student).await?;
        // This one makes the avatar of a learner who has none.
        self.read("/api/user/xp", student).await?;
        let before = self.avatar(student).await?;
        let body = json!({
            "moduleSlug": activity.module, "lessonId": activity.lesson, "activityId": activity.id,
            "timeSpentS": SECONDS_PLAYED, "attemptId": uuid_v4(),
        });
        let path = "/api/progress/complete-activity";
        let token = Some(student.token.as_str());
        let paid = self.good(Method::POST, path, token, Some(&body)).await?;
        let after = self.avatar(student).await?;
        let reward = check_reward(&paid, before, after)?;

        let progress = self.read("/api/get-progress", student).await?;
        let is_stored = inside(&progress, "progress")
            .any(|row| row["activityId"] == activity.id && row["status"] == "COMPLETED");
        if !is_stored {
            return Err("the finished activity is not in the learner's progress".to_owned());
        }
        let again = self.good(Method::POST, path, token, Some(&body)).await?;
        if again["reward"]["xpDelta"] != 0 || self.avatar(student).await? != after {
            return Err("the same play was paid twice".to_owned());
        }
        Ok(format!("{} earned {reward} XP", activity.id))
    }

    /// The teacher changes the learner's PIN, which ends every session of theirs.
    async fn end_session(
        &self,
        teacher: &Session,
        student: &Session,
        account: &Account,
    ) -> Step<()> {
        let courses = self.read("/api/teacher/courses", teacher).await?;
        let courses = courses
            .as_array()
            .ok_or("GET /api/teacher/courses: no list")?;
        let mut shared = None;
        for id in courses.iter().filter_map(|course| course["id"].as_str()) {
            let course = self
                .read(&format!("/api/teacher/courses/{id}"), teacher)
                .await?;
            if inside(&course, "students").any(|one| one["id"] == student.id.as_str()) {
                shared = Some(id);
                break;
            }
        }
        let class = shared.ok_or("the student is in no class of the teacher")?;
        let cards = self
            .read(
                &format!("/api/teacher/courses/{class}/login-cards"),
                teacher,
            )
            .await?;
        let card = inside(&cards, "cards").find(|card| card["name"] == student.name.as_str());
        let icon = card
            .and_then(|card| card["icon"].as_str())
            .filter(|icon| !icon.is_empty());
        let pin: String = pin();
        let body = json!({ "students": [
            { "studentId": student.id, "icon": icon.unwrap_or(ICON), "pin": pin }
        ]});
        let path = format!("/api/teacher/courses/{class}/setup-icons");
        self.good(Method::POST, &path, Some(&teacher.token), Some(&body))
            .await?;
        let (status, answer) = self
            .send(Method::GET, "/api/get-progress", Some(&student.token), None)
            .await?;
        if (status, answer["error"].as_str()) != (403, Some(DEAD_TOKEN)) {
            return Err(format!(
                "the old token: status {status}, must be 403 {DEAD_TOKEN}"
            ));
        }
        let fresh = self.sign_in(account, "student", None).await?;
        self.read("/api/get-progress", &fresh).await.map(|_| ())
    }
}

/// Four digits nobody is told: the account is a test's, but its class may have a code somebody knows.
fn pin() -> String {
    const DIGITS: usize = 4;
    let random = uuid_v4();
    let digits = random.bytes().filter(|b| *b != b'-');
    digits
        .take(DIGITS)
        .map(|b| char::from(b'0' + b % 10))
        .collect()
}

fn inside<'a>(value: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    value[key].as_array().into_iter().flatten()
}

/// XP and level.
fn standing(avatar: &Value) -> Option<[i64; 2]> {
    Some([avatar["xp"].as_i64()?, avatar["level"].as_i64()?])
}

/// What was told, what is stored, and what an activity is worth must be the same.
fn check_reward(paid: &Value, before: [i64; 2], after: [i64; 2]) -> Step<i64> {
    let told = |key: &str| {
        paid["reward"][key]
            .as_i64()
            .ok_or("no reward in the answer")
    };
    let (xp, levels) = (told("xpDelta")?, told("levelDelta")?);
    let gained = [after[0] - before[0], after[1] - before[1]];
    if gained != [xp, levels] || standing(&paid["avatar"]) != Some(after) {
        return Err(format!(
            "told {xp} XP and {levels} levels, stored {} and {}",
            gained[0], gained[1]
        ));
    }
    let bonus = if levels > 0 { LEVEL_XP } else { 0 };
    if !ACTIVITY_XP.contains(&(xp - bonus)) {
        return Err(format!(
            "{xp} XP with {levels} new levels is no reward for one activity"
        ));
    }
    Ok(xp)
}

/// `verify <url>`: whether the server does its work.
pub async fn run(args: &Args, say: impl FnMut(&str)) -> Result<(), Refusal> {
    let could_not_run = |reason: String| Refusal {
        code: COULD_NOT_RUN,
        reason,
    };
    let [url] = &args.words[..] else {
        return Err(could_not_run("which server? give one URL".to_owned()));
    };
    let accounts = Accounts::new(args).map_err(could_not_run)?;
    if verify(url, &accounts, say).await.map_err(could_not_run)? {
        return Ok(());
    }
    Err(Refusal {
        code: REFUSED,
        reason: "the server failed a step above".to_owned(),
    })
}

/// Goes through every step it can. `say` hears of each; the answer is whether all of them went well.
async fn verify(url: &str, accounts: &Accounts, mut say: impl FnMut(&str)) -> Step<bool> {
    let server = Server {
        url: url.trim_end_matches('/').to_owned(),
        http: Outbound::new()?,
    };
    let mut failed = 0;
    let mut tell = |name: &str, done: Step<String>| match done {
        Ok(more) if more.is_empty() => say(&format!("ok      {name}")),
        Ok(more) => say(&format!("ok      {name}: {more}")),
        Err(why) => {
            failed += 1;
            say(&format!("FAILED  {name}: {why}"));
        }
    };
    let up = server.is_up().await;
    let is_up = up.is_ok();
    tell(
        "the server is up, and a stranger is refused",
        up.map(|()| String::new()),
    );
    if !is_up {
        return Ok(false);
    }

    let wrong = server.refuses_a_wrong_password(&accounts.teacher).await;
    tell("a wrong password is refused", wrong.map(|()| String::new()));

    let mut sessions = Vec::new();
    for (who, account, role, kind, pages, not) in [
        (
            "admin",
            &accounts.admin,
            "admin",
            None,
            ADMIN_PAGES,
            &[][..],
        ),
        (
            "teacher",
            &accounts.teacher,
            "teacher",
            None,
            TEACHER_PAGES,
            TEACHER_NOT,
        ),
        (
            "student",
            &accounts.student,
            "student",
            Some("k8"),
            STUDENT_PAGES,
            STUDENT_NOT,
        ),
        (
            "learner",
            &accounts.learner,
            "student",
            Some("pathways"),
            LEARNER_PAGES,
            STUDENT_NOT,
        ),
    ] {
        let session = server.sign_in(account, role, kind).await;
        let signed_in = session
            .as_ref()
            .map(|_| String::new())
            .map_err(Clone::clone);
        tell(&format!("{who}: signs in"), signed_in);
        let session = session.ok();
        if let Some(session) = &session {
            let read = server.pages(session, pages, not).await;
            let many = format!("{} pages", pages.len());
            tell(
                &format!("{who}: reads their own pages and no others"),
                read.map(|()| many),
            );
        }
        sessions.push(session);
    }
    let [_, teacher, student, _] = &sessions[..] else {
        return Err("there are four accounts".to_owned());
    };
    let needs = || Err("nobody signed in to do it".to_owned());
    let finished = match student {
        Some(student) => server.finish(student).await,
        None => needs(),
    };
    tell("student: finishes an activity and is paid once", finished);
    let ended = match (teacher, student) {
        (Some(teacher), Some(student)) => {
            let ended = server
                .end_session(teacher, student, &accounts.student)
                .await;
            ended.map(|()| String::new())
        }
        _ => needs(),
    };
    tell(
        "student: a new PIN ends the session, and the old token is refused",
        ended,
    );
    Ok(failed == 0)
}

#[cfg(test)]
mod tests;
