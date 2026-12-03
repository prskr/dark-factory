//! The refresh sweep: once per minute the leader refreshes every grant that is due, so grants
//! nobody uses stay alive (design D9).

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use df_db::oauth_grants;
use jiff::Timestamp;
use sqlx::PgPool;
use tokio::sync::watch;

use super::OAuthGrants;
use crate::retention::{LoopEnd, every_period_while_leader};

/// Time between two sweeps.
pub const SWEEP_INTERVAL: Duration = Duration::from_secs(60);

/// The most grants one sweep refreshes.
const SWEEP_LIMIT: usize = 100;

/// The sweep of one control plane replica; only the leader runs it.
pub struct RefreshSweep {
    pool: PgPool,
    grants: Arc<OAuthGrants>,
}

impl RefreshSweep {
    pub fn new(pool: PgPool, grants: Arc<OAuthGrants>) -> Self {
        Self { pool, grants }
    }

    /// Sweeps every [`SWEEP_INTERVAL`] while `is_leader` is `true`, until `stop` turns `true` or
    /// the leader election has ended.
    pub async fn run(&self, is_leader: watch::Receiver<bool>, stop: watch::Receiver<bool>) {
        run_loop(is_leader, stop, || async {
            if let Err(error) = self.sweep(Timestamp::now()).await {
                tracing::error!(error = %error, "OAuth refresh sweep failed");
            }
        })
        .await;
    }

    /// Refreshes the grants due at `now`, one after the other. A failed refresh is logged by the
    /// refresh itself and does not stop the sweep.
    pub async fn sweep(&self, now: Timestamp) -> Result<usize, sqlx::Error> {
        let due = oauth_grants::refresh_due(&self.pool, now, SWEEP_LIMIT).await?;
        let mut refreshed = 0;
        for grant in due {
            if self.grants.refresh_if_due(grant, now).await.is_ok() {
                refreshed += 1;
            }
        }
        Ok(refreshed)
    }
}

/// The timing of the sweep, apart from what it sweeps: calls `sweep` at the start of every
/// [`SWEEP_INTERVAL`] in which `is_leader` is `true`.
async fn run_loop<F, Fut>(is_leader: watch::Receiver<bool>, stop: watch::Receiver<bool>, sweep: F)
where
    F: FnMut() -> Fut,
    Fut: Future<Output = ()>,
{
    let ended = every_period_while_leader(SWEEP_INTERVAL, is_leader, stop, sweep).await;
    if ended == LoopEnd::ElectionEnded {
        tracing::warn!("leader election ended; stopping the OAuth refresh sweep");
    }
}

#[cfg(test)]
mod tests;
