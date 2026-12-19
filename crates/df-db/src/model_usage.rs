//! Token usage per model request, as reported by the gateways (iter3-inference-gateway design D4,
//! D5; factory-minion design D9). One row per request; the request id makes a retried report
//! idempotent.

use df_core::TaskId;
use df_core::model_provider::WireApi;
use jiff::Timestamp;
use jiff_sqlx::ToSqlx;
use sqlx::PgPool;
use uuid::Uuid;

use crate::pool::DbError;
use crate::task_views::ModelUsage;

/// Who made the request: a run, or the factory minion for one of its jobs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UsageCaller {
    Run(Uuid),
    Minion(MinionCaller),
}

/// The minion job behind a request and what it belongs to. A reference to something that no
/// longer exists is stored as `NULL`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MinionCaller {
    /// `task-title`, `persona-description`, `skill-description` or `continuation-summary`.
    pub job: String,
    pub project_id: Option<Uuid>,
    pub task_id: Option<Uuid>,
    pub persona_id: Option<Uuid>,
}

/// A usage record as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageRecord {
    /// Chosen by the gateway (`UUIDv7`).
    pub request_id: Uuid,
    pub caller: UsageCaller,
    pub recorded_at: Timestamp,
    /// The model named in the response; `None` if unknown.
    pub model: Option<String>,
    pub wire_api: WireApi,
    /// Status of the upstream response; `None` if there was none.
    pub upstream_status: Option<i32>,
    /// False if the response carried no usage; the counts are then 0.
    pub usage_known: bool,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
}

/// What storing a record did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Inserted {
    /// The record is new.
    New,
    /// A record with this request id was stored before.
    Duplicate,
    /// The run does not exist; nothing was stored.
    UnknownRun,
}

/// Stores `record` unless its request id is already stored. A record is stored for a run in any
/// state: usage may arrive after the run ended.
pub async fn insert_usage(pool: &PgPool, record: &UsageRecord) -> Result<Inserted, DbError> {
    let inserted = match &record.caller {
        UsageCaller::Run(run_id) => insert_run_usage(pool, record, *run_id).await?,
        UsageCaller::Minion(minion) => insert_minion_usage(pool, record, minion).await?,
    };
    if inserted > 0 {
        return Ok(Inserted::New);
    }
    let UsageCaller::Run(run_id) = record.caller else {
        return Ok(Inserted::Duplicate);
    };
    let run_exists = sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM runs WHERE id = $1) AS "exists!""#,
        run_id
    )
    .fetch_one(pool)
    .await?;
    Ok(if run_exists {
        Inserted::Duplicate
    } else {
        Inserted::UnknownRun
    })
}

/// The project key and persona handle of a run, for metric attributes. `None` when the run does
/// not exist (it was deleted between the usage insert and this lookup).
pub async fn run_metric_labels(
    pool: &PgPool,
    run_id: Uuid,
) -> Result<Option<(String, String)>, DbError> {
    let row = sqlx::query!(
        r#"SELECT p.key AS "project_key!", pe.handle AS "persona_handle!"
           FROM runs r
           JOIN tasks t ON t.id = r.task_id
           JOIN projects p ON p.id = t.project_id
           JOIN personas pe ON pe.id = t.persona_id
           WHERE r.id = $1"#,
        run_id
    )
    .fetch_optional(pool)
    .await?;
    Ok(row.map(|row| (row.project_key, row.persona_handle)))
}

async fn insert_run_usage(
    pool: &PgPool,
    record: &UsageRecord,
    run_id: Uuid,
) -> Result<u64, DbError> {
    Ok(sqlx::query!(
        "INSERT INTO model_usage (request_id, run_id, recorded_at, model, wire_api, upstream_status, \
            input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, usage_known) \
         SELECT $1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11 \
         WHERE EXISTS (SELECT 1 FROM runs WHERE id = $2) \
         ON CONFLICT (request_id) DO NOTHING",
        record.request_id,
        run_id,
        record.recorded_at.to_sqlx(),
        record.model.as_deref(),
        record.wire_api.as_str(),
        record.upstream_status,
        record.input_tokens,
        record.output_tokens,
        record.cache_read_tokens,
        record.cache_write_tokens,
        record.usage_known,
    )
    .execute(pool)
    .await?
    .rows_affected())
}

/// The references are looked up, so one that is gone is stored as `NULL`.
async fn insert_minion_usage(
    pool: &PgPool,
    record: &UsageRecord,
    minion: &MinionCaller,
) -> Result<u64, DbError> {
    Ok(sqlx::query!(
        "INSERT INTO model_usage (request_id, caller_kind, minion_job, project_id, task_id, persona_id, \
            recorded_at, model, wire_api, upstream_status, input_tokens, output_tokens, \
            cache_read_tokens, cache_write_tokens, usage_known) \
         VALUES ($1, 'minion', $2, \
            (SELECT id FROM projects WHERE id = $3), (SELECT id FROM tasks WHERE id = $4), \
            (SELECT id FROM personas WHERE id = $5), $6, $7, $8, $9, $10, $11, $12, $13, $14) \
         ON CONFLICT (request_id) DO NOTHING",
        record.request_id,
        minion.job,
        minion.project_id,
        minion.task_id,
        minion.persona_id,
        record.recorded_at.to_sqlx(),
        record.model.as_deref(),
        record.wire_api.as_str(),
        record.upstream_status,
        record.input_tokens,
        record.output_tokens,
        record.cache_read_tokens,
        record.cache_write_tokens,
        record.usage_known,
    )
    .execute(pool)
    .await?
    .rows_affected())
}

/// The minion's usage for one task: tokens per model of the requests with known usage, and the
/// number of requests without.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MinionTaskUsage {
    pub usage: Vec<ModelUsage>,
    pub unknown_usage_requests: i64,
}

/// The factory minion's usage for `task_id`, summed per model.
pub async fn minion_usage_of_task(
    pool: &PgPool,
    task_id: TaskId,
) -> Result<MinionTaskUsage, DbError> {
    let rows = sqlx::query!(
        r#"
        SELECT COALESCE(model, 'unknown') AS "model_id!",
               COALESCE(SUM(input_tokens), 0)::bigint AS "input_tokens!",
               COALESCE(SUM(output_tokens), 0)::bigint AS "output_tokens!",
               COALESCE(SUM(cache_read_tokens), 0)::bigint AS "cache_read_tokens!",
               COALESCE(SUM(cache_write_tokens), 0)::bigint AS "cache_write_tokens!"
        FROM model_usage
        WHERE caller_kind = 'minion' AND task_id = $1 AND usage_known
        GROUP BY model ORDER BY 1
        "#,
        task_id.as_uuid()
    )
    .fetch_all(pool)
    .await?;
    let unknown_usage_requests = sqlx::query_scalar!(
        r#"SELECT count(*) AS "count!" FROM model_usage
           WHERE caller_kind = 'minion' AND task_id = $1 AND NOT usage_known"#,
        task_id.as_uuid()
    )
    .fetch_one(pool)
    .await?;
    Ok(MinionTaskUsage {
        usage: rows
            .into_iter()
            .map(|row| ModelUsage {
                model_id: row.model_id,
                input_tokens: row.input_tokens,
                output_tokens: row.output_tokens,
                cache_read_tokens: row.cache_read_tokens,
                cache_write_tokens: row.cache_write_tokens,
            })
            .collect(),
        unknown_usage_requests,
    })
}

#[cfg(test)]
mod tests;
