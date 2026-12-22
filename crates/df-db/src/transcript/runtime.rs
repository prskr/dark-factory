//! Runtime events on their way into the transcript: canonical JSON payloads and blob extraction
//! (`specs/transcript-storage/spec.md`).

use df_core::{PromptId, TaskId};
use df_proto::time::from_proto;
use df_proto::transcript::v1::{
    BlobData, ContentBlock, Event, blob_data, content_block, embedded_resource, event,
    tool_call_content,
};
use jiff::Timestamp;
use sqlx::{Connection, PgConnection};

use super::{
    KIND_AGENT_MESSAGE_CHUNK, KIND_AGENT_THOUGHT_CHUNK, KIND_FACTORY_ACTIVITY, KIND_FORGE_ACTIVITY,
    KIND_NOTICE, KIND_PLAN, KIND_TOOL_CALL, KIND_TOOL_CALL_UPDATE, KIND_TURN_ENDED,
    KIND_TURN_STARTED, KIND_USER_MESSAGE,
};
use crate::blobs::TranscriptBlobs;
use crate::pool::DbError;

/// An event ready to be folded into an item: binary data moved to the blob store.
#[derive(Debug, Clone)]
pub struct PreparedEvent {
    pub seq: u64,
    pub kind: &'static str,
    pub schema_version: i32,
    pub occurred_at: Timestamp,
    pub event: Event,
    /// Set for `UserMessage` events: the queued message this event confirms.
    pub prompt_id: Option<PromptId>,
}

/// Whether events of stored kind `kind` are streamed text (they join the open draft).
pub fn is_chunk(kind: &str) -> bool {
    matches!(kind, KIND_AGENT_MESSAGE_CHUNK | KIND_AGENT_THOUGHT_CHUNK)
}

/// Moves inline binary content of `event` into `blobs` and serializes the result. Every blob
/// gets a `blob_refs` row of `task_id` in the same transaction as the blob (design D6).
pub async fn prepare(
    blobs: &TranscriptBlobs,
    task_id: TaskId,
    seq: u64,
    mut event: Event,
) -> Result<PreparedEvent, DbError> {
    if let Some(kind) = event.kind.as_mut() {
        for block in content_blocks_mut(kind) {
            externalize_block(blobs, task_id, block).await?;
        }
    }
    let kind = kind_of(&event);
    let prompt_id = match &event.kind {
        Some(event::Kind::UserMessage(m)) => m.prompt_id.parse().ok(),
        _ => None,
    };
    Ok(PreparedEvent {
        seq,
        kind,
        schema_version: i32::try_from(event.schema_version).unwrap_or(super::SCHEMA_VERSION),
        occurred_at: event
            .occurred_at
            .as_ref()
            .and_then(from_proto)
            .unwrap_or_else(Timestamp::now),
        event,
        prompt_id,
    })
}

/// Whether the runtime may send `event`. Forge and factory activity are written by the control
/// plane only (design D6, ADR-0057): they are neither stored nor ever shown as coming from the
/// run.
pub fn allowed_from_runtime(event: &Event) -> bool {
    event
        .kind
        .as_ref()
        .is_none_or(|kind| kind_allowed_from_runtime(kind_name(kind)))
}

/// [`allowed_from_runtime`] by stored kind name; the one place that knows which kinds are the
/// control plane's.
pub(super) fn kind_allowed_from_runtime(kind: &str) -> bool {
    !matches!(kind, KIND_FORGE_ACTIVITY | KIND_FACTORY_ACTIVITY)
}

/// Moves inline image and blob data of `block` into `blobs`; the block then refers to it by
/// hash. The blob and its `blob_refs` row of `task_id` are written in one transaction (design
/// D6); on a foreign key violation of the reference — the blob was deleted concurrently — the
/// put is retried once, which re-creates the blob.
pub async fn externalize_block(
    blobs: &TranscriptBlobs,
    task_id: TaskId,
    block: &mut ContentBlock,
) -> Result<(), DbError> {
    let mut connection = blobs.pool().acquire().await?;
    externalize_block_in(blobs, &mut connection, task_id, block).await
}

/// [`externalize_block`] inside the caller's transaction, so the blob write shares its row
/// locks (a tool result's blob write sits under the task row lock, `task-retention` D9). The
/// caller holds a transaction; the put and the reference retry inside a savepoint of it.
pub async fn externalize_block_in(
    blobs: &TranscriptBlobs,
    connection: &mut PgConnection,
    task_id: TaskId,
    block: &mut ContentBlock,
) -> Result<(), DbError> {
    match &mut block.kind {
        Some(content_block::Kind::Image(image)) => {
            externalize_blob_in(
                blobs,
                connection,
                task_id,
                &image.mime_type,
                image.data.as_mut(),
            )
            .await
        }
        Some(content_block::Kind::Resource(resource)) => {
            let mime = resource.mime_type.clone();
            match resource.contents.as_mut() {
                Some(embedded_resource::Contents::Blob(blob)) => {
                    externalize_blob_in(blobs, connection, task_id, &mime, Some(blob)).await
                }
                _ => Ok(()),
            }
        }
        _ => Ok(()),
    }
}

/// The stored kind name of `event`.
pub(super) fn kind_of(event: &Event) -> &'static str {
    event.kind.as_ref().map_or("unknown", kind_name)
}

const fn kind_name(kind: &event::Kind) -> &'static str {
    match kind {
        event::Kind::TurnStarted(_) => KIND_TURN_STARTED,
        event::Kind::UserMessage(_) => KIND_USER_MESSAGE,
        event::Kind::AgentMessageChunk(_) => KIND_AGENT_MESSAGE_CHUNK,
        event::Kind::AgentThoughtChunk(_) => KIND_AGENT_THOUGHT_CHUNK,
        event::Kind::ToolCall(_) => KIND_TOOL_CALL,
        event::Kind::ToolCallUpdate(_) => KIND_TOOL_CALL_UPDATE,
        event::Kind::Plan(_) => KIND_PLAN,
        event::Kind::TurnEnded(_) => KIND_TURN_ENDED,
        event::Kind::Notice(_) => KIND_NOTICE,
        event::Kind::ForgeActivity(_) => KIND_FORGE_ACTIVITY,
        event::Kind::FactoryActivity(_) => KIND_FACTORY_ACTIVITY,
    }
}

fn content_blocks_mut(kind: &mut event::Kind) -> Vec<&mut ContentBlock> {
    fn tool_content(
        items: &mut [df_proto::transcript::v1::ToolCallContent],
    ) -> Vec<&mut ContentBlock> {
        items
            .iter_mut()
            .filter_map(|c| match &mut c.kind {
                Some(tool_call_content::Kind::Content(block)) => Some(block),
                _ => None,
            })
            .collect()
    }
    match kind {
        event::Kind::UserMessage(m) => m.content.iter_mut().collect(),
        event::Kind::AgentMessageChunk(m) => m.content.iter_mut().collect(),
        event::Kind::AgentThoughtChunk(m) => m.content.iter_mut().collect(),
        event::Kind::ToolCall(c) => tool_content(&mut c.content),
        event::Kind::ToolCallUpdate(u) => u
            .content
            .as_mut()
            .map_or_default(|list| tool_content(&mut list.items)),
        event::Kind::TurnStarted(_)
        | event::Kind::Plan(_)
        | event::Kind::TurnEnded(_)
        | event::Kind::Notice(_)
        | event::Kind::ForgeActivity(_)
        | event::Kind::FactoryActivity(_) => Vec::new(),
    }
}

/// Puts the inline bytes of `data` into `blobs` and references the blob from `task_id`
/// (`blob_refs`, design D6), then rewrites the block to the hash. The source is rewritten only
/// once the reference stands, so a retried put sees the inline bytes again.
async fn externalize_blob_in(
    blobs: &TranscriptBlobs,
    connection: &mut PgConnection,
    task_id: TaskId,
    mime_type: &str,
    data: Option<&mut BlobData>,
) -> Result<(), DbError> {
    let Some(data) = data else {
        return Ok(());
    };
    let Some(blob_data::Source::Inline(bytes)) = &data.source else {
        return Ok(());
    };
    let bytes = bytes.clone();
    let sha256 = put_and_reference(blobs, connection, task_id, mime_type, &bytes).await?;
    data.source = Some(blob_data::Source::Sha256(sha256));
    Ok(())
}

/// The put of the blob and its `blob_refs` row in one transaction, with one retry on a foreign
/// key violation (design D6): the blob was deleted between the put and the reference, and the
/// retry re-creates it. The attempt runs in a nested transaction — a savepoint when the caller
/// holds a transaction — so a violation does not abort the caller's transaction.
async fn put_and_reference(
    blobs: &TranscriptBlobs,
    connection: &mut PgConnection,
    task_id: TaskId,
    mime_type: &str,
    bytes: &[u8],
) -> Result<String, DbError> {
    let mut attempt = connection.begin().await?;
    match put_and_reference_once(blobs, &mut attempt, task_id, mime_type, bytes).await {
        Ok(sha256) => {
            attempt.commit().await?;
            Ok(sha256)
        }
        Err(error) => {
            attempt.rollback().await?;
            if !is_fk_violation(&error) {
                return Err(error);
            }
            let mut retry = connection.begin().await?;
            let sha256 =
                put_and_reference_once(blobs, &mut retry, task_id, mime_type, bytes).await?;
            retry.commit().await?;
            Ok(sha256)
        }
    }
}

/// One put of the blob and its `blob_refs` row, in the caller's transaction.
async fn put_and_reference_once(
    blobs: &TranscriptBlobs,
    connection: &mut PgConnection,
    task_id: TaskId,
    mime_type: &str,
    bytes: &[u8],
) -> Result<String, DbError> {
    let sha256 = blobs.put_in(&mut *connection, mime_type, bytes).await?;
    sqlx::query!(
        "INSERT INTO blob_refs (task_id, sha256) VALUES ($1, $2) ON CONFLICT DO NOTHING",
        task_id.as_uuid(),
        &sha256
    )
    .execute(&mut *connection)
    .await?;
    Ok(sha256)
}

/// Whether `error` is a foreign key violation (SQLSTATE 23503): the blob a reference names is
/// gone (design D6).
fn is_fk_violation(error: &DbError) -> bool {
    matches!(
        error,
        DbError::Sqlx(sqlx::Error::Database(e)) if e.code().as_deref() == Some("23503")
    )
}

#[cfg(test)]
mod tests;
