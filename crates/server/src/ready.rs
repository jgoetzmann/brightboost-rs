//! `/api/ready`: one database probe at a time, answered within its deadline.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use sqlx::PgPool;
use tokio::sync::watch;

const TIMEOUT: Duration = Duration::from_millis(1500);

type Probe = watch::Receiver<Option<bool>>;

#[derive(Clone, Debug, Default)]
pub struct Ready(Arc<Mutex<Option<Probe>>>);

impl Ready {
    /// Callers share the probe in flight. One that outlives its deadline keeps
    /// answering `false` until the driver lets go of it.
    pub async fn check(&self, db: &PgPool) -> bool {
        let mut probe = self.join(db);
        let answer = probe.wait_for(Option::is_some).await;
        answer.is_ok_and(|ready| *ready == Some(true))
    }

    fn join(&self, db: &PgPool) -> Probe {
        let mut slot = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(probe) = &*slot {
            return probe.clone();
        }
        let (tell, probe) = watch::channel(None);
        *slot = Some(probe.clone());
        let (this, db) = (self.clone(), db.clone());
        tokio::spawn(async move {
            let mut query = std::pin::pin!(sqlx::query_scalar!("SELECT 1").fetch_one(&db));
            let settled = tokio::select! {
                result = &mut query => Some(result.is_ok()),
                () = tokio::time::sleep(TIMEOUT) => None,
            };
            tell.send_replace(Some(settled.unwrap_or(false)));
            if settled.is_none() {
                let _ = query.await;
            }
            *this.0.lock().unwrap_or_else(PoisonError::into_inner) = None;
        });
        probe
    }
}
