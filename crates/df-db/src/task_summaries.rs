//! The stored minion summary of a task (better-continuation-summary design D6).

use df_core::TaskId;
use sqlx::PgExecutor;

use crate::pool::DbError;

/// The stored summary of a task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskSummary {
    /// The highest transcript item id the text covers.
    pub covers_through: i64,
    pub text: String,
}

/// The stored summary of `task_id`, if it has one.
pub async fn get(
    executor: impl PgExecutor<'_>,
    task_id: TaskId,
) -> Result<Option<TaskSummary>, DbError> {
    Ok(sqlx::query_as!(
        TaskSummary,
        "SELECT covers_through, text FROM task_summaries WHERE task_id = $1",
        task_id.as_uuid()
    )
    .fetch_optional(executor)
    .await?)
}

/// Stores `text` as the summary of `task_id` up to `covers_through`, unless the stored summary
/// covers as much or more: an older attempt never overwrites a newer one. Returns whether the row
/// changed.
pub async fn upsert(
    executor: impl PgExecutor<'_>,
    task_id: TaskId,
    covers_through: i64,
    text: &str,
) -> Result<bool, DbError> {
    let result = sqlx::query!(
        "INSERT INTO task_summaries (task_id, covers_through, text) VALUES ($1, $2, $3)
         ON CONFLICT (task_id) DO UPDATE
         SET covers_through = EXCLUDED.covers_through, text = EXCLUDED.text, updated_at = now()
         WHERE task_summaries.covers_through < EXCLUDED.covers_through",
        task_id.as_uuid(),
        covers_through,
        text
    )
    .execute(executor)
    .await?;
    Ok(result.rows_affected() > 0)
}

#[cfg(test)]
mod tests;
