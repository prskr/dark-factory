//! The log follower of a build (design D4): reads the output of the builder, then the pusher, from
//! the pod, stores it in chunks that end at line breaks, and deletes the pod once both ended.

use std::time::Duration;

use df_core::{BuildContainer, BuildProvider, ImageBuildId, ImageBuildState, ProviderError};
use df_db::image_builds::{append_log, delete_log, get_build, try_follow};
use futures::StreamExt as _;
use futures::stream::BoxStream;
use sqlx::PgPool;
use tokio::time::Instant;

use crate::error::OrchestratorError;

/// A chunk is stored once it holds this many bytes.
const CHUNK_BYTES: usize = 64 * 1024;
/// A chunk is stored at the latest this long after its first line.
const CHUNK_AFTER: Duration = Duration::from_secs(1);

/// Follows `build` unless another replica does: replaces what is stored of its log, follows both
/// containers to their end and deletes the pod. A build that was cancelled meanwhile is left to
/// the sweep. Returns whether this replica followed the build to the end.
pub async fn follow_build(
    pool: &PgPool,
    provider: &dyn BuildProvider,
    build: ImageBuildId,
) -> Result<bool, OrchestratorError> {
    let Some(_lock) = try_follow(pool, build).await? else {
        return Ok(false);
    };
    // The follower reads from the start of the containers: what another follower stored is
    // replaced, so the log is complete again within the log retention of the containers.
    delete_log(pool, build).await?;
    for container in [BuildContainer::Builder, BuildContainer::Pusher] {
        let lines = open(pool, provider, build, container).await?;
        if !store(pool, build, container, lines).await? {
            return Ok(false);
        }
    }
    // The pod stays while the build runs: deleting it before the watcher read the end of the
    // pusher would end the build as failed ("deleted"). The next pass follows it again and
    // deletes it once the build is over.
    if get_build(pool, build)
        .await?
        .is_none_or(|b| b.state.is_terminal())
    {
        provider.delete(build).await?;
    }
    Ok(true)
}

/// How often [`open`] checks whether the build ended while it waits for a container to start.
const OVER_CHECK: Duration = Duration::from_secs(2);
/// How long a container may stay unstarted after its build ended before it counts as never
/// started (a missing push Secret keeps the pod from starting any container).
const OVER_GRACE: Duration = Duration::from_secs(10);

/// The output of `container`: it waits for the container to start, but not for longer than
/// [`OVER_GRACE`] once the build is over.
async fn open(
    pool: &PgPool,
    provider: &dyn BuildProvider,
    build: ImageBuildId,
    container: BuildContainer,
) -> Result<BoxStream<'static, Result<String, ProviderError>>, OrchestratorError> {
    let logs = provider.logs(build, container);
    tokio::pin!(logs);
    let mut over_since: Option<Instant> = None;
    loop {
        tokio::select! {
            opened = &mut logs => return Ok(opened?),
            () = tokio::time::sleep(OVER_CHECK) => {
                let over = get_build(pool, build).await?.is_none_or(|b| b.state.is_terminal());
                if !over {
                    over_since = None;
                } else if over_since.get_or_insert_with(Instant::now).elapsed() >= OVER_GRACE {
                    return Ok(futures::stream::empty().boxed());
                }
            }
        }
    }
}

/// Stores the lines of `container` in chunks. `false` when the build was cancelled meanwhile.
async fn store(
    pool: &PgPool,
    build: ImageBuildId,
    container: BuildContainer,
    mut lines: BoxStream<'static, Result<String, ProviderError>>,
) -> Result<bool, OrchestratorError> {
    let mut chunk = String::new();
    let mut due: Option<Instant> = None;
    loop {
        let next = match due {
            Some(at) => tokio::time::timeout_at(at, lines.next()).await.ok(),
            None => Some(lines.next().await),
        };
        match next {
            // The chunk is due.
            None => {
                flush(pool, build, container, &mut chunk).await?;
                due = None;
                if cancelled(pool, build).await? {
                    return Ok(false);
                }
            }
            Some(None) => {
                flush(pool, build, container, &mut chunk).await?;
                return Ok(true);
            }
            Some(Some(Err(error))) => {
                flush(pool, build, container, &mut chunk).await?;
                return Err(error.into());
            }
            Some(Some(Ok(line))) => {
                if !chunk.is_empty() && chunk.len() + line.len() > CHUNK_BYTES {
                    flush(pool, build, container, &mut chunk).await?;
                }
                chunk.push_str(&line);
                if chunk.len() >= CHUNK_BYTES {
                    flush(pool, build, container, &mut chunk).await?;
                    due = None;
                } else if due.is_none() {
                    due = Some(Instant::now() + CHUNK_AFTER);
                }
            }
        }
    }
}

/// Stores `chunk` and empties it. A chunk beyond the size of a chunk (one very long line) is
/// cut at a character boundary.
async fn flush(
    pool: &PgPool,
    build: ImageBuildId,
    container: BuildContainer,
    chunk: &mut String,
) -> Result<(), OrchestratorError> {
    let mut rest = std::mem::take(chunk);
    while !rest.is_empty() {
        let mut end = rest.len().min(CHUNK_BYTES);
        while !rest.is_char_boundary(end) {
            end -= 1;
        }
        let tail = rest.split_off(end);
        append_log(pool, build, container, &rest).await?;
        rest = tail;
    }
    Ok(())
}

async fn cancelled(pool: &PgPool, build: ImageBuildId) -> Result<bool, OrchestratorError> {
    Ok(get_build(pool, build)
        .await?
        .is_none_or(|b| b.state == ImageBuildState::Cancelled))
}
