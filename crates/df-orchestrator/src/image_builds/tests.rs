//! Tests of the build lifecycle against PostgreSQL, the fake forge and the fake build provider
//! (`specs/image-builds`).

use std::sync::Arc;
use std::time::Duration;

use df_core::BuildProvider as _;
use df_core::config::{BuildContainerConfig, ImageBuildConfig};
use df_core::testing::{BuildCall, FakeBuildProvider};
use df_core::{
    BuildContainer, BuildPodEvent, BuildPodOutcome, ImageBuildId, ImageBuildState, Principal,
    UserId,
};
use df_db::catalog::Actor;
use df_db::image_builds::{
    ImageBuild, LogChunk, append_log, cancel_build, get_build, list_log, start_build,
};
use sqlx::PgPool;
use tokio::task::JoinSet;

use super::BuildManager;
use crate::testing::Env;

const COMMIT: &str = "9e3d1aa0123456789abcdef0123456789abcdef0";

fn config(max_concurrent: Option<u32>) -> ImageBuildConfig {
    ImageBuildConfig {
        namespace: "df-builds".into(),
        registry_prefix: "registry.example.org/df".into(),
        push_secret: "df-push".into(),
        builder: BuildContainerConfig {
            image: "builder:1".into(),
            ..BuildContainerConfig::default()
        },
        pusher: BuildContainerConfig {
            image: "pusher:1".into(),
            ..BuildContainerConfig::default()
        },
        max_concurrent,
        ..ImageBuildConfig::default()
    }
}

struct Fixture {
    env: Env,
    provider: FakeBuildProvider,
    manager: BuildManager,
}

async fn fixture_with(config: ImageBuildConfig) -> Fixture {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    sqlx::query("UPDATE projects SET image_source = 'build'")
        .execute(&pool)
        .await
        .unwrap();
    env.forge.set_repo_branch(&env.project_id, "main", COMMIT);
    env.forge.add_repo_file(
        &env.project_id,
        COMMIT,
        ".dark-factory/Containerfile",
        b"FROM x\n",
    );
    let provider = FakeBuildProvider::new();
    let manager = BuildManager::new(
        pool,
        Arc::new(env.forge.clone()),
        Arc::new(provider.clone()),
        env.ctx.notifier.clone(),
        Arc::new(config),
        Duration::from_secs(5),
    );
    Fixture {
        env,
        provider,
        manager,
    }
}

async fn fixture() -> Fixture {
    fixture_with(config(None)).await
}

impl Fixture {
    fn pool(&self) -> &PgPool {
        &self.env.ctx.pool
    }

    async fn start(&self) -> ImageBuild {
        let principal = Principal::human(UserId::new(), "Jane Doe");
        let actor = Actor {
            principal: &principal,
            roles: &[],
        };
        start_build(self.pool(), actor, self.env.project_id)
            .await
            .unwrap()
    }

    /// One pass, with the work it spawns done.
    async fn pass(&self) {
        let mut background = JoinSet::new();
        self.manager.pass(&mut background).await.unwrap();
        while background.join_next().await.is_some() {}
    }

    async fn state(&self, id: ImageBuildId) -> ImageBuildState {
        get_build(self.pool(), id).await.unwrap().unwrap().state
    }

    async fn build(&self, id: ImageBuildId) -> ImageBuild {
        get_build(self.pool(), id).await.unwrap().unwrap()
    }

    async fn log_text(&self, id: ImageBuildId) -> String {
        let chunks: Vec<LogChunk> = list_log(self.pool(), id, 0, 100_000).await.unwrap();
        chunks.iter().map(|c| c.text.as_str()).collect()
    }

    async fn end_pod(&self, id: ImageBuildId, outcome: BuildPodOutcome) {
        self.manager
            .handle_pod_event(&BuildPodEvent {
                build_id: id,
                outcome,
            })
            .await
            .unwrap();
    }

    fn created(&self) -> Vec<df_core::BuildPodSpec> {
        self.provider
            .calls()
            .into_iter()
            .filter_map(|call| match call {
                BuildCall::Create(spec) => Some(spec),
                BuildCall::Delete(_) => None,
            })
            .collect()
    }
}

fn digest() -> String {
    format!("sha256:{}", "9f".repeat(32))
}

#[tokio::test]
async fn a_queued_build_is_prepared_and_gets_its_pod_with_the_context_and_the_image_tag() {
    let f = fixture().await;
    let build = f.start().await;

    f.pass().await;

    let stored = f.build(build.id).await;
    assert_eq!(stored.state, ImageBuildState::Running);
    assert_eq!(stored.commit_sha.as_deref(), Some(COMMIT));
    assert_eq!(stored.base_branch.as_deref(), Some("main"));
    let hash = stored.context_hash.clone().unwrap();
    let created = f.created();
    assert_eq!(created.len(), 1);
    assert_eq!(
        created[0].image_ref,
        format!("registry.example.org/df/df:{hash}-1")
    );
    assert_eq!(
        stored.image_ref.as_deref(),
        Some(created[0].image_ref.as_str())
    );
    assert_eq!(created[0].files[0].path, "Containerfile");
}

#[tokio::test]
async fn a_pod_that_ends_with_a_digest_succeeds_the_build_and_the_follower_stores_the_log_and_deletes_the_pod()
 {
    let f = fixture().await;
    let build = f.start().await;
    f.pass().await;
    f.provider.set_logs(
        build.id,
        BuildContainer::Builder,
        &["INFO[0001] RUN make\n", "done\n"],
    );
    f.provider
        .set_logs(build.id, BuildContainer::Pusher, &["pushed\n"]);

    f.end_pod(build.id, BuildPodOutcome::Succeeded { digest: digest() })
        .await;
    f.pass().await;

    let stored = f.build(build.id).await;
    assert_eq!(stored.state, ImageBuildState::Succeeded);
    assert_eq!(stored.digest, Some(digest()));
    assert!(stored.digest_reference().unwrap().ends_with(&digest()));
    assert_eq!(
        f.log_text(build.id).await,
        "INFO[0001] RUN make\ndone\npushed\n"
    );
    let chunks = list_log(f.pool(), build.id, 0, 10).await.unwrap();
    assert_eq!(
        chunks.iter().map(|c| c.container).collect::<Vec<_>>(),
        [BuildContainer::Builder, BuildContainer::Pusher]
    );
    // The pod is deleted only after both logs were read.
    assert!(f.provider.existing_pods().is_empty());
}

#[tokio::test]
async fn a_failed_builder_fails_the_build_and_the_pusher_log_stays_empty() {
    let f = fixture().await;
    let build = f.start().await;
    f.pass().await;
    f.provider
        .set_logs(build.id, BuildContainer::Builder, &["error: step failed\n"]);

    f.end_pod(
        build.id,
        BuildPodOutcome::Failed {
            reason: "The builder failed with exit code 1.".into(),
        },
    )
    .await;
    f.pass().await;

    let stored = f.build(build.id).await;
    assert_eq!(stored.state, ImageBuildState::Failed);
    assert_eq!(
        stored.failure_reason.as_deref(),
        Some("The builder failed with exit code 1.")
    );
    assert_eq!(f.log_text(build.id).await, "error: step failed\n");
    assert!(f.provider.existing_pods().is_empty());
}

#[tokio::test]
async fn the_reasons_of_a_missing_digest_the_deadline_and_a_missing_push_secret_are_kept() {
    for reason in [
        "The pusher reported no valid digest.",
        "deadline exceeded",
        "The push Secret df-push cannot be mounted: secret \"df-push\" not found",
    ] {
        let f = fixture().await;
        let build = f.start().await;
        f.pass().await;

        f.end_pod(
            build.id,
            BuildPodOutcome::Failed {
                reason: reason.into(),
            },
        )
        .await;

        let stored = f.build(build.id).await;
        assert_eq!(
            (stored.state, stored.failure_reason.as_deref()),
            (ImageBuildState::Failed, Some(reason))
        );
    }
}

#[tokio::test]
async fn a_build_that_cannot_prepare_fails_without_a_pod() {
    let f = fixture().await;
    f.env
        .forge
        .set_repo_branch(&f.env.project_id, "main", "ffff000");
    let build = f.start().await;

    f.pass().await;

    let stored = f.build(build.id).await;
    assert_eq!(stored.state, ImageBuildState::Failed);
    assert_eq!(
        stored.failure_reason.as_deref(),
        Some(".dark-factory/Containerfile is missing at commit ffff000.")
    );
    assert_eq!(stored.context_hash, None);
    assert!(f.created().is_empty());
}

#[tokio::test]
async fn a_pod_that_cannot_be_created_fails_the_build() {
    let f = fixture().await;
    f.provider
        .push_create_result(Err(df_core::ProviderError::Backend("boom".into())));
    let build = f.start().await;

    f.pass().await;

    let stored = f.build(build.id).await;
    assert_eq!(stored.state, ImageBuildState::Failed);
    assert!(stored.failure_reason.unwrap().contains("boom"));
}

#[tokio::test]
async fn cancelling_a_running_build_deletes_its_pod_and_a_late_pod_event_changes_nothing() {
    let f = fixture().await;
    let build = f.start().await;
    f.pass().await;
    let principal = Principal::human(UserId::new(), "Jane Doe");

    cancel_build(
        f.pool(),
        Actor {
            principal: &principal,
            roles: &[],
        },
        build.id,
    )
    .await
    .unwrap();
    f.pass().await;
    f.end_pod(build.id, BuildPodOutcome::Succeeded { digest: digest() })
        .await;

    assert_eq!(f.state(build.id).await, ImageBuildState::Cancelled);
    assert!(f.provider.calls().contains(&BuildCall::Delete(build.id)));
    assert!(f.provider.existing_pods().is_empty());
}

#[tokio::test]
async fn a_build_cancelled_while_preparing_creates_no_pod() {
    let f = fixture().await;
    let first = f.start().await;
    df_db::image_builds::dispatch_queued(f.pool(), None)
        .await
        .unwrap();
    // A newer build cancels the first one before its worker reaches the pod.
    f.start().await;

    f.manager
        .prepare_and_start(f.build(first.id).await)
        .await
        .unwrap();

    assert_eq!(f.state(first.id).await, ImageBuildState::Cancelled);
    assert!(f.created().is_empty());
}

#[tokio::test]
async fn a_pod_created_after_the_cancel_is_deleted_by_the_next_pass() {
    let f = fixture().await;
    let build = f.start().await;
    let principal = Principal::human(UserId::new(), "Jane Doe");
    cancel_build(
        f.pool(),
        Actor {
            principal: &principal,
            roles: &[],
        },
        build.id,
    )
    .await
    .unwrap();
    // The worker created the pod and stopped before it checked the build again.
    f.provider.add_pod(build.id);

    f.pass().await;

    assert!(f.provider.existing_pods().is_empty());
    assert!(f.provider.calls().contains(&BuildCall::Delete(build.id)));
}

#[tokio::test]
async fn the_pod_of_a_running_build_stays_until_the_build_is_over() {
    let f = fixture().await;
    let build = f.start().await;
    f.pass().await;
    // Both containers ended, the watcher has not reported the end yet.
    f.pass().await;
    assert!(
        !f.provider.calls().contains(&BuildCall::Delete(build.id)),
        "a deleted pod ends the build as failed"
    );

    f.end_pod(build.id, BuildPodOutcome::Succeeded { digest: digest() })
        .await;
    f.pass().await;

    assert_eq!(f.state(build.id).await, ImageBuildState::Succeeded);
    assert!(f.provider.calls().contains(&BuildCall::Delete(build.id)));
}

#[tokio::test]
async fn a_pod_without_a_build_row_is_deleted() {
    let f = fixture().await;
    let stray = ImageBuildId::new();
    f.provider.add_pod(stray);

    f.pass().await;

    assert!(f.provider.existing_pods().is_empty());
}

#[tokio::test]
async fn a_preparing_build_without_a_sign_of_life_fails() {
    let f = fixture().await;
    let build = f.start().await;
    df_db::image_builds::dispatch_queued(f.pool(), None)
        .await
        .unwrap();
    sqlx::query("UPDATE image_builds SET heartbeat_at = now() - interval '5 minutes'")
        .execute(f.pool())
        .await
        .unwrap();

    f.pass().await;

    let stored = f.build(build.id).await;
    assert_eq!(stored.state, ImageBuildState::Failed);
    assert_eq!(
        stored.failure_reason.as_deref(),
        Some("The control plane stopped preparing the build.")
    );
    assert!(f.created().is_empty());
}

#[tokio::test]
async fn a_running_build_whose_pod_is_gone_fails_after_its_grace_period() {
    let f = fixture().await;
    let build = f.start().await;
    f.pass().await;
    f.provider.delete(build.id).await.unwrap();
    f.pass().await;
    assert_eq!(
        f.state(build.id).await,
        ImageBuildState::Running,
        "a pod is created right after the state change: wait for the grace period"
    );

    sqlx::query("UPDATE image_builds SET heartbeat_at = now() - interval '5 minutes'")
        .execute(f.pool())
        .await
        .unwrap();
    f.pass().await;

    let stored = f.build(build.id).await;
    assert_eq!(stored.state, ImageBuildState::Failed);
    assert_eq!(
        stored.failure_reason.as_deref(),
        Some("The build pod no longer exists.")
    );
}

#[tokio::test]
async fn a_newer_build_replaces_the_running_build_and_its_pod() {
    let f = fixture().await;
    let first = f.start().await;
    f.pass().await;
    let second = f.start().await;

    f.pass().await;

    assert_eq!(f.state(first.id).await, ImageBuildState::Cancelled);
    assert_eq!(f.state(second.id).await, ImageBuildState::Running);
    assert_eq!(f.provider.existing_pods(), [second.id]);
}

#[tokio::test]
async fn the_instance_limit_keeps_a_build_of_another_project_queued() {
    let f = fixture_with(config(Some(1))).await;
    let other = uuid::Uuid::now_v7();
    sqlx::query(
        "INSERT INTO projects (id, key, name, repo_url, image_source) \
         VALUES ($1, 'HL', 'HL', 'https://git.example.org/o/hl.git', 'build')",
    )
    .bind(other)
    .execute(f.pool())
    .await
    .unwrap();
    let principal = Principal::human(UserId::new(), "Jane Doe");
    let actor = Actor {
        principal: &principal,
        roles: &[],
    };
    let first = f.start().await;
    let second = start_build(f.pool(), actor, other.into()).await.unwrap();

    f.pass().await;

    assert_eq!(f.state(first.id).await, ImageBuildState::Running);
    assert_eq!(f.state(second.id).await, ImageBuildState::Queued);
}

#[tokio::test]
async fn a_log_of_15_mib_keeps_the_last_10_mib_and_counts_the_dropped_part() {
    let f = fixture().await;
    let build = f.start().await;
    f.pass().await;
    let line = format!("{}\n", "x".repeat(1023));
    let lines: Vec<String> = (0..15 * 1024).map(|_| line.clone()).collect();
    let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
    f.provider
        .set_logs(build.id, BuildContainer::Builder, &refs);
    f.end_pod(build.id, BuildPodOutcome::Succeeded { digest: digest() })
        .await;

    f.pass().await;

    let stored = f.build(build.id).await;
    assert_eq!(stored.log_dropped_bytes, 5 * 1024 * 1024);
    assert_eq!(
        f.log_text(build.id).await.len(),
        10 * 1024 * 1024,
        "the last 10 MiB stay"
    );
}

#[tokio::test]
async fn a_follower_that_takes_over_replaces_the_chunks_another_one_stored() {
    let f = fixture().await;
    let build = f.start().await;
    f.pass().await;
    // The follower of a replica that is gone stored a partial log.
    append_log(f.pool(), build.id, BuildContainer::Builder, "old line 1\n")
        .await
        .unwrap();
    f.provider.set_logs(
        build.id,
        BuildContainer::Builder,
        &["new line 1\n", "new line 2\n"],
    );
    f.end_pod(build.id, BuildPodOutcome::Succeeded { digest: digest() })
        .await;

    f.pass().await;

    assert_eq!(f.log_text(build.id).await, "new line 1\nnew line 2\n");
}

#[tokio::test]
async fn a_follower_waits_while_another_replica_holds_the_build() {
    let f = fixture().await;
    let build = f.start().await;
    f.pass().await;
    let _held = df_db::image_builds::try_follow(f.pool(), build.id)
        .await
        .unwrap()
        .unwrap();
    f.provider
        .set_logs(build.id, BuildContainer::Builder, &["line\n"]);

    f.pass().await;

    assert_eq!(f.log_text(build.id).await, "");
    assert_eq!(f.provider.existing_pods(), [build.id]);
}
