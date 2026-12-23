//! Build retention (change `image-build-retention`, design D6): the leader's hourly scan deletes
//! the stored log of each due build and its image from the registry, and keeps what a run that
//! has not ended or a kept build still uses.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use df_core::BuildProvider;
use df_core::config::ImageBuildConfig;
use df_db::image_builds::{
    ImageBuild, delete_log, due_builds, image_in_use, record_image_deleted, record_image_refused,
};
use jiff::Timestamp;
use sqlx::PgPool;
use tokio::sync::watch;

use crate::error::OrchestratorError;
use crate::image_builds::registry::{
    DeleteOutcome, ImageRepository, PushCredential, RegistryClient, credential_for_host,
    image_repository,
};
use crate::retention::{LoopEnd, every_period_while_leader};

/// Interval between two scans (D6).
pub const SCAN_INTERVAL: Duration = Duration::from_hours(1);

/// Most image deletes one scan sends (design D5).
pub const MAX_IMAGE_DELETES_PER_SCAN: usize = 50;

/// What one scan did.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ScanCounts {
    /// Stored logs deleted.
    pub logs_deleted: usize,
    /// Images deleted from the registry.
    pub images_deleted: usize,
    /// Image deletes the registry refused.
    pub images_refused: usize,
}

/// The build retention scan of one control plane replica; only the leader runs it.
pub struct BuildRetention {
    pool: PgPool,
    builds: Arc<dyn BuildProvider>,
    registry: Arc<dyn RegistryClient>,
    config: Arc<ImageBuildConfig>,
}

impl BuildRetention {
    pub fn new(
        pool: PgPool,
        builds: Arc<dyn BuildProvider>,
        registry: Arc<dyn RegistryClient>,
        config: Arc<ImageBuildConfig>,
    ) -> Self {
        Self {
            pool,
            builds,
            registry,
            config,
        }
    }

    /// Scans once per hour while `is_leader` is `true`, until `stop` turns `true` (or its sender
    /// is gone) or the leader election has ended. The stop is observed between scans and between
    /// the builds of a scan.
    pub async fn run(&self, is_leader: watch::Receiver<bool>, stop: watch::Receiver<bool>) {
        let stopping = || *stop.borrow();
        let ended = every_period_while_leader(SCAN_INTERVAL, is_leader, stop.clone(), || async {
            if let Err(e) = self.scan_until(Timestamp::now(), stopping).await {
                tracing::error!(error = %e, "build retention scan failed");
            }
        })
        .await;
        if ended == LoopEnd::ElectionEnded {
            tracing::warn!("leader election ended; stopping build retention");
        }
    }

    /// Deletes what is due at `now`, each build in its own transaction; a failed deletion is
    /// logged and the scan goes on.
    pub async fn scan(&self, now: Timestamp) -> Result<ScanCounts, OrchestratorError> {
        self.scan_until(now, || false).await
    }

    /// Like [`Self::scan`], but stops before the next build once `stopping` returns `true`.
    async fn scan_until(
        &self,
        now: Timestamp,
        stopping: impl Fn() -> bool,
    ) -> Result<ScanCounts, OrchestratorError> {
        let mut counts = ScanCounts::default();
        let due = due_builds(&self.pool, now, self.config.retention_seconds).await?;
        self.delete_due_logs(&due, &stopping, &mut counts).await;
        self.delete_due_images(&due, now, &stopping, &mut counts)
            .await;
        Ok(counts)
    }

    /// Step 1 of the scan (D6): delete the stored log of each due build (D2), each in its own
    /// transaction; a failure is logged and the scan goes on with the next build.
    async fn delete_due_logs(
        &self,
        due: &[ImageBuild],
        stopping: &impl Fn() -> bool,
        counts: &mut ScanCounts,
    ) {
        for build in due.iter().filter(|build| build.log_deleted_at.is_none()) {
            if stopping() {
                return;
            }
            match delete_log(&self.pool, build.id).await {
                Ok(true) => {
                    counts.logs_deleted += 1;
                    tracing::info!(
                        project = %build.project_key,
                        number = build.number,
                        "deleted the log of a due build"
                    );
                }
                Ok(false) => {}
                Err(e) => {
                    tracing::error!(
                        error = %e,
                        project = %build.project_key,
                        number = build.number,
                        "failed to delete the log of a due build"
                    );
                }
            }
        }
    }

    /// Steps 2 and 3 of the scan (D6): read the push credentials once (D4) and delete the image of
    /// each due build that recorded a digest and has no recorded delete or refusal yet, at most
    /// [`MAX_IMAGE_DELETES_PER_SCAN`] deletes. A configuration fault skips the remaining images of
    /// that host, an unreachable registry ends the image phase of this scan.
    async fn delete_due_images(
        &self,
        due: &[ImageBuild],
        now: Timestamp,
        stopping: &impl Fn() -> bool,
        counts: &mut ScanCounts,
    ) {
        let candidates: Vec<&ImageBuild> = due
            .iter()
            .filter(|build| {
                build.digest.is_some()
                    && build.image_deleted_at.is_none()
                    && build.image_delete_error.is_none()
            })
            .collect();
        if candidates.is_empty() {
            return;
        }
        let config = match self.builds.push_credentials().await {
            Ok(Some(config)) => config,
            Ok(None) => {
                tracing::error!(
                    secret = %self.config.push_secret,
                    "the push Secret does not exist or has no .dockerconfigjson key; no image is \
                     deleted in this scan"
                );
                return;
            }
            Err(e) => {
                tracing::error!(
                    error = %e,
                    secret = %self.config.push_secret,
                    "failed to read the push Secret; no image is deleted in this scan"
                );
                return;
            }
        };
        let mut phase = ImagePhase {
            counts,
            deletes: 0,
            faulted_hosts: HashSet::new(),
        };
        for build in candidates {
            if stopping() || phase.deletes >= MAX_IMAGE_DELETES_PER_SCAN {
                return;
            }
            let Some(repository) = image_repository_of(build) else {
                continue;
            };
            if phase.faulted_hosts.contains(&repository.host) {
                continue;
            }
            match self
                .delete_one_image(build, &repository, now, &config, &mut phase)
                .await
            {
                ImageStep::Next => {}
                ImageStep::FaultedHost => {
                    phase.faulted_hosts.insert(repository.host.clone());
                }
                ImageStep::Unavailable => return,
            }
        }
    }

    /// One due image (D6 step 3): the in-use check (D3) and the push credential of the host
    /// (D4), the delete (D5) and the record of its outcome. Returns how the image phase goes on.
    async fn delete_one_image(
        &self,
        build: &ImageBuild,
        repository: &ImageRepository,
        now: Timestamp,
        config: &[u8],
        phase: &mut ImagePhase<'_>,
    ) -> ImageStep {
        let Some(digest) = build.digest.as_deref() else {
            return ImageStep::Next;
        };
        let credential = match self
            .credential_for(build, repository, digest, now, config)
            .await
        {
            Ok(credential) => credential,
            Err(step) => return step,
        };
        phase.deletes += 1;
        let outcome = self
            .registry
            .delete_manifest(
                &repository.host,
                &repository.repository,
                digest,
                &credential,
            )
            .await;
        self.record_outcome(build, repository, outcome, phase).await
    }

    /// The in-use check (D3) and the push credential of the host (D4) for one due image. `Err`
    /// says how the image phase goes on without a delete: the image is in use or the check
    /// failed (`Next`), or the host has a configuration fault (`FaultedHost`).
    async fn credential_for(
        &self,
        build: &ImageBuild,
        repository: &ImageRepository,
        digest: &str,
        now: Timestamp,
        config: &[u8],
    ) -> Result<PushCredential, ImageStep> {
        // D3: an image a run that has not ended pins, or a kept build shares, stays. The check
        // compares the repository of the recorded image_ref (with its host) and the digest.
        let reference = format!("{}/{}", repository.host, repository.repository);
        match image_in_use(
            &self.pool,
            build.project_id,
            &reference,
            digest,
            now,
            self.config.retention_seconds,
        )
        .await
        {
            Ok(true) => return Err(ImageStep::Next),
            Ok(false) => {}
            Err(e) => {
                tracing::error!(
                    error = %e,
                    project = %build.project_key,
                    number = build.number,
                    "failed to check whether a due image is still in use"
                );
                return Err(ImageStep::Next);
            }
        }
        // D4: a fault of the credential skips the remaining images of the host.
        match credential_for_host(config, &repository.host) {
            Ok(Some(credential)) => Ok(credential),
            Ok(None) => {
                tracing::error!(
                    secret = %self.config.push_secret,
                    host = %repository.host,
                    project = %build.project_key,
                    number = build.number,
                    "the push Secret has no credential for the registry host; skipping the \
                     remaining images of the host in this scan"
                );
                Err(ImageStep::FaultedHost)
            }
            Err(e) => {
                tracing::error!(
                    error = %e,
                    secret = %self.config.push_secret,
                    host = %repository.host,
                    "the .dockerconfigjson of the push Secret cannot be read; skipping the \
                     remaining images of the host in this scan"
                );
                Err(ImageStep::FaultedHost)
            }
        }
    }

    /// Records the outcome of the delete on the build (D5) and says how the image phase goes on:
    /// `Deleted` and `Refused` are recorded, each in its own transaction, and the scan goes on
    /// with the next image; `ConfigFault` skips the remaining images of the host, `Unavailable`
    /// ends the image phase of this scan. A failed record is logged and the scan goes on.
    async fn record_outcome(
        &self,
        build: &ImageBuild,
        repository: &ImageRepository,
        outcome: DeleteOutcome,
        phase: &mut ImagePhase<'_>,
    ) -> ImageStep {
        match outcome {
            DeleteOutcome::Deleted => {
                match record_image_deleted(&self.pool, build.id).await {
                    Ok(true) => {
                        phase.counts.images_deleted += 1;
                        tracing::info!(
                            project = %build.project_key,
                            number = build.number,
                            host = %repository.host,
                            "deleted the image of a due build"
                        );
                    }
                    Ok(false) => {}
                    Err(e) => {
                        tracing::error!(
                            error = %e,
                            project = %build.project_key,
                            number = build.number,
                            "failed to record the image delete of a due build"
                        );
                    }
                }
                ImageStep::Next
            }
            DeleteOutcome::Refused(error) => {
                match record_image_refused(&self.pool, build.id, &error).await {
                    Ok(true) => {
                        phase.counts.images_refused += 1;
                        tracing::warn!(
                            project = %build.project_key,
                            number = build.number,
                            host = %repository.host,
                            error = %error,
                            "the registry refused the image delete of a due build"
                        );
                    }
                    Ok(false) => {}
                    Err(e) => {
                        tracing::error!(
                            error = %e,
                            project = %build.project_key,
                            number = build.number,
                            "failed to record the refused image delete of a due build"
                        );
                    }
                }
                ImageStep::Next
            }
            DeleteOutcome::ConfigFault(error) => {
                tracing::error!(
                    error = %error,
                    secret = %self.config.push_secret,
                    host = %repository.host,
                    project = %build.project_key,
                    number = build.number,
                    "the image delete of a due build failed on the registry configuration; \
                     skipping the remaining images of the host in this scan"
                );
                ImageStep::FaultedHost
            }
            DeleteOutcome::Unavailable(error) => {
                tracing::error!(
                    error = %error,
                    host = %repository.host,
                    project = %build.project_key,
                    number = build.number,
                    "the registry is not reachable; ending the image phase of this scan"
                );
                ImageStep::Unavailable
            }
        }
    }
}

/// The state of the image phase of one scan (D6 step 3).
struct ImagePhase<'a> {
    counts: &'a mut ScanCounts,
    /// Image deletes sent so far; capped at [`MAX_IMAGE_DELETES_PER_SCAN`].
    deletes: usize,
    /// Hosts with a configuration fault; their remaining images are skipped in this scan (D4).
    faulted_hosts: HashSet<String>,
}

/// How the image phase goes on after one build (D6 step 3).
enum ImageStep {
    /// With the next image.
    Next,
    /// The host has a configuration fault: skip its remaining images in this scan.
    FaultedHost,
    /// The registry is unreachable: end the image phase of this scan.
    Unavailable,
}

/// The registry host and repository of a build's recorded `image_ref` (D4). A due build with a
/// digest always has one; a missing or hostless reference is logged and skipped.
fn image_repository_of(build: &ImageBuild) -> Option<ImageRepository> {
    let repository = build.image_ref.as_deref().and_then(image_repository);
    if repository.is_none() {
        tracing::error!(
            project = %build.project_key,
            number = build.number,
            image_ref = build.image_ref.as_deref().unwrap_or("<unset>"),
            "the image reference of a due build names no registry host; its image is not deleted"
        );
    }
    repository
}

#[cfg(test)]
mod tests;
