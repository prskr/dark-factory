//! Transcript items: the item builder ([`items`]), the one writer ([`ItemWriter`]) for runtime
//! events keyed by `(run, seq)` and control-plane items (forge and factory activity, notices)
//! keyed by `(run, source_key)`, and the reads of the turn state.
//!
//! All items share the task-wide `id` order and the task-wide revision (ADR-0079). Every write
//! needs a [`RunTaskLock`] and ends with one `transcript_item` notification carrying the newest
//! revision of the transaction.

use df_core::{RunId, RunOutcome, TaskId};
use df_proto::transcript::v1::{
    Event, FactoryActivity, ForgeActivity, Item, Notice, NoticeLevel, ToolCall, event, item,
};
use jiff::Timestamp;
use sqlx::{PgExecutor, Postgres, Transaction};

use crate::pool::DbError;
use items::ItemState;

pub mod items;
mod runtime;
#[cfg(any(test, feature = "test-util"))]
pub mod testing;
mod writer;

pub use runtime::{PreparedEvent, allowed_from_runtime, externalize_block, is_chunk, prepare};
pub use writer::{Draft, ItemWriter, StoredItem, open_draft};

/// The `transcript_items.kind` values, which also name the kinds of the events they come from.
pub const KIND_TURN_STARTED: &str = "turn_started";
pub const KIND_USER_MESSAGE: &str = "user_message";
pub const KIND_AGENT_MESSAGE: &str = "agent_message";
pub const KIND_THOUGHT: &str = "thought";
pub const KIND_TOOL_CALL: &str = "tool_call";
pub const KIND_PLAN: &str = "plan";
pub const KIND_TURN_ENDED: &str = "turn_ended";
pub const KIND_NOTICE: &str = "notice";
pub const KIND_FORGE_ACTIVITY: &str = "forge_activity";
pub const KIND_FACTORY_ACTIVITY: &str = "factory_activity";
/// Kinds of runtime events that never become an item of their own.
pub const KIND_AGENT_MESSAGE_CHUNK: &str = "agent_message_chunk";
pub const KIND_AGENT_THOUGHT_CHUNK: &str = "agent_thought_chunk";
pub const KIND_TOOL_CALL_UPDATE: &str = "tool_call_update";

/// The `Notice.code` of the note the control plane writes when a run ended with items
/// unfinished (design D7), also the key of that control-plane item.
pub const RUN_ENDED_CODE: &str = "run.ended";

/// The schema version of the events and items this build writes (ADR-0017).
pub const SCHEMA_VERSION: i32 = 1;

/// Wraps `activity` into a transcript event (schema version 1, no turn).
pub fn forge_event(activity: ForgeActivity) -> Event {
    control_event(event::Kind::ForgeActivity(activity))
}

/// Wraps `activity` into a transcript event (schema version 1, no turn).
pub fn factory_event(activity: FactoryActivity) -> Event {
    control_event(event::Kind::FactoryActivity(activity))
}

/// A notice of the control plane (schema version 1, no turn), for example `run.ended`.
pub fn notice_event(level: NoticeLevel, code: &str, message: &str) -> Event {
    control_event(event::Kind::Notice(Notice {
        level: level.into(),
        code: code.into(),
        message: message.into(),
    }))
}

fn control_event(kind: event::Kind) -> Event {
    Event {
        schema_version: SCHEMA_VERSION.cast_unsigned(),
        occurred_at: None,
        turn_id: String::new(),
        kind: Some(kind),
    }
}

/// Proof that a transaction holds the run row and then the task row (see [`lock_run_and_task`]).
#[derive(Debug)]
pub struct RunTaskLock {
    run_id: RunId,
    task_id: TaskId,
}

impl RunTaskLock {
    pub(crate) fn run_id(&self) -> RunId {
        self.run_id
    }
}

/// Locks the run row, then the task row, until `tx` ends.
///
/// Lock order: run row first, then task row. Item revisions are the cursor of the live
/// transcript (ADR-0042) and must become visible in order, so a transaction that writes
/// transcript items holds the task row; one that also locks a run row takes that first,
/// otherwise two of them can deadlock. A caller that updates the task row itself locks before
/// that update.
pub async fn lock_run_and_task(
    tx: &mut Transaction<'_, Postgres>,
    run_id: RunId,
    task_id: TaskId,
) -> Result<RunTaskLock, DbError> {
    sqlx::query!(
        "SELECT 1 AS one FROM runs WHERE id = $1 FOR UPDATE",
        run_id.as_uuid()
    )
    .fetch_optional(&mut **tx)
    .await?;
    sqlx::query!(
        "SELECT 1 AS one FROM tasks WHERE id = $1 FOR UPDATE",
        task_id.as_uuid()
    )
    .fetch_optional(&mut **tx)
    .await?;
    Ok(RunTaskLock { run_id, task_id })
}

/// The label of a run end in the `run.ended` notice and the transcript row (design D7).
pub const fn outcome_label(outcome: RunOutcome) -> &'static str {
    match outcome {
        RunOutcome::SandboxLost => "Sandbox lost",
        RunOutcome::Cancelled => "Run stopped",
        RunOutcome::LimitReached => "Run limit reached",
        RunOutcome::Failed => "Run failed",
        RunOutcome::ConnectTimeout => "Runtime did not connect",
        RunOutcome::RateLimited => "Rate limited",
        _ => "Run ended",
    }
}

/// The run ends: marks its open items `interrupted` and, if there were any, writes the
/// `run.ended` notice "<outcome label>: <detail>" (design D7). The caller holds the run row and
/// the task row ([`lock_run_and_task`]) and publishes nothing else: this writes its own
/// `transcript_item` notification.
pub async fn interrupt_at_run_end(
    tx: &mut Transaction<'_, Postgres>,
    lock: &RunTaskLock,
    outcome: RunOutcome,
    detail: &str,
) -> Result<(), DbError> {
    let mut writer = ItemWriter::new(lock);
    if writer.interrupt_open(tx).await? > 0 {
        let label = outcome_label(outcome);
        let message = if detail.is_empty() {
            label.to_owned()
        } else {
            format!("{label}: {detail}")
        };
        let notice = notice_event(NoticeLevel::Error, RUN_ENDED_CODE, &message);
        writer.append_control(tx, RUN_ENDED_CODE, &notice).await?;
    }
    writer.finish(tx).await
}

/// Kind (`turn_started` or `turn_ended`) and time of the run's last persisted turn item.
pub async fn last_turn_event(
    executor: impl PgExecutor<'_>,
    run_id: RunId,
) -> Result<Option<(String, Timestamp)>, DbError> {
    let kinds = [KIND_TURN_STARTED.to_owned(), KIND_TURN_ENDED.to_owned()];
    Ok(sqlx::query!(
        "SELECT kind, occurred_at FROM transcript_items
         WHERE run_id = $1 AND kind = ANY($2)
         ORDER BY id DESC LIMIT 1",
        run_id.as_uuid(),
        &kinds
    )
    .fetch_optional(executor)
    .await?
    .map(|row| (row.kind, row.occurred_at.into())))
}

/// Whether the run's last persisted turn item is a `TurnStarted`.
pub async fn turn_open(executor: impl PgExecutor<'_>, run_id: RunId) -> Result<bool, DbError> {
    Ok(last_turn_event(executor, run_id)
        .await?
        .is_some_and(|(kind, _)| kind == KIND_TURN_STARTED))
}

/// When the run's last persisted turn ended, if the last turn item is a `TurnEnded`.
pub async fn last_turn_end(
    executor: impl PgExecutor<'_>,
    run_id: RunId,
) -> Result<Option<Timestamp>, DbError> {
    Ok(last_turn_event(executor, run_id)
        .await?
        .and_then(|(kind, at)| (kind == KIND_TURN_ENDED).then_some(at)))
}

/// The stored tool call item `tool_call_id` of the run.
pub async fn stored_tool_call(
    executor: impl PgExecutor<'_>,
    run_id: RunId,
    tool_call_id: &str,
) -> Result<Option<ToolCall>, DbError> {
    let payload = sqlx::query_scalar!(
        "SELECT payload FROM transcript_items
         WHERE run_id = $1 AND kind = $3 AND payload #>> '{toolCall,toolCallId}' = $2
         ORDER BY id LIMIT 1",
        run_id.as_uuid(),
        tool_call_id,
        KIND_TOOL_CALL
    )
    .fetch_optional(executor)
    .await?;
    let item: Option<Item> = payload.map(serde_json::from_value).transpose()?;
    Ok(item.and_then(|item| match item.kind {
        Some(item::Kind::ToolCall(call)) => Some(call),
        _ => None,
    }))
}

/// A transcript item of another run, flattened for the continuation summary. Which fields are
/// set depends on `kind`.
#[derive(Debug, Clone)]
pub struct ContinuationRow {
    pub kind: String,
    pub state: ItemState,
    pub text: String,
    pub title: Option<String>,
    pub status: Option<String>,
}

struct ContinuationRecord {
    kind: String,
    state: String,
    text: String,
    title: Option<String>,
    status: Option<String>,
}

impl TryFrom<ContinuationRecord> for ContinuationRow {
    type Error = DbError;

    fn try_from(row: ContinuationRecord) -> Result<Self, DbError> {
        let state = ItemState::from_column(&row.state)?;
        Ok(Self {
            kind: row.kind,
            state,
            text: row.text,
            title: row.title,
            status: row.status,
        })
    }
}

/// The user messages, agent messages and tool calls of the task's runs other than
/// `excluding_run`, oldest first, as flat columns (no raw tool input or output). The text of a
/// user message holds its visible blocks only (`hidden` blocks are left out).
pub async fn continuation_items(
    executor: impl PgExecutor<'_>,
    task_id: TaskId,
    excluding_run: RunId,
) -> Result<Vec<ContinuationRow>, DbError> {
    let kinds = [
        KIND_USER_MESSAGE.to_owned(),
        KIND_AGENT_MESSAGE.to_owned(),
        KIND_TOOL_CALL.to_owned(),
    ];
    sqlx::query_as!(
        ContinuationRecord,
        r#"
        SELECT kind, state,
          COALESCE(text, '') AS "text!",
          payload #>> '{toolCall,title}' AS title,
          payload #>> '{toolCall,status}' AS status
        FROM transcript_items
        WHERE task_id = $1 AND run_id <> $2 AND kind = ANY($3)
        ORDER BY id
        "#,
        task_id.as_uuid(),
        excluding_run.as_uuid(),
        &kinds
    )
    .fetch_all(executor)
    .await?
    .into_iter()
    .map(ContinuationRow::try_from)
    .collect()
}

#[cfg(test)]
mod migration_tests;
#[cfg(test)]
mod tests;
