//! Transcript items: the item builder ([`items`]), the one writer ([`ItemWriter`]) for runtime
//! events keyed by `(run, seq)` and control-plane items (forge and factory activity, notices)
//! keyed by `(run, source_key)`, and the reads of the turn state.
//!
//! All items share the task-wide `id` order and the task-wide revision (ADR-0079). Every write
//! needs a [`RunTaskLock`] and ends with one `transcript_item` notification carrying the newest
//! revision of the transaction.

use df_core::{RunId, RunOutcome, RunState, TaskId};
use df_proto::transcript::v1::{
    Event, FactoryActivity, ForgeActivity, Item, Notice, NoticeLevel, ToolCall, ToolCallContent,
    event, item,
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

pub use items::content_is_blank;
pub use runtime::{
    PreparedEvent, allowed_from_runtime, externalize_block, externalize_block_in, is_chunk, prepare,
};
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

    pub(crate) fn task_id(&self) -> TaskId {
        self.task_id
    }
}

/// Locks the run row, then the task row, until `tx` ends.
///
/// Lock order: run row first, then task row. Item revisions are the cursor of the live
/// transcript (ADR-0042) and must become visible in order, so a transaction that writes
/// transcript items holds the task row; one that also locks a run row takes that first,
/// otherwise two of them can deadlock. A caller that updates the task row itself locks before
/// that update.
///
/// A deleted task is [`DbError::TaskDeleted`]: deleted tasks take no new content, so every
/// writer that takes its lock here — the transcript item writer (runtime items, drafts and
/// control-plane items), artifact writes, session snapshot writes, Git push records — is
/// refused (`task-retention` D9).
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
    let task = sqlx::query!(
        r#"SELECT key, deleted_at IS NOT NULL AS "deleted!" FROM tasks WHERE id = $1 FOR UPDATE"#,
        task_id.as_uuid()
    )
    .fetch_optional(&mut **tx)
    .await?;
    if let Some(task) = task
        && task.deleted
    {
        return Err(DbError::TaskDeleted(task.key.parse()?));
    }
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
    /// The id of the transcript item.
    pub id: i64,
    pub kind: String,
    pub state: ItemState,
    pub text: String,
    pub title: Option<String>,
    pub status: Option<String>,
    /// The `ToolKind` name of a tool call (`TOOL_KIND_EXECUTE`), unset when the harness sent none.
    pub tool_kind: Option<String>,
    /// The paths of the tool call's locations.
    pub locations: Vec<String>,
    /// The short form of the tool call's raw input; `None` when it is empty.
    pub input: Option<RawInput>,
    pub run_id: RunId,
    /// The turn of the item; empty for items the runtime did not tag (control-plane items).
    pub turn_id: String,
    /// The final output of a tool call of the last 2 `(run_id, turn_id)` groups, `None` for every
    /// other item.
    pub output: Option<ToolOutput>,
}

/// The final output of a tool call (design D2 of `better-continuation-summary`).
#[derive(Debug, Clone, PartialEq)]
pub struct ToolOutput {
    pub content: Vec<ToolCallContent>,
    /// `rawOutputJson` as the runtime stored it, empty when none.
    pub raw: String,
}

/// What the continuation summary reads of a tool call's raw input (design D1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RawInput {
    /// The known keys of a raw input that is a JSON object, each value cut to 1,024 characters.
    Fields(serde_json::Map<String, serde_json::Value>),
    /// The first 512 characters of a raw input that is not valid JSON, or has no known key.
    Text(String),
}

/// The raw input keys the continuation summary reads, in the order of its `Fields`.
pub const CONTINUATION_INPUT_KEYS: [&str; 7] = [
    "command",
    "file_path",
    "filePath",
    "path",
    "pattern",
    "query",
    "url",
];

struct ContinuationRecord {
    id: i64,
    kind: String,
    state: String,
    text: String,
    title: Option<String>,
    status: Option<String>,
    tool_kind: Option<String>,
    locations: Vec<String>,
    fields: Option<serde_json::Value>,
    input_text: Option<String>,
    run_id: uuid::Uuid,
    turn_id: String,
    output_content: Option<serde_json::Value>,
    output_raw: Option<String>,
}

impl TryFrom<ContinuationRecord> for ContinuationRow {
    type Error = DbError;

    fn try_from(row: ContinuationRecord) -> Result<Self, DbError> {
        let state = ItemState::from_column(&row.state)?;
        let input = match (row.fields, row.input_text) {
            (Some(serde_json::Value::Object(fields)), _) if !fields.is_empty() => {
                Some(RawInput::Fields(fields))
            }
            (_, Some(text)) if !text.is_empty() => Some(RawInput::Text(text)),
            _ => None,
        };
        let output = match row.output_content {
            Some(content) => Some(ToolOutput {
                content: serde_json::from_value(content)?,
                raw: row.output_raw.unwrap_or_default(),
            }),
            None => None,
        };
        Ok(Self {
            id: row.id,
            run_id: RunId::from_uuid(row.run_id),
            turn_id: row.turn_id,
            output,
            kind: row.kind,
            state,
            text: row.text,
            title: row.title,
            status: row.status,
            tool_kind: row.tool_kind,
            locations: row.locations,
            input,
        })
    }
}

/// Which items [`continuation_range`] reads.
#[derive(Debug, Clone, Copy)]
pub struct ContinuationRange {
    /// The run left out, the one that is being assigned; `None` reads every run.
    pub excluding_run: Option<RunId>,
    /// Only items with an id above this one ...
    pub after_item: i64,
    /// ... and up to this one.
    pub up_to_item: i64,
    /// Also the items of the last 2 turns, whatever their id.
    pub with_recent_window: bool,
}

impl ContinuationRange {
    /// Every item of the other runs; the base of [`Self::after_stored_summary`].
    const fn all_of_other_runs(run: RunId) -> Self {
        Self {
            excluding_run: Some(run),
            after_item: 0,
            up_to_item: i64::MAX,
            with_recent_window: false,
        }
    }

    /// The items of the other runs after `covers_through` and the last 2 turns: what every
    /// `Assign` reads. `covers_through` is the id a stored minion summary covers (design D7), 0
    /// without one, which reads every item.
    pub const fn after_stored_summary(run: RunId, covers_through: i64) -> Self {
        Self {
            after_item: covers_through,
            with_recent_window: true,
            ..Self::all_of_other_runs(run)
        }
    }

    /// The items of every run with an id in `(after_item, up_to_item]`: what the summary job
    /// sends (design D6).
    pub const fn ids_between(after_item: i64, up_to_item: i64) -> Self {
        Self {
            excluding_run: None,
            after_item,
            up_to_item,
            with_recent_window: false,
        }
    }
}

/// The kinds of the items a summary reads.
fn summary_kinds() -> [String; 3] {
    [
        KIND_USER_MESSAGE.to_owned(),
        KIND_AGENT_MESSAGE.to_owned(),
        KIND_TOOL_CALL.to_owned(),
    ]
}

/// The user messages, agent messages and tool calls of `range` of the task, oldest first, as flat
/// columns. The text of a user message holds its visible blocks only (`hidden` blocks are left
/// out). Of a tool call's raw input only the known keys ([`CONTINUATION_INPUT_KEYS`], each cut to
/// 1,024 characters) come back when it is a JSON object, otherwise its first 512 characters. The
/// tool calls of the last 2 `(run_id, turn_id)` groups also carry their final `content` and raw
/// output ([`ToolOutput`]); no other item does.
pub async fn continuation_range(
    executor: impl PgExecutor<'_>,
    task_id: TaskId,
    range: ContinuationRange,
) -> Result<Vec<ContinuationRow>, DbError> {
    let ContinuationRange {
        excluding_run,
        after_item: after,
        up_to_item: up_to,
        with_recent_window: window,
    } = range;
    let kinds = summary_kinds();
    // `command` may be an array of arguments (joined with spaces); the other keys are strings.
    sqlx::query_as!(
        ContinuationRecord,
        r#"
        WITH window_turns AS (
          SELECT run_id, turn_id FROM transcript_items
          WHERE task_id = $1 AND ($2::uuid IS NULL OR run_id <> $2) AND kind = ANY($3)
            AND turn_id <> ''
          GROUP BY run_id, turn_id ORDER BY max(id) DESC LIMIT 2
        )
        SELECT i.id AS "id!", i.kind, i.state,
          COALESCE(i.text, '') AS "text!",
          i.payload #>> '{toolCall,title}' AS title,
          i.payload #>> '{toolCall,status}' AS status,
          i.payload #>> '{toolCall,kind}' AS tool_kind,
          COALESCE(
            ARRAY(SELECT l ->> 'path'
                  FROM jsonb_array_elements(COALESCE(i.payload #> '{toolCall,locations}', '[]')) l
                  WHERE l ->> 'path' IS NOT NULL),
            '{}') AS "locations!",
          CASE WHEN pg_input_is_valid(r.raw, 'jsonb') THEN
            CASE WHEN jsonb_typeof(r.raw::jsonb) = 'object' THEN jsonb_strip_nulls(jsonb_build_object(
              'command', left(CASE jsonb_typeof(r.raw::jsonb -> 'command')
                WHEN 'array' THEN (SELECT string_agg(a, ' ')
                                   FROM jsonb_array_elements_text(r.raw::jsonb -> 'command') a)
                ELSE r.raw::jsonb ->> 'command' END, 1024),
              'file_path', left(r.raw::jsonb ->> 'file_path', 1024),
              'filePath', left(r.raw::jsonb ->> 'filePath', 1024),
              'path', left(r.raw::jsonb ->> 'path', 1024),
              'pattern', left(r.raw::jsonb ->> 'pattern', 1024),
              'query', left(r.raw::jsonb ->> 'query', 1024),
              'url', left(r.raw::jsonb ->> 'url', 1024))) END
          END AS fields,
          left(r.raw, 512) AS input_text,
          i.run_id AS "run_id!",
          i.turn_id AS "turn_id!",
          CASE WHEN i.kind = 'tool_call' AND w.run_id IS NOT NULL
            THEN COALESCE(i.payload #> '{toolCall,content}', '[]') END AS output_content,
          CASE WHEN i.kind = 'tool_call' AND w.run_id IS NOT NULL
            THEN i.payload #>> '{toolCall,rawOutputJson}' END AS output_raw
        FROM transcript_items i
        CROSS JOIN LATERAL (
          SELECT COALESCE(i.payload #>> '{toolCall,rawInputJson}', '') AS raw
        ) r
        LEFT JOIN window_turns w ON w.run_id = i.run_id AND w.turn_id = i.turn_id
        WHERE i.task_id = $1 AND ($2::uuid IS NULL OR i.run_id <> $2) AND i.kind = ANY($3)
          AND (i.id > $4 OR ($6 AND w.run_id IS NOT NULL)) AND i.id <= $5
        ORDER BY i.id
        "#,
        task_id.as_uuid(),
        excluding_run.as_ref().map(RunId::as_uuid),
        &kinds,
        after,
        up_to,
        window
    )
    .fetch_all(executor)
    .await?
    .into_iter()
    .map(ContinuationRow::try_from)
    .collect()
}

/// The highest id of a summary item (user message, agent message, tool call) of an ended run of the
/// task. Items of an ended run never change and have lower ids than every item of a later run, so
/// everything up to it is final (design D6).
pub async fn summary_limit(
    executor: impl PgExecutor<'_>,
    task_id: TaskId,
) -> Result<Option<i64>, DbError> {
    let kinds = summary_kinds();
    Ok(sqlx::query_scalar!(
        r#"
        SELECT max(i.id) FROM transcript_items i JOIN runs r ON r.id = i.run_id
        WHERE i.task_id = $1 AND i.kind = ANY($2) AND r.state = ANY($3)
        "#,
        task_id.as_uuid(),
        &kinds,
        &crate::runs::state_list(RunState::TERMINAL)
    )
    .fetch_one(executor)
    .await?)
}

#[cfg(test)]
mod migration_tests;
#[cfg(test)]
mod tests;
