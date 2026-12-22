//! The export of one task or chat as a zip archive (change `task-retention`, design D11,
//! spec `task-export`): the endpoint, the streamed archive and the readable conversation.

mod archive;
mod conversation;

use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Extension, Router};
use df_db::task_export::{LeaseOutcome, admit_export, record_outcome, renew_lease};
use futures::FutureExt;
use jiff::Timestamp;
use std::panic::AssertUnwindSafe;
use tokio::sync::{Semaphore, mpsc};
use uuid::Uuid;

use crate::WebState;
use crate::auth::CurrentUser;
use crate::task_pages::Section;

/// The concurrent exports of one replica (design D11): more answer `429`.
pub(crate) const MAX_CONCURRENT_EXPORTS: usize = 2;

/// How often the handler renews the export lease (design D11: the lease lives
/// [`df_db::task_export::LEASE_TTL`], five minutes).
pub(crate) const RENEW_EVERY: std::time::Duration = std::time::Duration::from_secs(60);

/// A download that makes no progress (the client accepts no bytes) for this long is aborted
/// like a failed renewal, so a stalled client holds neither an export slot nor the purge
/// (design D11).
pub(crate) const STALL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(600);

/// The timing of an export (design D11); the tests shorten it and steer a running export
/// through the hooks.
#[derive(Debug, Clone)]
pub struct ExportTiming {
    /// How often the handler renews the export lease.
    pub renew_every: std::time::Duration,
    /// How long a download may make no progress before it is aborted.
    pub stall_timeout: std::time::Duration,
    /// Test seams that observe and steer a running export; empty in production (the default).
    pub(crate) hooks: ExportHooks,
}

/// Test seams of an export (design D11): the tests of `task_export` observe and steer a running
/// export through them. Production leaves every hook empty ([`ExportTiming::default`]).
#[derive(Debug, Clone, Default)]
pub(crate) struct ExportHooks {
    /// Notified when a lease renewal is refused or fails, before the abort is queued, so a test
    /// waits for the refusal instead of sleeping.
    pub renewal_failed: Option<std::sync::Arc<tokio::sync::Notify>>,
    /// Holds the producer after its first transcript page, so a test reads the first bytes of
    /// the body while the producer has read no page past the first.
    pub first_page_hold: Option<std::sync::Arc<FirstPageHold>>,
    /// Held by the writer before every send until the test opens it (`true`), so a test holds
    /// the writer with no send in flight — and no stall timer running — for as long as it wants.
    pub send_gate: Option<tokio::sync::watch::Receiver<bool>>,
}

/// The hold of [`ExportHooks::first_page_hold`]: the producer signals that it reached the hold
/// after its first transcript page is read and waits there until the test releases it.
#[derive(Debug)]
pub(crate) struct FirstPageHold {
    reached: tokio::sync::Notify,
    release: tokio::sync::Notify,
}

impl FirstPageHold {
    /// A hold that no producer has reached yet and that is not released.
    #[cfg(test)]
    pub(crate) fn new() -> Self {
        Self {
            reached: tokio::sync::Notify::new(),
            release: tokio::sync::Notify::new(),
        }
    }

    /// The producer: signals that it reached the hold, then waits for the release.
    pub(crate) async fn wait(&self) {
        self.reached.notify_one();
        self.release.notified().await;
    }

    /// The test: waits until the producer is held.
    #[cfg(test)]
    pub(crate) async fn reached(&self) {
        self.reached.notified().await;
    }

    /// The test: lets the producer continue.
    #[cfg(test)]
    pub(crate) fn release(&self) {
        self.release.notify_one();
    }
}

impl Default for ExportTiming {
    fn default() -> Self {
        Self {
            renew_every: RENEW_EVERY,
            stall_timeout: STALL_TIMEOUT,
            hooks: ExportHooks::default(),
        }
    }
}

#[cfg(test)]
mod tests;

pub(crate) fn routes() -> Router<WebState> {
    Router::new()
        .route("/tasks/{key}/export", get(export))
        .route("/chats/{key}/export", get(export))
}

/// `GET /tasks/{key}/export` and `GET /chats/{key}/export`: the task or chat as one zip
/// archive, streamed while it is built (design D11). Board members only (the auth middleware);
/// a deleted task answers `410 Gone`; more than [`MAX_CONCURRENT_EXPORTS`] exports of this
/// replica answer `429`. The admission runs before the first byte; the export lease holds the
/// purge off until the download ends. A download that makes no progress for
/// [`STALL_TIMEOUT`] is aborted like a failed renewal.
async fn export(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    section: Section,
    Path(key): Path<String>,
) -> Response {
    let task = match crate::task_pages::task_by_key(&state, section, &key).await {
        Ok(task) => task,
        Err(response) => return *response,
    };
    let Ok(permit) = state.export_permits.clone().try_acquire_owned() else {
        return crate::auth::error_page(
            StatusCode::TOO_MANY_REQUESTS,
            "Too many exports",
            "This replica already streams the maximum number of exports. Try again shortly.",
        );
    };
    let task_key: df_core::TaskKey = match task.key.parse() {
        Ok(key) => key,
        Err(error) => return crate::responses::internal_error(&error),
    };
    let now = Timestamp::now();
    let admission = match admit_export(&state.pool, &task_key, &user.principal(), now).await {
        Ok(admission) => admission,
        Err(df_db::DbError::TaskDeleted(_)) => {
            return crate::responses::gone(section.what());
        }
        Err(df_db::DbError::NotFound(_)) => return crate::responses::not_found(section.what()),
        Err(error) => return crate::responses::internal_error(&error),
    };

    let (work_tx, work_rx) = mpsc::channel(archive::WORK_CAPACITY);
    let (body_tx, body_rx) = mpsc::channel(archive::BODY_CAPACITY);
    let stall_timeout = state.export_timing.stall_timeout;
    let send_gate = state.export_timing.hooks.send_gate.clone();
    let writer = tokio::task::spawn_blocking(move || {
        archive::write_archive(work_rx, body_tx, stall_timeout, send_gate)
    });
    let renew = tokio::spawn(renew_loop(
        state.pool.clone(),
        admission.lease_id,
        work_tx.clone(),
        state.export_timing.renew_every,
        state.export_timing.hooks.renewal_failed.clone(),
    ));
    let pool = state.pool.clone();
    let lease_id = admission.lease_id;
    let exported_by = user.display_name.clone();
    let persona = if task.persona_display_name.is_empty() {
        task.persona_handle.clone()
    } else {
        task.persona_display_name.clone()
    };
    let hooks = state.export_timing.hooks.clone();
    let task = state.export_tasks.spawn(async move {
        // The renew loop ends with this task, so a finished export does not keep the lease alive.
        let _renew = AbortOnDrop(renew);
        let produced = archive::produce(
            &pool,
            &admission,
            &exported_by,
            now,
            &persona,
            work_tx,
            &hooks,
        )
        .await;
        let written = writer.await;
        let complete = produced.is_ok() && matches!(written, Ok(Ok(())));
        let outcome = if complete {
            LeaseOutcome::Finished
        } else {
            LeaseOutcome::Failed
        };
        if let Err(error) = record_outcome(&pool, lease_id, outcome, Timestamp::now()).await {
            tracing::warn!(%error, "could not record the export outcome");
        }
        drop(permit);
    });

    let stream = futures::stream::unfold(
        (body_rx, ExportOwner::new(task)),
        |(mut rx, mut owner)| async move {
            let Some(chunk) = rx.recv().await else {
                // The stream ended: the task records the outcome before its owner goes away.
                owner.wait().await;
                return None;
            };
            // The archive broke: let the task record the lease outcome before its owner goes
            // away, so the failed outcome is not lost.
            if chunk.is_err() {
                owner.wait().await;
            }
            Some((chunk, (rx, owner)))
        },
    );
    let mut response = axum::body::Body::from_stream(stream).into_response();
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("application/zip"),
    );
    // The key matches `^[A-Z][A-Z0-9]{1,9}-[1-9][0-9]*$` (chat keys carry a `-CHAT` suffix), so
    // it never breaks the header value.
    if let Ok(value) = header::HeaderValue::from_str(&format!("attachment; filename=\"{key}.zip\""))
    {
        headers.insert(header::CONTENT_DISPOSITION, value);
    }
    response
}

/// Renews the export lease every `every` while the export streams (design D11). A refused
/// renewal (the lease expired, the export ended, or the purge claimed the task) aborts the
/// export with the same visible break as missing content. `renewal_failed` is the test seam
/// notified on the refusal, before the abort is queued.
async fn renew_loop(
    pool: df_db::PgPool,
    lease_id: Uuid,
    work_tx: mpsc::Sender<archive::Work>,
    every: std::time::Duration,
    renewal_failed: Option<std::sync::Arc<tokio::sync::Notify>>,
) {
    let mut interval = tokio::time::interval(every);
    // The first tick of `interval` is immediate; the first renewal is due after one period.
    interval.tick().await;
    loop {
        interval.tick().await;
        match renew_lease(&pool, lease_id, Timestamp::now()).await {
            Ok(true) => {}
            Ok(false) => {
                tracing::warn!(%lease_id, "export lease renewal refused; aborting the export");
                if let Some(hook) = &renewal_failed {
                    hook.notify_one();
                }
                let _sent = work_tx.send(archive::Work::Abort).await;
                return;
            }
            Err(error) => {
                tracing::warn!(%error, %lease_id, "export lease renewal failed; aborting the export");
                if let Some(hook) = &renewal_failed {
                    hook.notify_one();
                }
                let _sent = work_tx.send(archive::Work::Abort).await;
                return;
            }
        }
    }
}

/// The exports running on this replica: one owner for all of them, so the server's shutdown can
/// close the tracker, wait for the running exports within its grace and abort whatever it leaves
/// (`CODING_STANDARDS.md`, "Concurrency": spawned tasks need an owner). The response body stream
/// still holds the `JoinHandle` of its export and awaits it at the stream's end; dropping the
/// stream detaches it from the task, not the task from the tracker.
#[derive(Clone, Default)]
pub struct ExportTasks {
    tracker: tokio_util::task::TaskTracker,
    /// The abort handles of the spawned exports, pruned of the finished ones on every spawn; the
    /// shutdown aborts whatever its grace left running — the outcome of such an export is not
    /// recorded and its lease expires (design D11).
    aborts: std::sync::Arc<std::sync::Mutex<Vec<tokio::task::AbortHandle>>>,
}

impl ExportTasks {
    /// Spawns an export task on the tracker and returns the handle the response body stream owns.
    /// A panic of the task is logged here, in every path: the stream may be gone already when the
    /// task fails, and no reaper is left behind to await it.
    pub(crate) fn spawn(
        &self,
        task: impl Future<Output = ()> + Send + 'static,
    ) -> tokio::task::JoinHandle<()> {
        let handle = self.tracker.spawn(async move {
            if let Err(panic) = AssertUnwindSafe(task).catch_unwind().await {
                let message = panic
                    .downcast_ref::<&str>()
                    .copied()
                    .or_else(|| panic.downcast_ref::<String>().map(String::as_str))
                    .unwrap_or("no message");
                tracing::warn!(%message, "the export task panicked");
            }
        });
        let mut aborts = self
            .aborts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        aborts.retain(|abort| !abort.is_finished());
        aborts.push(handle.abort_handle());
        handle
    }

    /// Closes the tracker: a wait returns only once no export runs and none can appear.
    pub fn close(&self) {
        self.tracker.close();
    }

    /// Waits until no export runs; the tracker must be closed ([`Self::close`]), or the wait
    /// never returns.
    pub async fn wait(&self) {
        self.tracker.wait().await;
    }

    /// Aborts every export that still runs; their outcomes are not recorded and their leases
    /// expire (design D11).
    pub fn abort_all(&self) {
        for abort in self
            .aborts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
        {
            abort.abort();
        }
    }
}

/// The owner of a running export's response body stream (`CODING_STANDARDS.md`, "Concurrency"):
/// at the natural end of the stream the task is awaited, so the lease outcome is recorded before
/// the owner goes away. When the stream is dropped — the client went away, or the server shut
/// down and dropped the connection — the export ends on its own: the writer can no longer send
/// into the dropped body channel, the work channel closes with it, and the task records the
/// failed outcome, stops renewing and releases its slot. Nothing aborts the task
/// (`CODING_STANDARDS.md`, "Concurrency": don't abort a task that is handling a message you must
/// not lose — the lease outcome); the task stays owned by the [`ExportTasks`] tracker of the web
/// state, which the server's shutdown closes and waits for. The stall deadline of design D11
/// still bounds a client that accepts no bytes.
struct ExportOwner {
    task: Option<tokio::task::JoinHandle<()>>,
}

impl ExportOwner {
    fn new(task: tokio::task::JoinHandle<()>) -> Self {
        Self { task: Some(task) }
    }

    /// Waits for the export task to end; the lease outcome is recorded by then. An end through an
    /// abort is logged; a panic is logged by the tracker that spawned the task.
    async fn wait(&mut self) {
        if let Some(task) = self.task.take()
            && let Err(error) = task.await
        {
            tracing::warn!(%error, "the export task failed");
        }
    }
}

/// Aborts the wrapped task when dropped: the renew loop of an export ends with the export task
/// that owns it.
struct AbortOnDrop<T>(tokio::task::JoinHandle<T>);

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// The semaphore of the concurrent exports of a replica, for [`WebState::export_permits`].
pub fn export_permits() -> std::sync::Arc<Semaphore> {
    std::sync::Arc::new(Semaphore::new(MAX_CONCURRENT_EXPORTS))
}
