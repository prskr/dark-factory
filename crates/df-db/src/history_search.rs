//! Full-text search over the tasks and transcript items of one project
//! (`specs/history-search/spec.md`, design D10).
//!
//! `transcript_items.text` holds the visible text of a user message and the text of an agent
//! message, drafts and interrupted messages included; its generated `search` column is the
//! index, so no write path maintains it. Only the first 32,768 characters of a text are indexed
//! (see the migration), the stored text is complete.

use df_core::{ProjectId, TaskKind};
use jiff::Timestamp;
use sqlx::PgExecutor;

use crate::pool::DbError;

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

/// The hits for `query` (web search syntax) in the tasks and transcript items of `project`,
/// archived chats included, ranked by relevance and then newest first, at most `limit`. Deleted
/// tasks and chats are excluded, also before their content is purged (`task-retention` D9). The
/// text of a hit is complete: the caller masks secrets before it builds the excerpt ([`excerpt`]).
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
                   i.occurred_at AS at,
                   CASE i.kind
                       WHEN 'user_message' THEN COALESCE(i.payload #>> '{userMessage,author,human,displayName}',
                                                         i.payload #>> '{userMessage,author,agent,displayName}',
                                                         'Dark Factory')
                       ELSE p.display_name
                   END AS author,
                   r.number AS run_number, i.text, ts_rank(i.search, q.query) AS rank
            FROM transcript_items i
            JOIN tasks t ON t.id = i.task_id
            JOIN runs r ON r.id = i.run_id
            JOIN personas p ON p.id = t.persona_id
            CROSS JOIN q
            WHERE t.project_id = $1 AND t.deleted_at IS NULL AND i.search @@ q.query
            UNION ALL
            SELECT 'task', t.key, t.kind, t.title, t.created_at,
                   COALESCE(t.created_by ->> 'display_name', 'Dark Factory'),
                   NULL::bigint,
                   CASE WHEN t.description = '' THEN t.title ELSE t.title || E'\n' || t.description END,
                   ts_rank(t.search, q.query)
            FROM tasks t
            CROSS JOIN q
            WHERE t.project_id = $1 AND t.deleted_at IS NULL AND t.search @@ q.query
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

#[cfg(test)]
mod tests;
