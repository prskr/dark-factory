//! Storage size metrics (change `task-retention`, section 8.2, design D12): the leader refreshes
//! the stored content bytes per kind and project and the on-disk size of each content table every
//! 15 minutes and when it becomes leader. The observable gauges `df.storage.size` and
//! `df.storage.table_size` read the cached values, so a scrape never queries the database; when
//! the replica loses leadership the cache is cleared and they report nothing.

use std::sync::{Arc, RwLock, RwLockWriteGuard};
use std::time::Duration;

use async_trait::async_trait;
use df_db::storage_metrics::{ProjectStorageSize, TableStorageSize, storage_sizes, table_sizes};
use opentelemetry::KeyValue;
use opentelemetry::metrics::Meter;
use sqlx::PgPool;
use tokio::sync::watch;
use tokio::time::MissedTickBehavior;

use crate::OrchestratorContext;
use crate::error::OrchestratorError;

#[cfg(test)]
mod tests;

/// Interval between two refreshes (D12).
pub const REFRESH_INTERVAL: Duration = Duration::from_mins(15);

/// One computed set of storage sizes (D12): the stored content bytes per kind and project and
/// the on-disk size of each content table.
#[derive(Debug, Clone, Default)]
struct StorageSnapshot {
    sizes: Vec<ProjectStorageSize>,
    tables: Vec<TableStorageSize>,
}

/// The source of the storage sizes: the database in production, a fake in tests.
#[async_trait]
trait StorageSizeSource: Send + Sync {
    /// The current storage sizes (D12).
    async fn snapshot(&self) -> Result<StorageSnapshot, OrchestratorError>;
}

/// The database source: the `df-db` storage size queries.
struct DbStorageSizes {
    pool: PgPool,
}

#[async_trait]
impl StorageSizeSource for DbStorageSizes {
    async fn snapshot(&self) -> Result<StorageSnapshot, OrchestratorError> {
        Ok(StorageSnapshot {
            sizes: storage_sizes(&self.pool).await?,
            tables: table_sizes(&self.pool).await?,
        })
    }
}

/// The storage metrics of one control plane replica; only the leader fills the cache.
pub struct StorageMetrics {
    source: Arc<dyn StorageSizeSource>,
    /// The last computed sizes. The gauge callbacks read it, the refresh loop writes it; both
    /// hold the lock only to copy the vectors out, never across an await.
    cache: Arc<RwLock<StorageSnapshot>>,
}

impl StorageMetrics {
    /// The storage metrics on the database of `ctx`, with the gauges created on `meter`.
    pub fn new(ctx: &OrchestratorContext, meter: &Meter) -> Self {
        Self::with_source(
            Arc::new(DbStorageSizes {
                pool: ctx.pool.clone(),
            }),
            meter,
        )
    }

    /// The storage metrics on `source`; tests fake the source.
    fn with_source(source: Arc<dyn StorageSizeSource>, meter: &Meter) -> Self {
        let cache = Arc::new(RwLock::new(StorageSnapshot::default()));
        // The returned handles are markers: the SDK keeps the callbacks registered on the meter
        // provider for its lifetime.
        let size_cache = Arc::clone(&cache);
        meter
            .u64_observable_gauge("df.storage.size")
            .with_unit("By")
            .with_description("Stored content bytes by kind and project")
            .with_callback(move |instrument| {
                for size in read(&size_cache).sizes {
                    instrument.observe(
                        to_u64(size.bytes),
                        &[
                            KeyValue::new("kind", size.kind.as_str()),
                            KeyValue::new("project", size.project),
                        ],
                    );
                }
            })
            .build();
        let table_cache = Arc::clone(&cache);
        meter
            .u64_observable_gauge("df.storage.table_size")
            .with_unit("By")
            .with_description("On-disk size of each content table, heap, TOAST and indexes")
            .with_callback(move |instrument| {
                for table in read(&table_cache).tables {
                    instrument.observe(to_u64(table.bytes), &[KeyValue::new("table", table.table)]);
                }
            })
            .build();
        Self { source, cache }
    }

    /// Refreshes every 15 minutes while `is_leader` is `true` and at once when the replica
    /// becomes leader, until `stop` turns `true` (or its sender is gone) or the leader election
    /// has ended. While the replica is not the leader the cache is cleared, so the gauges report
    /// nothing; a failed refresh is logged and tried again at the next tick.
    pub async fn run(&self, mut is_leader: watch::Receiver<bool>, mut stop: watch::Receiver<bool>) {
        let mut interval = tokio::time::interval(REFRESH_INTERVAL);
        interval.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            // All branches are cancel-safe; the refresh runs outside the `select!`.
            tokio::select! {
                _ = interval.tick() => {}
                changed = is_leader.changed() => {
                    if changed.is_err() {
                        // The election has ended: this replica is not the leader any more.
                        self.clear();
                        tracing::warn!("leader election ended; stopping storage metrics");
                        return;
                    }
                }
                _ = stop.wait_for(|stop| *stop) => return,
            }
            if *is_leader.borrow_and_update() {
                if let Err(e) = self.refresh().await {
                    tracing::error!(error = %e, "storage metrics refresh failed");
                }
            } else {
                self.clear();
            }
        }
    }

    /// Computes the storage sizes and stores them in the cache (D12).
    pub async fn refresh(&self) -> Result<(), OrchestratorError> {
        *write(&self.cache) = self.source.snapshot().await?;
        Ok(())
    }

    /// Clears the cache: a replica that is not the leader reports nothing (D12).
    fn clear(&self) {
        *write(&self.cache) = StorageSnapshot::default();
    }
}

/// The cache copied out from under the lock. A poisoned lock only means another thread panicked
/// while holding it; the vectors are fine.
fn read(cache: &RwLock<StorageSnapshot>) -> StorageSnapshot {
    cache
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

fn write(cache: &RwLock<StorageSnapshot>) -> RwLockWriteGuard<'_, StorageSnapshot> {
    cache
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The bytes as the gauge records them. Sizes are written from content lengths and never
/// negative; a violated invariant shows as an absurd value, not a panic in the collect.
fn to_u64(bytes: i64) -> u64 {
    u64::try_from(bytes).unwrap_or(u64::MAX)
}
