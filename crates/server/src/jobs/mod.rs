//! What is run by hand or by a deploy, on the database and not on a request: the seed, the
//! backfill of Pathways points, and the check of every learner's ledger. The server's program and
//! `cargo bright` run the same code.

use crate::db;

pub mod backfill;
pub mod ledger;
pub mod seed;
pub mod target;

/// The start of the ids of one statement's new rows. The statement appends four hexadecimal digits
/// that count them, which makes each an id as Prisma's look.
pub fn ids() -> String {
    const COUNTED: usize = 4;
    let mut id = db::cuid();
    id.truncate(id.len() - COUNTED);
    id
}

/// What a deploy runs when it is asked to, by exactly `true` and nothing else (#651). Neither keeps
/// the server from starting. A seed that was not asked for is said out loud, so that nobody wonders
/// why a new database is empty.
pub async fn on_deploy(
    run_seed: Option<&str>,
    run_backfill: Option<&str>,
    settings: &target::Settings,
    mut say: impl FnMut(&str),
) {
    if run_seed == Some("true") {
        let seeded = seed::seed(settings, |line| say(&format!("seed: {line}"))).await;
        if let Err(refusal) = seeded {
            say(&format!(
                "seed: {}. The server starts without it.",
                refusal.reason
            ));
        }
    } else {
        say("no seed: RUN_SEED is not true");
    }
    if run_backfill == Some("true") {
        let url = settings.database_url.as_deref();
        let paid = backfill::backfill(url, |line| say(&format!("backfill: {line}"))).await;
        if let Err(refusal) = paid {
            say(&format!(
                "backfill: {}. The server starts without it.",
                refusal.reason
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a deploy without a database says. A job that was asked for fails here, and is told.
    async fn said(run_seed: Option<&str>, run_backfill: Option<&str>) -> Vec<String> {
        let mut said = Vec::new();
        let settings = target::Settings::default();
        let say = |line: &str| said.push(line.to_owned());
        on_deploy(run_seed, run_backfill, &settings, say).await;
        said
    }

    #[tokio::test]
    async fn only_the_exact_word_starts_a_job_and_none_stops_a_deploy() {
        let goes_on = "The server starts without it.";
        for other in [
            None,
            Some(""),
            Some("false"),
            Some("1"),
            Some("yes"),
            Some("TRUE"),
        ] {
            let lines = said(other, other).await;
            assert_eq!(lines, ["no seed: RUN_SEED is not true"], "{other:?}");
        }
        let lines = said(Some("true"), None).await;
        assert!(
            lines.len() == 1 && lines[0].starts_with("seed: "),
            "{lines:?}"
        );
        assert!(lines[0].ends_with(goes_on), "{lines:?}");
        let lines = said(None, Some("true")).await;
        assert!(
            lines.len() == 2 && lines[1].starts_with("backfill: "),
            "{lines:?}"
        );
        assert!(lines[1].ends_with(goes_on), "{lines:?}");
    }
}
