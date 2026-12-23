//! Tests of the build retention scan (change `image-build-retention`, design D6): one
//! end-to-end case of the due rule and of the in-use rule (both tested at the query layer in
//! `df-db`), the scan's handling of each registry outcome, and the loop.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use df_core::config::ImageBuildConfig;
use df_core::testing::FakeBuildProvider;
use df_core::{BuildContainer, ImageBuildId, ProjectId, ProviderError, RunId};
use df_db::image_builds::{ImageBuild, append_log, get_build, list_builds};
use jiff::Timestamp;
use sqlx::PgPool;
use tokio::sync::watch;

use super::*;
use crate::image_builds::registry::PushCredential;
use crate::testing::Env;

/// The default build retention (design D7): seven days.
const RETENTION_SECONDS: u64 = 604_800;

const HOST: &str = "registry.example.org";

fn days(n: i64) -> i64 {
    n * 24 * 3600
}

/// The image reference of build `number`: `<HOST>/df/df:ab12-<number>`.
fn image_ref(number: i64) -> String {
    format!("{HOST}/df/df:ab12-{number}")
}

/// The digest reference of build `number`: `<image_ref>@<digest>`, as `runs.image` holds it.
fn digest_reference(number: i64, digest: &str) -> String {
    format!("{}@{digest}", image_ref(number))
}

/// The push Secret's `.dockerconfigjson` with a credential for [`HOST`].
fn push_secret() -> Vec<u8> {
    br#"{"auths":{"registry.example.org":{"username":"user","password":"pass"}}}"#.to_vec()
}

/// A fake [`RegistryClient`] that scripts the outcome per digest and records the calls. The
/// default outcome is `Deleted`; a 404 counts as `Deleted` too (design D5), so "Image already
/// gone" is the same outcome here as "Registry deletes the image" — the client maps both (task
/// 3.4).
#[derive(Default)]
struct FakeRegistry {
    calls: Mutex<Vec<(String, String, String)>>,
    outcomes: Mutex<HashMap<String, DeleteOutcome>>,
}

impl FakeRegistry {
    fn calls(&self) -> Vec<(String, String, String)> {
        self.calls.lock().unwrap().clone()
    }

    fn set_outcome(&self, digest: &str, outcome: DeleteOutcome) {
        self.outcomes
            .lock()
            .unwrap()
            .insert(digest.to_owned(), outcome);
    }
}

#[async_trait]
impl RegistryClient for FakeRegistry {
    async fn delete_manifest(
        &self,
        host: &str,
        repository: &str,
        digest: &str,
        _credential: &PushCredential,
    ) -> DeleteOutcome {
        self.calls.lock().unwrap().push((
            host.to_owned(),
            repository.to_owned(),
            digest.to_owned(),
        ));
        self.outcomes
            .lock()
            .unwrap()
            .get(digest)
            .cloned()
            .unwrap_or(DeleteOutcome::Deleted)
    }
}

struct Fixture {
    env: Env,
    builds: FakeBuildProvider,
    registry: Arc<FakeRegistry>,
    config: Arc<ImageBuildConfig>,
}

impl Fixture {
    fn pool(&self) -> &PgPool {
        &self.env.ctx.pool
    }

    fn retention(&self) -> BuildRetention {
        BuildRetention::new(
            self.pool().clone(),
            Arc::new(self.builds.clone()),
            self.registry.clone(),
            self.config.clone(),
        )
    }

    async fn build(&self, id: ImageBuildId) -> ImageBuild {
        get_build(self.pool(), id).await.unwrap().unwrap()
    }
}

async fn fixture(retention_seconds: u64) -> Fixture {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    sqlx::query("UPDATE projects SET image_source = 'build'")
        .execute(&pool)
        .await
        .unwrap();
    let builds = FakeBuildProvider::new();
    builds.set_push_credentials(Ok(Some(push_secret())));
    Fixture {
        env,
        builds,
        registry: Arc::new(FakeRegistry::default()),
        config: Arc::new(ImageBuildConfig {
            push_secret: "df-push".into(),
            retention_seconds,
            ..ImageBuildConfig::default()
        }),
    }
}

/// Inserts a build directly: `number`, `state`, finished `finished_seconds_ago` seconds ago
/// (`None`: still active), with `digest` and the image reference [`image_ref`]`(number)`; stores
/// one log chunk. Every build gets an image reference; a queued build would not have one yet,
/// which changes nothing for the scan.
async fn build_with(
    pool: &PgPool,
    project: ProjectId,
    number: i64,
    state: &str,
    finished_seconds_ago: Option<i64>,
    digest: Option<&str>,
) -> ImageBuild {
    let id = ImageBuildId::new();
    sqlx::query(
        "INSERT INTO image_builds (id, project_id, number, state, digest, image_ref, created_by, \
         finished_at) \
         VALUES ($1, $2, $3, $4, $5, $6, 'test', \
                 CASE WHEN $7::bigint IS NULL THEN NULL \
                      ELSE now() - $7::bigint * interval '1 second' END)",
    )
    .bind(id.as_uuid())
    .bind(project.as_uuid())
    .bind(number)
    .bind(state)
    .bind(digest)
    .bind(image_ref(number))
    .bind(finished_seconds_ago)
    .execute(pool)
    .await
    .unwrap();
    append_log(pool, id, BuildContainer::Builder, "log line\n")
        .await
        .unwrap();
    get_build(pool, id).await.unwrap().unwrap()
}

/// A run of task `DF-1` that pins `image` (a digest reference) and has not ended.
async fn run_pinning(pool: &PgPool, env: &Env, image: &str) -> RunId {
    let run_id = RunId::new();
    sqlx::query(
        "INSERT INTO runs (id, task_id, number, state, image) VALUES ($1, $2, 1, 'running', $3)",
    )
    .bind(run_id.as_uuid())
    .bind(env.task.id.as_uuid())
    .bind(image)
    .execute(pool)
    .await
    .unwrap();
    run_id
}

async fn end_run(pool: &PgPool, run: RunId) {
    sqlx::query("UPDATE runs SET state = 'succeeded', ended_at = now() WHERE id = $1")
        .bind(run.as_uuid())
        .execute(pool)
        .await
        .unwrap();
}

async fn log_rows(pool: &PgPool, build: ImageBuildId) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM image_build_logs WHERE build_id = $1")
        .bind(build.as_uuid())
        .fetch_one(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn old_failed_build_loses_its_log_and_image() {
    // "Old failed build": builds 1 (succeeded), 2 (failed) and 3 (succeeded) of DF all finished 8
    // days ago and the defaults apply.
    let f = fixture(RETENTION_SECONDS).await;
    let one = build_with(
        f.pool(),
        f.env.project_id,
        1,
        "succeeded",
        Some(days(8)),
        Some("sha256:d1"),
    )
    .await;
    let two = build_with(f.pool(), f.env.project_id, 2, "failed", Some(days(8)), None).await;
    let three = build_with(
        f.pool(),
        f.env.project_id,
        3,
        "succeeded",
        Some(days(8)),
        Some("sha256:d3"),
    )
    .await;

    let counts = f.retention().scan(Timestamp::now()).await.unwrap();

    assert_eq!(counts.logs_deleted, 2);
    assert_eq!(counts.images_deleted, 1);
    assert_eq!(counts.images_refused, 0);
    let one = f.build(one.id).await;
    assert!(one.log_deleted_at.is_some());
    assert!(one.image_deleted_at.is_some());
    assert_eq!(
        log_rows(f.pool(), one.id).await,
        0,
        "the stored log is gone"
    );
    let two = f.build(two.id).await;
    assert!(two.log_deleted_at.is_some());
    assert!(
        two.image_deleted_at.is_none(),
        "a failed build recorded no digest"
    );
    let three = f.build(three.id).await;
    assert!(
        three.log_deleted_at.is_none(),
        "the latest succeeded build keeps its log"
    );
    assert!(
        three.image_deleted_at.is_none(),
        "the latest succeeded build keeps its image"
    );
    assert_eq!(log_rows(f.pool(), three.id).await, 1);
    // "Registry deletes the image": the delete went to the registry and repository of the
    // recorded image_ref, by digest.
    assert_eq!(
        f.registry.calls(),
        [(HOST.to_owned(), "df/df".to_owned(), "sha256:d1".to_owned())]
    );
    // The build list still shows #3, #2 and #1.
    assert_eq!(
        list_builds(f.pool(), f.env.project_id).await.unwrap().len(),
        3
    );
}

#[tokio::test]
async fn an_image_pinned_by_a_running_run_is_deleted_once_the_run_ended() {
    // "Pinned by a running run": build 4 of DF is due for retention and run 1 of DF-1,
    // provisioned with build 4's image, still runs.
    let f = fixture(RETENTION_SECONDS).await;
    let four = build_with(
        f.pool(),
        f.env.project_id,
        4,
        "succeeded",
        Some(days(8)),
        Some("sha256:d4"),
    )
    .await;
    let five = build_with(
        f.pool(),
        f.env.project_id,
        5,
        "succeeded",
        Some(days(1)),
        Some("sha256:d5"),
    )
    .await;
    let run = run_pinning(f.pool(), &f.env, &digest_reference(4, "sha256:d4")).await;

    let counts = f.retention().scan(Timestamp::now()).await.unwrap();

    assert_eq!(counts.logs_deleted, 1, "the log is deleted");
    assert_eq!(
        counts.images_deleted, 0,
        "the image stays while the run runs"
    );
    assert!(f.registry.calls().is_empty());
    assert!(f.build(four.id).await.log_deleted_at.is_some());
    assert!(f.build(four.id).await.image_deleted_at.is_none());

    // The first scan after run 1 ended deletes the image.
    end_run(f.pool(), run).await;
    let counts = f.retention().scan(Timestamp::now()).await.unwrap();
    assert_eq!(counts.images_deleted, 1);
    assert_eq!(
        f.registry.calls(),
        [(HOST.to_owned(), "df/df".to_owned(), "sha256:d4".to_owned())]
    );
    assert!(f.build(four.id).await.image_deleted_at.is_some());
    assert!(f.build(five.id).await.image_deleted_at.is_none());
}

#[tokio::test]
async fn an_unreachable_registry_ends_the_image_phase_and_records_nothing() {
    // "Registry not reachable": the registry can't be reached while the scan deletes the images
    // of builds 2 and 3.
    let f = fixture(RETENTION_SECONDS).await;
    let two = build_with(
        f.pool(),
        f.env.project_id,
        2,
        "succeeded",
        Some(days(8)),
        Some("sha256:d2"),
    )
    .await;
    let three = build_with(
        f.pool(),
        f.env.project_id,
        3,
        "succeeded",
        Some(days(8)),
        Some("sha256:d3"),
    )
    .await;
    let _four = build_with(
        f.pool(),
        f.env.project_id,
        4,
        "succeeded",
        Some(days(1)),
        Some("sha256:d4"),
    )
    .await;
    f.registry.set_outcome(
        "sha256:d2",
        DeleteOutcome::Unavailable("connection refused".into()),
    );

    let counts = f.retention().scan(Timestamp::now()).await.unwrap();

    assert_eq!(counts.logs_deleted, 2);
    assert_eq!(counts.images_deleted, 0);
    assert_eq!(
        f.registry.calls().len(),
        1,
        "no further delete is sent in this scan"
    );
    assert!(f.build(two.id).await.image_deleted_at.is_none());
    assert!(f.build(three.id).await.image_deleted_at.is_none());

    // The next scan tries again.
    f.registry.set_outcome("sha256:d2", DeleteOutcome::Deleted);
    let counts = f.retention().scan(Timestamp::now()).await.unwrap();
    assert_eq!(counts.images_deleted, 2);
    assert_eq!(f.registry.calls().len(), 3);
}

#[tokio::test]
async fn a_rejected_credential_skips_the_remaining_images_of_the_host() {
    // "Credential rejected": the registry answers 401 to the delete of build 2's image after the
    // push Secret's credential was sent.
    let f = fixture(RETENTION_SECONDS).await;
    let two = build_with(
        f.pool(),
        f.env.project_id,
        2,
        "succeeded",
        Some(days(8)),
        Some("sha256:d2"),
    )
    .await;
    let three = build_with(
        f.pool(),
        f.env.project_id,
        3,
        "succeeded",
        Some(days(8)),
        Some("sha256:d3"),
    )
    .await;
    let _four = build_with(
        f.pool(),
        f.env.project_id,
        4,
        "succeeded",
        Some(days(1)),
        Some("sha256:d4"),
    )
    .await;
    f.registry.set_outcome(
        "sha256:d2",
        DeleteOutcome::ConfigFault(
            "the registry answered 401 after the push credential was sent".into(),
        ),
    );
    let (logs, _guard) = df_telemetry::testing::capture("error");

    let counts = f.retention().scan(Timestamp::now()).await.unwrap();

    assert_eq!(counts.images_deleted, 0);
    assert_eq!(
        f.registry.calls().len(),
        1,
        "the remaining images of the host are skipped"
    );
    assert!(f.build(two.id).await.image_deleted_at.is_none());
    assert!(f.build(three.id).await.image_deleted_at.is_none());
    let captured = logs.text();
    assert!(captured.contains("df-push"), "{captured}");
    assert!(captured.contains(HOST), "{captured}");

    // The next scan tries again.
    f.registry.set_outcome("sha256:d2", DeleteOutcome::Deleted);
    let counts = f.retention().scan(Timestamp::now()).await.unwrap();
    assert_eq!(counts.images_deleted, 2);
}

#[tokio::test]
async fn no_credential_for_the_registry_host_sends_no_delete() {
    // "No credential for the registry host": the push Secret has no entry for
    // registry.example.org, the host of build 2's image.
    let f = fixture(RETENTION_SECONDS).await;
    f.builds.set_push_credentials(Ok(Some(
        br#"{"auths":{"other.example.org":{"username":"user","password":"pass"}}}"#.to_vec(),
    )));
    let two = build_with(
        f.pool(),
        f.env.project_id,
        2,
        "succeeded",
        Some(days(8)),
        Some("sha256:d2"),
    )
    .await;
    let three = build_with(
        f.pool(),
        f.env.project_id,
        3,
        "succeeded",
        Some(days(8)),
        Some("sha256:d3"),
    )
    .await;
    let _four = build_with(
        f.pool(),
        f.env.project_id,
        4,
        "succeeded",
        Some(days(1)),
        Some("sha256:d4"),
    )
    .await;
    let (logs, _guard) = df_telemetry::testing::capture("error");

    let counts = f.retention().scan(Timestamp::now()).await.unwrap();

    assert_eq!(counts.logs_deleted, 2);
    assert_eq!(counts.images_deleted, 0);
    assert!(f.registry.calls().is_empty(), "no delete is sent");
    assert!(f.build(two.id).await.image_deleted_at.is_none());
    assert!(f.build(three.id).await.image_deleted_at.is_none());
    let captured = logs.text();
    assert!(captured.contains("df-push"), "{captured}");
    assert!(captured.contains(HOST), "{captured}");
}

#[tokio::test]
async fn a_missing_push_secret_deletes_the_logs_but_no_image() {
    // "Push Secret missing": the push Secret doesn't exist during the scan. A failed read behaves
    // the same (design D6 step 2).
    for (case, credentials) in [
        ("the Secret does not exist", Ok(None)),
        (
            "the read fails",
            Err(ProviderError::Backend("cluster unreachable".into())),
        ),
    ] {
        let f = fixture(RETENTION_SECONDS).await;
        f.builds.set_push_credentials(credentials);
        let two = build_with(
            f.pool(),
            f.env.project_id,
            2,
            "succeeded",
            Some(days(8)),
            Some("sha256:d2"),
        )
        .await;
        let three = build_with(
            f.pool(),
            f.env.project_id,
            3,
            "succeeded",
            Some(days(8)),
            Some("sha256:d3"),
        )
        .await;
        let _four = build_with(
            f.pool(),
            f.env.project_id,
            4,
            "succeeded",
            Some(days(1)),
            Some("sha256:d4"),
        )
        .await;
        let (logs, _guard) = df_telemetry::testing::capture("error");

        let counts = f.retention().scan(Timestamp::now()).await.unwrap();

        assert_eq!(counts.logs_deleted, 2, "{case}");
        assert_eq!(counts.images_deleted, 0, "{case}");
        assert!(f.registry.calls().is_empty(), "{case}");
        assert!(f.build(two.id).await.image_deleted_at.is_none(), "{case}");
        assert!(f.build(three.id).await.image_deleted_at.is_none(), "{case}");
        let captured = logs.text();
        assert!(captured.contains("df-push"), "{case}: {captured}");

        // The next scan tries the images again.
        f.builds.set_push_credentials(Ok(Some(push_secret())));
        let counts = f.retention().scan(Timestamp::now()).await.unwrap();
        assert_eq!(counts.images_deleted, 2, "{case}");
    }
}

#[tokio::test]
async fn at_most_fifty_image_deletes_per_scan() {
    // Design D5: at most 50 image deletes per scan, so a large backlog after an upgrade spreads
    // over hours; the remaining builds are due again at the next scan.
    let f = fixture(RETENTION_SECONDS).await;
    for number in 1..=55 {
        let digest = format!("sha256:{number:04x}");
        let build = build_with(
            f.pool(),
            f.env.project_id,
            number,
            "succeeded",
            Some(days(8)),
            Some(digest.as_str()),
        )
        .await;
        // The log phase is not what this test checks.
        sqlx::query("UPDATE image_builds SET log_deleted_at = now() WHERE id = $1")
            .bind(build.id.as_uuid())
            .execute(f.pool())
            .await
            .unwrap();
    }
    let _latest = build_with(
        f.pool(),
        f.env.project_id,
        56,
        "succeeded",
        Some(days(1)),
        Some("sha256:ffff"),
    )
    .await;

    let counts = f.retention().scan(Timestamp::now()).await.unwrap();

    assert_eq!(counts.images_deleted, 50);
    assert_eq!(f.registry.calls().len(), 50);

    let counts = f.retention().scan(Timestamp::now()).await.unwrap();
    assert_eq!(counts.images_deleted, 5);
    assert_eq!(f.registry.calls().len(), 55);
}

#[tokio::test]
async fn a_refused_delete_is_recorded_once_and_not_retried() {
    // "Registry without delete support": the registry answers the delete of build 2's image with
    // 405; later scans don't send a delete for it again.
    let f = fixture(RETENTION_SECONDS).await;
    let two = build_with(
        f.pool(),
        f.env.project_id,
        2,
        "succeeded",
        Some(days(8)),
        Some("sha256:d2"),
    )
    .await;
    let _three = build_with(
        f.pool(),
        f.env.project_id,
        3,
        "succeeded",
        Some(days(1)),
        Some("sha256:d3"),
    )
    .await;
    f.registry.set_outcome(
        "sha256:d2",
        DeleteOutcome::Refused("405 Method Not Allowed: The operation is unsupported.".into()),
    );

    let counts = f.retention().scan(Timestamp::now()).await.unwrap();

    assert_eq!(counts.images_refused, 1);
    assert_eq!(f.registry.calls().len(), 1);
    let two = f.build(two.id).await;
    assert_eq!(
        two.image_delete_error.as_deref(),
        Some("405 Method Not Allowed: The operation is unsupported.")
    );
    assert!(two.image_deleted_at.is_none());

    let counts = f.retention().scan(Timestamp::now()).await.unwrap();
    assert_eq!(counts, ScanCounts::default());
    assert_eq!(
        f.registry.calls().len(),
        1,
        "a later scan does not send the delete again"
    );
}

#[tokio::test]
async fn the_scan_observes_the_stop_between_builds() {
    let f = fixture(RETENTION_SECONDS).await;
    for number in 1..=3 {
        let digest = format!("sha256:d{number}");
        build_with(
            f.pool(),
            f.env.project_id,
            number,
            "succeeded",
            Some(days(8)),
            Some(digest.as_str()),
        )
        .await;
    }
    let _latest = build_with(
        f.pool(),
        f.env.project_id,
        4,
        "succeeded",
        Some(days(1)),
        Some("sha256:d4"),
    )
    .await;
    let registry = f.registry.clone();
    // The stop turns true once the first image delete was sent.
    let stopping = move || !registry.calls().is_empty();

    let counts = f
        .retention()
        .scan_until(Timestamp::now(), stopping)
        .await
        .unwrap();

    assert_eq!(
        counts.logs_deleted, 3,
        "the log phase ran before any delete"
    );
    assert_eq!(counts.images_deleted, 1);
    assert_eq!(
        f.registry.calls().len(),
        1,
        "no further image once the stop is set"
    );
}

#[tokio::test]
async fn run_scans_while_leader_and_stops_at_the_stop_signal() {
    let f = fixture(RETENTION_SECONDS).await;
    let due = build_with(
        f.pool(),
        f.env.project_id,
        1,
        "succeeded",
        Some(days(8)),
        Some("sha256:d1"),
    )
    .await;
    let _latest = build_with(
        f.pool(),
        f.env.project_id,
        2,
        "succeeded",
        Some(days(1)),
        Some("sha256:d2"),
    )
    .await;
    let (_leader_tx, leader_rx) = watch::channel(true);
    let (stop_tx, stop_rx) = watch::channel(false);
    let retention = f.retention();
    let running = tokio::spawn(async move { retention.run(leader_rx, stop_rx).await });

    // The first tick scans at once; wait for its effect with a deadline. The image delete comes
    // after the log delete, so wait for the image marker, not only the log one.
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        if f.build(due.id).await.image_deleted_at.is_some() {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the first scan did not delete the image"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(f.registry.calls().len(), 1);

    stop_tx.send_replace(true);
    tokio::time::timeout(Duration::from_secs(5), running)
        .await
        .expect("the loop ends at the stop")
        .unwrap();
}
