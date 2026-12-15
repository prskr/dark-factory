//! The build manager of one replica (design D2): dispatches queued builds, prepares their context,
//! creates the pods, finishes builds when their pods end, sweeps what a cancel or a dead worker
//! left behind and follows the logs.
//!
//! Every decision is derived from the database and the cluster, so any replica can run it; the
//! conditional updates of `df_db::image_builds` keep replicas that race from overwriting each
//! other.

use std::collections::HashSet;
use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use df_core::config::ImageBuildConfig;
use df_core::{
    BuildPodEvent, BuildPodOutcome, BuildPodSpec, BuildProvider, ForgeClient, ImageBuildId,
    ImageBuildState, ProviderError,
};
use df_db::Notification;
use df_db::Notifier;
use df_db::image_builds::{
    BuildOutcome, ImageBuild, active_builds, dispatch_queued, fail_stale_preparing, finish_build,
    get_build, heartbeat, mark_running, record_commit, record_context,
};
use futures::StreamExt as _;
use jiff::{SignedDuration, Timestamp};
use sqlx::PgPool;
use tokio::sync::broadcast::error::RecvError;
use tokio::task::JoinSet;

use super::follow::follow_build;
use super::prepare::{Heartbeat, image_ref, prepare_context};
use crate::error::OrchestratorError;

/// A `preparing` build whose worker shows no sign of life for this long has lost its worker: a
/// single forge call takes at most 30 s plus retries.
const STALE_AFTER: SignedDuration = SignedDuration::from_mins(2);

/// What a replica needs to run builds.
#[derive(Clone)]
pub struct BuildManager {
    pool: PgPool,
    forge: Arc<dyn ForgeClient>,
    provider: Arc<dyn BuildProvider>,
    notifier: Arc<Notifier>,
    config: Arc<ImageBuildConfig>,
    tick: Duration,
    /// The builds whose logs this replica follows.
    following: Arc<Mutex<HashSet<ImageBuildId>>>,
}

struct DbHeartbeat {
    pool: PgPool,
    build: ImageBuildId,
}

#[async_trait]
impl Heartbeat for DbHeartbeat {
    async fn beat(&self) {
        if let Err(error) = heartbeat(&self.pool, self.build).await {
            tracing::warn!(%error, build = %self.build, "recording the heartbeat of a build failed");
        }
    }
}

impl BuildManager {
    pub fn new(
        pool: PgPool,
        forge: Arc<dyn ForgeClient>,
        provider: Arc<dyn BuildProvider>,
        notifier: Arc<Notifier>,
        config: Arc<ImageBuildConfig>,
        tick: Duration,
    ) -> Self {
        Self {
            pool,
            forge,
            provider,
            notifier,
            config,
            tick,
            following: Arc::default(),
        }
    }

    /// Runs until `shutdown` resolves: a pass on every tick and whenever a build changes, and the
    /// end of every build pod.
    pub async fn run(&self, shutdown: impl Future<Output = ()>) {
        let mut notifications = self.notifier.subscribe();
        let mut pod_events = self.provider.events();
        let mut interval = tokio::time::interval(self.tick);
        let mut background = JoinSet::new();
        tokio::pin!(shutdown);
        loop {
            tokio::select! {
                () = &mut shutdown => break,
                _ = interval.tick() => self.pass_logged(&mut background).await,
                note = notifications.recv() => match note {
                    Ok(Notification::ImageBuildChanged { .. } | Notification::Reconnected)
                        | Err(RecvError::Lagged(_)) => self.pass_logged(&mut background).await,
                    Ok(_) => {}
                    Err(RecvError::Closed) => break,
                },
                event = pod_events.next() => match event {
                    Some(event) => self.handle_pod_event_logged(&event).await,
                    None => pod_events = futures::stream::pending().boxed(),
                },
                Some(_) = background.join_next() => {}
            }
        }
        background.abort_all();
    }

    async fn pass_logged(&self, background: &mut JoinSet<()>) {
        if let Err(error) = self.pass(background).await {
            tracing::error!(%error, "image build pass failed");
        }
    }

    async fn handle_pod_event_logged(&self, event: &BuildPodEvent) {
        if let Err(error) = self.handle_pod_event(event).await {
            tracing::error!(%error, build = %event.build_id, "finishing an image build failed");
        }
    }

    /// One pass: fails builds whose worker is gone, dispatches queued builds, deletes pods of
    /// builds that are cancelled, and starts the log followers that are missing. Spawns the
    /// preparation of each dispatched build and the followers into `background`.
    pub async fn pass(&self, background: &mut JoinSet<()>) -> Result<(), OrchestratorError> {
        let before = Timestamp::now()
            .checked_sub(STALE_AFTER)
            .map_err(|e| OrchestratorError::InvalidData(e.to_string()))?;
        fail_stale_preparing(&self.pool, before).await?;
        for build in dispatch_queued(&self.pool, self.config.max_concurrent).await? {
            let manager = self.clone();
            background.spawn(async move { manager.prepare_logged(build).await });
        }
        self.sweep(before).await?;
        self.start_followers(background).await
    }

    async fn prepare_logged(&self, build: ImageBuild) {
        let id = build.id;
        if let Err(error) = self.prepare_and_start(build).await {
            tracing::error!(%error, build = %id, "starting an image build failed");
            let reason = format!("Starting the build failed: {error}");
            finish_build(&self.pool, id, &BuildOutcome::Failed { reason })
                .await
                .ok(); // The sweep ends a build whose worker stopped.
        }
    }

    /// Reads the context of a `preparing` build, then creates its pod. The build moves to
    /// `running` first, conditionally, so a build cancelled meanwhile creates no pod; a pod
    /// created for a build that was cancelled in between is deleted again.
    pub async fn prepare_and_start(&self, build: ImageBuild) -> Result<(), OrchestratorError> {
        let Some(project) =
            df_db::catalog::get_project(&self.pool, build.project_id.as_uuid()).await?
        else {
            return Ok(());
        };
        let beat = DbHeartbeat {
            pool: self.pool.clone(),
            build: build.id,
        };
        let context = match prepare_context(
            &*self.forge,
            build.project_id,
            &project.base_branch,
            &beat,
        )
        .await
        {
            Ok(context) => context,
            Err(failure) => {
                if let Some(commit) = &failure.commit {
                    record_commit(&self.pool, build.id, commit, &project.base_branch).await?;
                }
                finish_build(
                    &self.pool,
                    build.id,
                    &BuildOutcome::Failed {
                        reason: failure.reason,
                    },
                )
                .await?;
                return Ok(());
            }
        };
        let image_ref = image_ref(
            &self.config.registry_prefix,
            &project.key,
            &context.context_hash,
            build.number,
        );
        record_commit(&self.pool, build.id, &context.commit, &project.base_branch).await?;
        record_context(&self.pool, build.id, &context.context_hash, &image_ref).await?;
        if !mark_running(&self.pool, build.id).await? {
            return Ok(());
        }
        let spec = BuildPodSpec {
            build_id: build.id,
            project_key: project.key,
            number: build.number,
            image_ref,
            files: context.files,
        };
        if let Err(error) = self.provider.create(&spec).await {
            let reason = match &error {
                ProviderError::InvalidSpec(message) => {
                    format!("The build pod cannot be created: {message}")
                }
                other => format!("Creating the build pod failed: {other}"),
            };
            finish_build(&self.pool, build.id, &BuildOutcome::Failed { reason }).await?;
            return Ok(());
        }
        let still_running = get_build(&self.pool, build.id)
            .await?
            .is_some_and(|b| b.state == ImageBuildState::Running);
        if !still_running {
            self.provider.delete(build.id).await?;
        }
        Ok(())
    }

    /// Applies the end of a build pod: the build succeeds or fails, unless it is over already.
    pub async fn handle_pod_event(&self, event: &BuildPodEvent) -> Result<(), OrchestratorError> {
        let outcome = match &event.outcome {
            BuildPodOutcome::Succeeded { digest } => BuildOutcome::Succeeded {
                digest: digest.clone(),
            },
            BuildPodOutcome::Failed { reason } => BuildOutcome::Failed {
                reason: reason.clone(),
            },
        };
        finish_build(&self.pool, event.build_id, &outcome).await?;
        Ok(())
    }

    /// Deletes the pods of builds that are cancelled or unknown, and fails `running` builds whose
    /// pod is gone (`before`: their last sign of life must be older, a pod is created right after
    /// the state change).
    async fn sweep(&self, before: Timestamp) -> Result<(), OrchestratorError> {
        let pods = self.provider.pods().await?;
        for id in &pods {
            let state = get_build(&self.pool, *id).await?.map(|b| b.state);
            if matches!(state, None | Some(ImageBuildState::Cancelled)) {
                self.provider.delete(*id).await?;
            }
        }
        for build in active_builds(&self.pool).await? {
            let gone = build.state == ImageBuildState::Running
                && !pods.contains(&build.id)
                && build.heartbeat_at.is_some_and(|beat| beat < before);
            if gone {
                finish_build(
                    &self.pool,
                    build.id,
                    &BuildOutcome::Failed {
                        reason: "The build pod no longer exists.".to_owned(),
                    },
                )
                .await?;
            }
        }
        Ok(())
    }

    /// Starts a follower for every build that has a pod and none on this replica: a running
    /// build, or one that ended and whose pod was not deleted yet.
    async fn start_followers(&self, background: &mut JoinSet<()>) -> Result<(), OrchestratorError> {
        for id in self.provider.pods().await? {
            let Some(build) = get_build(&self.pool, id).await? else {
                continue;
            };
            if matches!(
                build.state,
                ImageBuildState::Queued | ImageBuildState::Preparing | ImageBuildState::Cancelled
            ) {
                continue;
            }
            let inserted = self
                .following
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(id);
            if !inserted {
                continue;
            }
            let manager = self.clone();
            background.spawn(async move {
                if let Err(error) =
                    follow_build(&manager.pool, &*manager.provider, id).await
                {
                    tracing::warn!(%error, build = %id, "following the log of an image build failed");
                }
                manager
                    .following
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .remove(&id);
            });
        }
        Ok(())
    }
}
