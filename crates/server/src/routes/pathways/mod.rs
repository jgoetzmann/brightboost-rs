//! `backend/src/routes/pathways.ts`: the program for learners of 14 to 17.
//! `cohorts` is a facilitator's cohorts and learners, `cohort_writes` what they
//! change, `reports` what it all adds up to; `learner` is a learner's own pages
//! and `joining` how they come into a cohort; `work` is what they hand in and
//! `play` where they stand.

mod cohort_writes;
mod cohorts;
mod joining;
mod learner;
mod play;
mod reports;
mod work;

use crate::auth::Role;
use crate::http::reply::Stop;
use crate::http::route::{By, Route, delete, get, patch, post, put};
use crate::js::Js;

/// What is left to say when [`Req::proven`] found no account. The pipeline refuses the
/// ended session before this leaves; only an account deleted since gets it.
fn nobody<T>() -> Result<T, Stop> {
    Err(Stop::Unexpected("the account is gone".to_owned()))
}

/// A number the schema has found to be whole, and to fit the column.
fn whole(body: &Js, key: &str) -> Option<i32> {
    #[expect(clippy::cast_possible_truncation, reason = "the schema bounds it")]
    let whole = |n: f64| n as i32;
    body.get(key).and_then(Js::as_f64).map(whole)
}

pub fn routes() -> Vec<Route> {
    let facilitators = |route: Route| route.auth().role(Role::Teacher).reads();
    // Not a read: its first statement is its own session check ([`Req::proven`]).
    let checked = |route: Route| route.auth().reads();
    let owners = |route: Route| route.auth().role(Role::Teacher).reads();
    vec![
        owners(post("/api/pathways/cohorts", cohort_writes::create)),
        facilitators(get("/api/pathways/cohorts", cohorts::list)),
        facilitators(get("/api/pathways/cohorts/:id", cohorts::detail)),
        facilitators(get(
            "/api/pathways/facilitator/cohort/:id/progress",
            cohorts::progress,
        )),
        // Not `.reads()`: the limiter must not count a session that has ended.
        get("/api/pathways/enroll/preview", learner::consent_preview)
            .auth()
            .limit(|limits| &limits.consent_preview, By::Account),
        post("/api/pathways/enroll", joining::enroll)
            .auth()
            .limit(|limits| &limits.consent_preview, By::Account),
        get(
            "/api/pathways/student/invitations",
            learner::list_invitations,
        )
        .auth()
        .reads(),
        checked(post(
            "/api/pathways/student/invitations/:id/accept",
            joining::accept_invitation,
        )),
        checked(post(
            "/api/pathways/student/invitations/:id/decline",
            joining::decline_invitation,
        )),
        get("/api/pathways/student/home", learner::home)
            .auth()
            .reads(),
        checked(post("/api/pathways/student/milestones", work::milestone)),
        get("/api/pathways/student/milestones", learner::milestones)
            .auth()
            .reads(),
        checked(patch(
            "/api/pathways/student/milestones/section",
            work::section,
        )),
        checked(post(
            "/api/pathways/student/milestones/homework",
            work::homework,
        )),
        checked(post("/api/pathways/student/labs/attempt", work::lab)),
        get("/api/pathways/student/labs", learner::labs)
            .auth()
            .reads(),
        checked(get("/api/pathways/gamification/me", play::me)),
        get("/api/pathways/gamification/me/badges", learner::badges)
            .auth()
            .reads(),
        checked(get(
            "/api/pathways/gamification/me/daily-goals",
            play::daily_goals,
        )),
        checked(get("/api/pathways/gamification/me/level", play::my_level)),
        get("/api/pathways/gamification/me/events", learner::events)
            .auth()
            .reads(),
        checked(post(
            "/api/pathways/gamification/me/activity",
            play::be_active,
        )),
        get("/api/pathways/challenges", learner::challenges)
            .auth()
            .reads(),
        checked(post("/api/pathways/challenges/:slug/submit", play::submit)),
        checked(post("/api/pathways/challenges/:slug/hint", play::hint)),
        checked(post("/api/pathways/teams", play::make_team)),
        checked(post("/api/pathways/teams/join", play::join_team)),
        get("/api/pathways/teams/me", learner::team).auth().reads(),
        checked(get("/api/pathways/onboarding/me", play::onboarding)),
        checked(patch(
            "/api/pathways/onboarding/me",
            play::change_onboarding,
        )),
        checked(post("/api/pathways/glossary/view", play::view_term)),
        get("/api/pathways/glossary/me/stats", learner::glossary)
            .auth()
            .reads(),
        owners(put(
            "/api/pathways/facilitator/cohorts/:id",
            cohort_writes::change,
        )),
        owners(post(
            "/api/pathways/facilitator/cohorts/:id/start",
            cohort_writes::start,
        )),
        owners(post(
            "/api/pathways/facilitator/cohorts/:id/pause",
            cohort_writes::pause,
        )),
        owners(post(
            "/api/pathways/facilitator/cohorts/:id/end",
            cohort_writes::end,
        )),
        owners(post(
            "/api/pathways/facilitator/cohorts/:id/archive",
            cohort_writes::archive,
        )),
        owners(post(
            "/api/pathways/facilitator/cohorts/:id/regenerate-code",
            cohort_writes::regenerate_code,
        )),
        owners(post(
            "/api/pathways/facilitator/cohorts/:id/notes",
            cohort_writes::add_note,
        )),
        owners(post(
            "/api/pathways/facilitator/cohorts/:id/learners",
            cohort_writes::invite,
        )),
        owners(delete(
            "/api/pathways/facilitator/cohorts/:id/invites/:inviteId",
            cohort_writes::withdraw_invite,
        )),
        owners(delete(
            "/api/pathways/facilitator/cohorts/:id/learners/:userId",
            cohort_writes::remove_learner,
        )),
        facilitators(get(
            "/api/pathways/facilitator/cohorts/:id/export",
            cohorts::export,
        )),
        facilitators(get("/api/pathways/facilitator/learners", cohorts::learners)),
        facilitators(get(
            "/api/pathways/facilitator/learners/:userId",
            cohorts::learner,
        )),
        facilitators(get(
            "/api/pathways/facilitator/cohorts/:id/gamification",
            reports::gamification,
        )),
        facilitators(get(
            "/api/pathways/facilitator/cohorts/:id/challenges",
            reports::challenges,
        )),
        facilitators(get(
            "/api/pathways/facilitator/learners/:userId/gamification",
            play::of_learner,
        )),
        facilitators(get("/api/pathways/facilitator/tracks", reports::tracks)),
        facilitators(get(
            "/api/pathways/facilitator/reports/weekly",
            reports::weekly,
        )),
        facilitators(get(
            "/api/pathways/facilitator/reports/cohort/:id",
            reports::cohort,
        )),
        facilitators(get(
            "/api/pathways/facilitator/reports/outcomes",
            reports::outcomes,
        )),
        facilitators(get(
            "/api/pathways/facilitator/reports/engagement",
            reports::engagement,
        )),
    ]
}
