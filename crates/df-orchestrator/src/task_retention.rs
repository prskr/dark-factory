//! Task retention (change `task-retention`, design D5): the leader's hourly scan tombstones the
//! due trees as the retention policy, purges deleted tasks past the delay and sweeps
//! unreferenced stored blob keys. The instance period is synced as soon as a replica becomes
//! leader (design D3).

use std::time::Duration;

use df_core::{Principal, TaskKey, system_reason};
use df_db::lifecycle_events::VolumeDestroyedReason;
use df_db::task_retention::purge::{self, PurgeCandidate};
use df_db::task_retention::{
    delete_due_task, due_trees, retention_on_anywhere, sync_instance_period,
};
use df_db::volumes::{self, DELETE_TIMEOUT};
use jiff::Timestamp;
use tokio::sync::watch;

use crate::OrchestratorContext;
use crate::error::OrchestratorError;

/// Interval between two scans (D5).
pub const SCAN_INTERVAL: Duration = Duration::from_hours(1);

/// What one scan did.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ScanCounts {
    /// Trees tombstoned by the retention policy.
    pub tombstoned: usize,
    /// Tasks purged.
    pub purged: usize,
    /// Export lease rows removed.
    pub leases_removed: u64,
    /// Stored blob keys swept.
    pub keys_swept: u64,
}

/// The retention scan of one control plane replica; only the leader runs it.
pub struct TaskRetention {
    ctx: OrchestratorContext,
    delete_timeout: Duration,
    /// Test seam: notified after every tick of the scan interval, so a test waits for a tick to
    /// have run instead of yielding and hoping the timer has fired.
    #[cfg(test)]
    pub(crate) tick_hook: Option<std::sync::Arc<tokio::sync::Notify>>,
}

impl TaskRetention {
    pub fn new(ctx: OrchestratorContext) -> Self {
        Self {
            ctx,
            delete_timeout: DELETE_TIMEOUT,
            #[cfg(test)]
            tick_hook: None,
        }
    }

    /// Scans once per hour while `is_leader` is `true`, until `stop` turns `true` (or its sender
    /// is gone) or the leader election has ended — a stop that is already set ends the loop at
    /// once, before the first tick. The instance period is synced as soon as the replica becomes
    /// leader (D3), not at the next tick; the stop is observed between scans, between the tasks
    /// of a scan and between the batches of a purge.
    pub async fn run(&self, is_leader: watch::Receiver<bool>, stop: watch::Receiver<bool>) {
        let mut leader_rx = is_leader;
        let mut stop_rx = stop;
        let stopping = {
            let stop = stop_rx.clone();
            move || *stop.borrow()
        };
        let mut interval = tokio::time::interval(SCAN_INTERVAL);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut synced = false;
        loop {
            // A stop that is already set ends the loop before the next tick; inside the
            // `select!` the immediate first tick of `interval` could otherwise win against it.
            if *stop_rx.borrow_and_update() {
                return;
            }
            tokio::select! {
                _ = interval.tick() => {
                    let leader = *leader_rx.borrow_and_update();
                    if leader {
                        if !synced {
                            synced = self.sync_period_logged().await;
                        }
                        if let Err(e) = self.scan(Timestamp::now(), &stopping).await {
                            tracing::error!(error = %e, "task retention scan failed");
                        }
                    }
                    // Test seam: the tick has run (and its work is done), whatever it did.
                    #[cfg(test)]
                    if let Some(hook) = &self.tick_hook {
                        hook.notify_one();
                    }
                }
                changed = leader_rx.changed() => {
                    if changed.is_err() {
                        tracing::warn!("leader election ended; stopping task retention");
                        return;
                    }
                    let leader = *leader_rx.borrow_and_update();
                    if leader {
                        // Became leader: sync the instance period at once (D3), not at the
                        // next tick. A failed sync is tried again at the next tick.
                        synced = self.sync_period_logged().await;
                    } else {
                        synced = false;
                    }
                }
                stop_changed = stop_rx.changed() => {
                    if stop_changed.is_err() {
                        // The sender is gone.
                        return;
                    }
                    if *stop_rx.borrow_and_update() {
                        return;
                    }
                }
            }
        }
    }

    /// Brings `instance_retention` in step with the configured period (D3), audited as
    /// `instance.task_retention` on change (D10). A failure is logged and reported as `false`,
    /// so the next tick tries again.
    async fn sync_period_logged(&self) -> bool {
        match self.sync_period().await {
            Ok(()) => true,
            Err(e) => {
                tracing::error!(error = %e, "failed to sync the instance retention period");
                false
            }
        }
    }

    /// One scan at `now` (D5): tombstones the due trees, purges the deleted tasks past the
    /// delay, oldest first, removes expired export leases and sweeps unreferenced stored blob
    /// keys. An error on one task is logged and the scan goes on with the next; the failed task
    /// is tried again at the next scan.
    pub async fn scan(
        &self,
        now: Timestamp,
        stopping: impl Fn() -> bool,
    ) -> Result<ScanCounts, OrchestratorError> {
        let mut counts = ScanCounts::default();
        // Step 1: tombstone the due trees as the retention policy (D5 step 1) — only when
        // retention is on anywhere (instance or a project period); otherwise there is nothing
        // to select.
        if retention_on_anywhere(&self.ctx.pool).await? {
            self.tombstone_due_trees(now, &stopping, &mut counts).await;
        }
        // Step 2: purge the deleted tasks (D5 step 2).
        for candidate in purge::purge_candidates(&self.ctx.pool, now).await? {
            if stopping() {
                return Ok(counts);
            }
            match self.purge_one(&candidate, now, &stopping).await {
                Ok(true) => counts.purged += 1,
                Ok(false) => {}
                Err(e) => {
                    tracing::error!(error = %e, task_key = %candidate.key, "failed to purge a deleted task");
                }
            }
        }
        // Expired export leases and the sweep of stored blob keys (D5 step 3, D11, D13).
        if !stopping() {
            counts.leases_removed = purge::remove_expired_leases(&self.ctx.pool, now).await?;
            counts.keys_swept = purge::sweep_stored_blobs(&self.ctx.pool, now).await?;
        }
        Ok(counts)
    }

    /// Step 1 of the scan (D5): tombstone the due trees, each in its own transaction. An error
    /// on one candidate is logged and the scan goes on with the next candidate and then the
    /// purge; the failed tree is tried again at the next scan.
    async fn tombstone_due_trees(
        &self,
        now: Timestamp,
        stopping: &impl Fn() -> bool,
        counts: &mut ScanCounts,
    ) {
        let trees = match due_trees(&self.ctx.pool, now).await {
            Ok(trees) => trees,
            Err(e) => {
                tracing::error!(error = %e, "failed to select the due trees");
                return;
            }
        };
        for tree in trees {
            if stopping() {
                return;
            }
            match self.tombstone_one(&tree.key, now).await {
                Ok(true) => counts.tombstoned += 1,
                Ok(false) => {}
                Err(e) => {
                    tracing::error!(error = %e, task_key = %tree.key, "failed to tombstone a due tree");
                }
            }
        }
    }

    /// Tombstones one due tree in its own transaction, re-checking due and hold under the row
    /// locks; `Ok(false)` when a re-check fails.
    async fn tombstone_one(
        &self,
        key: &TaskKey,
        now: Timestamp,
    ) -> Result<bool, OrchestratorError> {
        let mut tx = self.ctx.pool.begin().await?;
        let deleted = delete_due_task(&mut tx, key, now, &system_principal()).await?;
        if deleted {
            tx.commit().await?;
        }
        Ok(deleted)
    }

    /// Purges one task (D5 step 2): the content tables, the volume if one exists, the blob
    /// references, then `purged_at`. Returns whether the task was purged; a stop mid-purge
    /// leaves it for the next scan, and every step is idempotent.
    async fn purge_one(
        &self,
        candidate: &PurgeCandidate,
        now: Timestamp,
        stopping: &impl Fn() -> bool,
    ) -> Result<bool, OrchestratorError> {
        if !purge::claim_purge(&self.ctx.pool, candidate.task_id, now).await? {
            return Ok(false);
        }
        let counts = purge::purge_content(&self.ctx.pool, candidate.task_id, stopping).await?;
        if stopping() {
            return Ok(false);
        }
        volumes::delete_volume_if_present(
            &self.ctx.pool,
            self.ctx.provider.as_ref(),
            &self.ctx.config.events,
            candidate.task_id,
            VolumeDestroyedReason::Retention,
            self.delete_timeout,
        )
        .await?;
        purge::purge_blob_refs(&self.ctx.pool, candidate.task_id).await?;
        purge::mark_purged(&self.ctx.pool, candidate.task_id, now).await?;
        tracing::info!(task_key = %candidate.key, ?counts, "purged a deleted task");
        Ok(true)
    }

    /// Brings `instance_retention` in step with the configured period (D3), audited as
    /// `instance.task_retention` on change (D10).
    async fn sync_period(&self) -> Result<(), OrchestratorError> {
        sync_instance_period(
            &self.ctx.pool,
            self.ctx.config.task_retention.delete_after_days,
            &system_principal(),
        )
        .await?;
        Ok(())
    }
}

/// The retention policy as the actor of automatic deletions (D10).
fn system_principal() -> Principal {
    Principal::system(system_reason::RETENTION)
}

#[cfg(test)]
mod tests;
