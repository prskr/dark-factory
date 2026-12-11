//! Full-text search over the tasks and transcript messages of one project
//! (`specs/history-search/spec.md`, design D9).
//!
//! `transcript_messages` holds one row per whole message. [`index_event`] fills it in the
//! transaction that stores a runtime event; the migration backfilled older transcripts. Only the
//! first 32,768 characters of a text are indexed (see the migration), the stored text is complete.

use df_core::{ProjectId, RunId, TaskId, TaskKind};
use jiff::Timestamp;
use jiff_sqlx::ToSqlx;
use serde_json::Value;
use sqlx::{PgExecutor, Postgres, Transaction};

use crate::pool::DbError;
use crate::transcript::{KIND_AGENT_MESSAGE_CHUNK, KIND_USER_MESSAGE, PreparedEvent};

/// Most bytes of the text of a hit.
pub const EXCERPT_BYTES: usize = 2048;

/// Where a hit comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitSource {
    /// A whole transcript message.
    Message,
    /// The title and description of a task or chat.
    Task,
}

/// A hit of [`search`]: the complete text, not yet cut or masked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryHit {
    pub source: HitSource,
    pub task_key: String,
    pub task_kind: TaskKind,
    pub title: String,
    /// The message's time, or the creation time of the task.
    pub at: Timestamp,
    /// The persona for agent text, the stored author of a user message, the creator of a task.
    pub author: String,
    /// The run number of a message hit.
    pub run_number: Option<i64>,
    /// The message, or title and description of the task.
    pub text: String,
}

struct HitRecord {
    source: String,
    task_key: String,
    task_kind: String,
    title: String,
    at: Timestamp,
    author: String,
    run_number: Option<i64>,
    text: String,
}

impl TryFrom<HitRecord> for HistoryHit {
    type Error = DbError;

    fn try_from(record: HitRecord) -> Result<Self, DbError> {
        Ok(Self {
            source: if record.source == "message" {
                HitSource::Message
            } else {
                HitSource::Task
            },
            task_key: record.task_key,
            task_kind: record.task_kind.parse()?,
            title: record.title,
            at: record.at,
            author: record.author,
            run_number: record.run_number,
            text: record.text,
        })
    }
}

/// The hits for `query` (web search syntax) in the tasks and transcript messages of `project`,
/// archived chats included, ranked by relevance and then newest first, at most `limit`. The text
/// of a hit is complete: the caller masks secrets before it builds the excerpt ([`excerpt`]).
pub async fn search(
    executor: impl PgExecutor<'_>,
    project: ProjectId,
    query: &str,
    limit: i64,
) -> Result<Vec<HistoryHit>, DbError> {
    sqlx::query_as!(
        HitRecord,
        r#"
        WITH q AS (SELECT websearch_to_tsquery('english', $2) AS query)
        SELECT source AS "source!", task_key AS "task_key!", task_kind AS "task_kind!",
               title AS "title!", at AS "at!", author AS "author!", run_number, text AS "text!"
        FROM (
            SELECT 'message' AS source, t.key AS task_key, t.kind AS task_kind, t.title,
                   m.occurred_at AS at,
                   CASE m.kind
                       WHEN 'user' THEN COALESCE(m.author #>> '{human,displayName}',
                                                 m.author #>> '{agent,displayName}',
                                                 'Dark Factory')
                       ELSE p.display_name
                   END AS author,
                   r.number AS run_number, m.text, ts_rank(m.search, q.query) AS rank
            FROM transcript_messages m
            JOIN tasks t ON t.id = m.task_id
            JOIN runs r ON r.id = m.run_id
            JOIN personas p ON p.id = t.persona_id
            CROSS JOIN q
            WHERE t.project_id = $1 AND m.search @@ q.query
            UNION ALL
            SELECT 'task', t.key, t.kind, t.title, t.created_at,
                   COALESCE(t.created_by ->> 'display_name', 'Dark Factory'),
                   NULL::bigint,
                   CASE WHEN t.description = '' THEN t.title ELSE t.title || E'\n' || t.description END,
                   ts_rank(t.search, q.query)
            FROM tasks t
            CROSS JOIN q
            WHERE t.project_id = $1 AND t.search @@ q.query
        ) hits
        ORDER BY rank DESC, at DESC
        LIMIT $3
        "#,
        project.as_uuid(),
        query,
        limit
    )
    .fetch_all(executor)
    .await?
    .into_iter()
    .map(HistoryHit::try_from)
    .collect()
}

/// The part of `text` around the first match of `query`, cut at [`EXCERPT_BYTES`], with the matched
/// words in `[[` and `]]`. Pass the masked text: the excerpt is built from what it is given.
pub async fn excerpt(
    executor: impl PgExecutor<'_>,
    query: &str,
    text: &str,
) -> Result<String, DbError> {
    let headline = sqlx::query_scalar!(
        r#"
        SELECT ts_headline('english', left($2, 32768), websearch_to_tsquery('english', $1),
                           'StartSel=[[, StopSel=]], MaxFragments=1, MinWords=60, MaxWords=250')
               AS "headline!"
        "#,
        query,
        text
    )
    .fetch_one(executor)
    .await?;
    Ok(cut(headline, EXCERPT_BYTES))
}

/// `text` cut to at most `max` bytes at a character boundary.
fn cut(mut text: String, max: usize) -> String {
    if text.len() > max {
        let mut end = max;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
    text
}

/// Adds a newly stored runtime `event` to the message index: the visible text of a user message
/// as a row of its own, the text of an agent chunk appended to the row of its message. Other
/// events are not indexed. Call it only for an event that was stored new, so a re-delivered chunk
/// is not appended twice.
pub(crate) async fn index_event(
    tx: &mut Transaction<'_, Postgres>,
    task_id: TaskId,
    run_id: RunId,
    prepared: &PreparedEvent,
) -> Result<(), DbError> {
    match prepared.kind {
        KIND_USER_MESSAGE => index_user_message(tx, task_id, run_id, prepared).await,
        KIND_AGENT_MESSAGE_CHUNK => index_agent_chunk(tx, task_id, run_id, prepared).await,
        _ => Ok(()),
    }
}

async fn index_user_message(
    tx: &mut Transaction<'_, Postgres>,
    task_id: TaskId,
    run_id: RunId,
    prepared: &PreparedEvent,
) -> Result<(), DbError> {
    let message = prepared.payload.get("userMessage");
    let text = visible_text(message.and_then(|m| m.get("content")));
    if text.is_empty() {
        return Ok(());
    }
    let key = message
        .and_then(|m| m.get("promptId"))
        .and_then(Value::as_str)
        .filter(|key| !key.is_empty())
        .map_or_else(|| format!("seq-{}", prepared.seq), str::to_owned);
    let author = message.and_then(|m| m.get("author"));
    sqlx::query!(
        r#"
        INSERT INTO transcript_messages (task_id, run_id, kind, message_key, author, occurred_at, text)
        VALUES ($1, $2, 'user', $3, $4, $5, $6)
        ON CONFLICT (run_id, kind, message_key) DO NOTHING
        "#,
        task_id.as_uuid(),
        run_id.as_uuid(),
        key,
        author,
        prepared.occurred_at.to_sqlx(),
        text
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn index_agent_chunk(
    tx: &mut Transaction<'_, Postgres>,
    task_id: TaskId,
    run_id: RunId,
    prepared: &PreparedEvent,
) -> Result<(), DbError> {
    let chunk = prepared.payload.get("agentMessageChunk");
    let text = chunk
        .and_then(|c| c.pointer("/content/text/text"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    if text.is_empty() {
        return Ok(());
    }
    let key = chunk
        .and_then(|c| c.get("messageId"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    sqlx::query!(
        r#"
        INSERT INTO transcript_messages (task_id, run_id, kind, message_key, occurred_at, text)
        VALUES ($1, $2, 'agent', $3, $4, $5)
        ON CONFLICT (run_id, kind, message_key)
        DO UPDATE SET text = transcript_messages.text || excluded.text
        "#,
        task_id.as_uuid(),
        run_id.as_uuid(),
        key,
        prepared.occurred_at.to_sqlx(),
        text
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// The text of the visible text blocks of a `userMessage.content` array, one per line.
fn visible_text(content: Option<&Value>) -> String {
    let blocks = content
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    blocks
        .iter()
        .filter(|block| {
            !block
                .get("hidden")
                .and_then(Value::as_bool)
                .unwrap_or(false)
        })
        .filter_map(|block| block.pointer("/text/text").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests;
