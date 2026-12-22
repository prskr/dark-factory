//! Tests of the storage metrics (change `task-retention`, task 8.2, design D12): the gauges
//! report the cached values after a refresh, a non-leader reports nothing, a collect runs no
//! query, a periodic refresh picks up a purge, and the Prometheus exporter renders the unit
//! suffix once.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use df_db::blobs::sha256_hex;
use df_db::storage_metrics::{ProjectStorageSize, StorageKind};
use df_telemetry::testing::Probe;
use opentelemetry::metrics::MeterProvider as _;
use prometheus::Encoder as _;
use sqlx::PgPool;
use tokio::sync::watch;

use super::*;
use crate::testing::Env;
use async_trait::async_trait;

/// The spec scenario "Artifacts of one project": 3 MiB of artifacts in project `DF`.
const THREE_MIB: i64 = 3 * 1024 * 1024;
/// The same size as the gauges record it; the probe reads `f64`.
const THREE_MIB_F64: f64 = 3_145_728.0;

/// A fake source with fixed values and a call counter: a collect must not add a call.
#[derive(Debug, Default)]
struct FakeSource {
    calls: AtomicUsize,
    snapshot: Mutex<StorageSnapshot>,
}

impl FakeSource {
    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    fn set_sizes(&self, sizes: Vec<ProjectStorageSize>) {
        self.snapshot.lock().unwrap().sizes = sizes;
    }
}

#[async_trait]
impl StorageSizeSource for FakeSource {
    async fn snapshot(&self) -> Result<StorageSnapshot, OrchestratorError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(self.snapshot.lock().unwrap().clone())
    }
}

fn size(kind: StorageKind, project: &str, bytes: i64) -> ProjectStorageSize {
    ProjectStorageSize {
        kind,
        project: project.to_owned(),
        bytes,
    }
}

/// The `df.storage.size{kind="artifact",project="DF"}` value the probe reads back.
fn artifact_bytes(probe: &Probe) -> f64 {
    probe.total(
        "df.storage.size",
        &[("kind", "artifact"), ("project", "DF")],
    )
}

/// Whether the probe reads the 3 MiB artifact sum; a margin comparison, the probe reads `f64`.
fn is_three_mib(probe: &Probe) -> bool {
    (artifact_bytes(probe) - THREE_MIB_F64).abs() < 0.5
}

/// Waits until `check` holds, up to 10 s of real time. The clock is paused in the loop tests,
/// so the sleeps yield to the loop task instead of waiting out the paused time.
async fn until(mut check: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !check() {
        assert!(
            std::time::Instant::now() < deadline,
            "the condition was not met within 10 s"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// An artifact of `size` bytes on `task`, written through the seam (no `content`).
async fn artifact(pool: &PgPool, task: df_core::TaskId, name: &str, size: i64) {
    sqlx::query(
        "INSERT INTO task_artifacts (task_id, name, kind, mime_type, size, content, sha256)
         VALUES ($1, $2, 'text', 'text/markdown', $3, NULL, $4)",
    )
    .bind(task.as_uuid())
    .bind(name)
    .bind(size)
    .bind(sha256_hex(name.as_bytes()))
    .execute(pool)
    .await
    .unwrap();
}

// Scenario "Artifacts of one project": after a refresh the gauge shows the summed bytes, read
// from the database through `new`.
#[tokio::test]
async fn gauges_report_the_cached_sizes_after_a_refresh() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    artifact(&pool, env.task.id, "report.md", THREE_MIB).await;
    let probe = Probe::new();
    let metrics = StorageMetrics::new(&env.ctx, &probe.meter());

    metrics.refresh().await.unwrap();

    assert_eq!(artifact_bytes(&probe), THREE_MIB_F64);
    assert!(
        probe.total("df.storage.table_size", &[("table", "transcript_items")]) > 0.0,
        "the on-disk size of a content table"
    );
}

// Scenarios "Non-leader replica" and the refresh when a replica becomes leader (D12): the loop
// refreshes only while leader and clears the cache when leadership is lost or the election ends.
#[tokio::test(start_paused = true)]
async fn run_refreshes_only_while_leader_and_clears_the_cache_on_its_loss() {
    let probe = Probe::new();
    let source = Arc::new(FakeSource::default());
    source.set_sizes(vec![size(StorageKind::Artifact, "DF", THREE_MIB)]);
    let metrics = StorageMetrics::with_source(source.clone(), &probe.meter());
    let (leader_tx, leader_rx) = watch::channel(false);
    let (_stop_tx, stop_rx) = watch::channel(false);
    let running = tokio::spawn(async move { metrics.run(leader_rx, stop_rx).await });

    // A full interval without leadership: no refresh, the scrape shows nothing.
    tokio::time::sleep(REFRESH_INTERVAL).await;
    assert_eq!(source.calls(), 0);
    assert!(probe.values("df.storage.size", "kind").is_empty());

    // Gaining leadership refreshes at once, not at the next interval. A tick that fired while
    // the replica was not leader can land together with the change, so the count is a lower
    // bound, not an exact one.
    leader_tx.send_replace(true);
    until(|| is_three_mib(&probe)).await;
    assert!(
        source.calls() >= 1,
        "the leadership change refreshed at once"
    );

    // Losing it clears the cache: the gauges report nothing again, and a full interval without
    // leadership runs no refresh. The loop is sequential, so once the cache is clear no refresh
    // is in flight any more.
    leader_tx.send_replace(false);
    until(|| probe.values("df.storage.size", "kind").is_empty()).await;
    let calls_after_loss = source.calls();
    tokio::time::sleep(REFRESH_INTERVAL).await;
    assert_eq!(
        source.calls(),
        calls_after_loss,
        "no refresh without leadership"
    );
    assert!(probe.values("df.storage.size", "kind").is_empty());

    // Gaining it again refreshes again: the values can only come back through a refresh.
    leader_tx.send_replace(true);
    until(|| is_three_mib(&probe)).await;
    assert!(
        source.calls() > calls_after_loss,
        "gaining leadership refreshed again"
    );

    // The election ending clears the cache too and stops the loop.
    drop(leader_tx);
    until(|| probe.values("df.storage.size", "kind").is_empty()).await;
    running.await.unwrap();
}

// Scenario "Scrape between refreshes": a collect reads the cache, never the source.
#[tokio::test]
async fn a_collect_runs_no_query() {
    let probe = Probe::new();
    let source = Arc::new(FakeSource::default());
    source.set_sizes(vec![size(StorageKind::Artifact, "DF", THREE_MIB)]);
    let metrics = StorageMetrics::with_source(source.clone(), &probe.meter());
    metrics.refresh().await.unwrap();
    assert_eq!(source.calls(), 1);
    assert_eq!(artifact_bytes(&probe), THREE_MIB_F64);

    for _ in 0..3 {
        assert_eq!(artifact_bytes(&probe), THREE_MIB_F64);
    }
    assert_eq!(
        source.calls(),
        1,
        "a collect reads the cache, not the source"
    );
}

// Scenario "Purge shrinks the value": the refresh after one interval recomputes the sums.
#[tokio::test(start_paused = true)]
async fn a_periodic_refresh_picks_up_a_purge() {
    let probe = Probe::new();
    let source = Arc::new(FakeSource::default());
    source.set_sizes(vec![size(StorageKind::Artifact, "DF", THREE_MIB)]);
    let metrics = StorageMetrics::with_source(source.clone(), &probe.meter());
    let (_leader_tx, leader_rx) = watch::channel(true);
    let (stop_tx, stop_rx) = watch::channel(false);
    let running = tokio::spawn(async move { metrics.run(leader_rx, stop_rx).await });
    until(|| is_three_mib(&probe)).await;

    // The purge removes the artifacts; the refresh after one interval reports the lower sum.
    source.set_sizes(Vec::new());
    tokio::time::sleep(REFRESH_INTERVAL).await;
    until(|| probe.values("df.storage.size", "kind").is_empty()).await;
    assert!(source.calls() >= 2, "the interval refresh ran again");

    stop_tx.send_replace(true);
    running.await.unwrap();
}

// The Prometheus exporter renders `df.storage.size` (unit `By`) as `df_storage_size_bytes` and
// `df.storage.table_size` as `df_storage_table_size_bytes`: the unit suffix exactly once.
#[tokio::test]
async fn prometheus_renders_the_unit_suffix_once() {
    let source = Arc::new(FakeSource::default());
    source.set_sizes(vec![size(StorageKind::Artifact, "DF", THREE_MIB)]);
    source.snapshot.lock().unwrap().tables = vec![TableStorageSize {
        table: "transcript_items".to_owned(),
        bytes: 8192,
    }];
    let registry = prometheus::Registry::new();
    let reader = opentelemetry_prometheus::exporter()
        .with_registry(registry.clone())
        .build()
        .unwrap();
    let provider = opentelemetry_sdk::metrics::SdkMeterProvider::builder()
        .with_reader(reader)
        .build();
    let metrics = StorageMetrics::with_source(source, &provider.meter("test"));
    metrics.refresh().await.unwrap();

    let mut body = Vec::new();
    prometheus::TextEncoder::new()
        .encode(&registry.gather(), &mut body)
        .unwrap();
    let text = String::from_utf8(body).unwrap();

    let size_line = text
        .lines()
        .find(|line| line.starts_with("df_storage_size_bytes{"))
        .expect("a df_storage_size_bytes series");
    assert!(size_line.contains("kind=\"artifact\""), "{size_line}");
    assert!(size_line.contains("project=\"DF\""), "{size_line}");
    let value: f64 = size_line
        .rsplit(' ')
        .next()
        .unwrap()
        .parse()
        .expect("the series value");
    assert_eq!(value, THREE_MIB_F64, "{size_line}");
    assert!(
        text.lines()
            .any(|line| line.starts_with("df_storage_table_size_bytes{")),
        "a df_storage_table_size_bytes series: {text}"
    );
    assert!(!text.contains("df_storage_size_bytes_bytes"), "{text}");
    assert!(
        !text.contains("df_storage_table_size_bytes_bytes"),
        "{text}"
    );
}
