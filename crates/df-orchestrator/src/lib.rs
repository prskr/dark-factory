//! Control plane orchestration: run scheduling and teardown, run context loading, the pull
//! request lifecycle, forge webhook application and task volume retention.
//!
//! Nothing here knows the agent protocol; the agent port (`df-agent-channel`) builds on it.
//! Every decision is derived from the database, so any replica can schedule, provision and tear
//! down runs and apply webhooks. Task volume retention and the pull request outbox handlers
//! (`pr::sync`, `pr::mark_draft`) run only on the elected leader.

#![cfg_attr(
    test,
    expect(
        clippy::disallowed_methods,
        reason = "test fixtures read and seed the database directly (AGENTS.md, \"Database access\")"
    )
)]

use std::sync::Arc;

use df_core::config::{
    ImageBuildConfig, RunsConfig, SchedulingConfig, TaskRetentionConfig, VolumesConfig,
};
use df_core::{DefaultSecretStore, ForgeClient, InstanceConfig, SandboxProvider};
use df_db::Notifier;
use df_db::lifecycle_events::EventSinks;
use sqlx::PgPool;

pub mod base_branch;
pub mod build_retention;
pub mod error;
pub mod image_builds;
pub mod issues;
pub mod oauth;
pub mod outbound;
pub mod pr;
mod repo_files;
pub mod retention;
pub mod run_context;
pub mod run_image;
pub mod runs;
pub mod scheduler;
mod sidecar_files;
pub mod storage_metrics;
pub mod task_retention;
pub mod webhooks;

#[cfg(feature = "test-util")]
pub mod testing;

#[cfg(test)]
mod lifecycle_event_tests;

pub use build_retention::BuildRetention;
pub use error::OrchestratorError;
pub use retention::Retention;
pub use scheduler::Scheduler;
pub use storage_metrics::StorageMetrics;
pub use task_retention::TaskRetention;

/// The sections of the instance configuration the orchestration reads.
#[derive(Debug, Clone)]
pub struct OrchestratorConfig {
    pub runs: RunsConfig,
    pub volumes: VolumesConfig,
    /// The instance retention period; the leader keeps `instance_retention` in step with it.
    pub task_retention: TaskRetentionConfig,
    /// Receivers of lifecycle events; off by default.
    pub events: EventSinks,
    /// The scheduler's tick and the resume backoff.
    pub scheduling: SchedulingConfig,
    /// Image builds: the retention scan of the leader reads `retentionSeconds` and `pushSecret`.
    pub image_build: ImageBuildConfig,
    /// Size limit of the `/data` volume of a read-only workspace (`sandbox.readOnlyDataSizeLimit`).
    pub read_only_data_size_limit: String,
    /// The project image sources the instance offers.
    pub image_sources: df_core::ImageSources,
}

impl Default for OrchestratorConfig {
    fn default() -> Self {
        Self {
            runs: RunsConfig::default(),
            volumes: VolumesConfig::default(),
            task_retention: TaskRetentionConfig::default(),
            events: EventSinks::default(),
            scheduling: SchedulingConfig::default(),
            image_build: ImageBuildConfig::default(),
            // The instance configuration has no default for it (the chart owns it): this one is
            // for tests and programmatic use.
            read_only_data_size_limit: "10Gi".to_owned(),
            image_sources: df_core::ImageSources::default(),
        }
    }
}

impl From<&InstanceConfig> for OrchestratorConfig {
    fn from(cfg: &InstanceConfig) -> Self {
        Self {
            runs: cfg.runs.clone(),
            volumes: cfg.volumes.clone(),
            task_retention: cfg.task_retention,
            events: EventSinks::new(&cfg.lifecycle_events),
            scheduling: cfg.scheduling,
            image_build: cfg.image_build.clone(),
            read_only_data_size_limit: cfg.sandbox.provisioning.read_only_data_size_limit.clone(),
            image_sources: cfg.image_sources(),
        }
    }
}

/// Everything the scheduler, retention and the run end of one replica share.
#[derive(Clone)]
pub struct OrchestratorContext {
    pub pool: PgPool,
    pub notifier: Arc<Notifier>,
    pub provider: Arc<dyn SandboxProvider>,
    pub forge: Arc<dyn ForgeClient>,
    /// The default secret store: persona signing keys, read uncached.
    pub secrets: DefaultSecretStore,
    pub config: Arc<OrchestratorConfig>,
}
