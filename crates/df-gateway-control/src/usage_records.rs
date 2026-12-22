//! `GatewayUsage`: the control plane side of usage reports (iter3-inference-gateway design D4).

use std::sync::Arc;

use df_db::PgPool;
use df_db::model_usage::{
    Inserted, MinionCaller, UsageCaller, UsageRecord, insert_usage, run_metric_labels,
};
use df_proto::gateway::v1 as pb;
use df_proto::gateway::v1::gateway_usage_server::GatewayUsage;
use df_proto::time;
use tonic::{Request, Response, Status};
use uuid::Uuid;

use df_gateway::convert;

/// Counts the tokens of stored usage records (`df.agent.tokens` for runs, `df.minion.tokens` for
/// the factory minion). A trait, so the binary decides which metrics registry it records into.
pub trait TokenCounter: Send + Sync {
    /// `counts` pair a token type (`input`, `output`, `cache_read`, `cache_write`) with its count.
    fn record_tokens(
        &self,
        project: &str,
        persona: &str,
        model: &str,
        counts: [(&'static str, u64); 4],
    );

    /// Like [`Self::record_tokens`] for a request of the minion `job`.
    fn record_minion_tokens(&self, job: &str, model: &str, counts: [(&'static str, u64); 4]);
}

/// Serves `Report` from the database.
pub struct UsageRecords {
    pool: PgPool,
    tokens: Arc<dyn TokenCounter>,
}

impl UsageRecords {
    pub fn new(pool: PgPool, tokens: Arc<dyn TokenCounter>) -> Self {
        Self { pool, tokens }
    }
}

#[tonic::async_trait]
impl GatewayUsage for UsageRecords {
    async fn report(
        &self,
        request: Request<pb::UsageBatch>,
    ) -> Result<Response<pb::ReportUsageResponse>, Status> {
        let batch = request.into_inner();
        let mut to_count = Vec::new();
        for message in batch.records {
            let Some(record) = stored(&message) else {
                tracing::warn!(gateway = %batch.gateway_pod, request_id = %message.request_id, "usage record dropped: invalid");
                continue;
            };
            match insert_usage(&self.pool, &record).await {
                Ok(Inserted::New) => {
                    // Only new rows count: a retried report must not count twice.
                    if record.usage_known {
                        to_count.push(record);
                    }
                }
                // A deleted task takes no usage; logged in df-db (task-retention D4).
                Ok(Inserted::Duplicate | Inserted::DeletedTask) => {}
                Ok(Inserted::UnknownRun) => {
                    tracing::warn!(request_id = %record.request_id, "usage record dropped: unknown run");
                }
                Err(error) => {
                    tracing::warn!(%error, "storing usage records failed");
                    return Err(Status::unavailable("usage records not stored"));
                }
            }
        }
        // Count after all inserts: a slow label lookup must not delay the persistence of
        // further records in the batch (design D3, review finding).
        for record in &to_count {
            self.count(record).await;
        }
        Ok(Response::new(pb::ReportUsageResponse {}))
    }
}

impl UsageRecords {
    async fn count(&self, record: &UsageRecord) {
        let model = record.model.as_deref().unwrap_or_default();
        let counts = [
            ("input", record.input_tokens),
            ("output", record.output_tokens),
            ("cache_read", record.cache_read_tokens),
            ("cache_write", record.cache_write_tokens),
        ]
        .map(|(kind, count)| (kind, u64::try_from(count).unwrap_or(0)));
        match &record.caller {
            UsageCaller::Run(run_id) => match run_metric_labels(&self.pool, *run_id).await {
                Ok(Some((project, persona))) => {
                    self.tokens.record_tokens(&project, &persona, model, counts);
                }
                Ok(None) => {
                    tracing::warn!(
                        request_id = %record.request_id,
                        run_id = %run_id,
                        "tokens not counted: run deleted before label resolution"
                    );
                }
                Err(error) => {
                    tracing::warn!(
                        %error,
                        request_id = %record.request_id,
                        run_id = %run_id,
                        "tokens not counted: label resolution failed"
                    );
                }
            },
            UsageCaller::Minion(minion) => {
                self.tokens.record_minion_tokens(&minion.job, model, counts);
            }
        }
    }
}

/// The caller of a record: the run, or the minion job. `None` if it has both or neither, or an id
/// does not parse. An ID of a project, task or persona that is not a UUID is invalid too; one that
/// is a UUID of nothing is stored as `NULL` by `df-db`.
fn caller(message: &pb::UsageRecord) -> Option<UsageCaller> {
    let optional = |id: &str| -> Option<Option<Uuid>> {
        if id.is_empty() {
            Some(None)
        } else {
            Uuid::parse_str(id).ok().map(Some)
        }
    };
    match (&message.minion, message.run_id.is_empty()) {
        (None, false) => Some(UsageCaller::Run(Uuid::parse_str(&message.run_id).ok()?)),
        (Some(minion), true) if !minion.job.is_empty() => Some(UsageCaller::Minion(MinionCaller {
            job: minion.job.clone(),
            project_id: optional(&minion.project_id)?,
            task_id: optional(&minion.task_id)?,
            persona_id: optional(&minion.persona_id)?,
        })),
        _ => None,
    }
}

/// The record to store; `None` if an id or the wire API does not parse.
fn stored(message: &pb::UsageRecord) -> Option<UsageRecord> {
    let wire_api = convert::wire_api_from_proto(message.wire_api)?;
    let count = |value: u64| i64::try_from(value).unwrap_or(i64::MAX);
    let at = message.at.as_ref();
    Some(UsageRecord {
        request_id: Uuid::parse_str(&message.request_id).ok()?,
        caller: caller(message)?,
        recorded_at: at
            .and_then(time::from_proto)
            .unwrap_or_else(jiff::Timestamp::now),
        model: Some(message.model.clone()).filter(|model| !model.is_empty()),
        wire_api,
        upstream_status: Some(message.upstream_status)
            .filter(|status| *status != 0)
            .and_then(|status| i32::try_from(status).ok()),
        usage_known: message.usage_known,
        input_tokens: count(message.input_tokens),
        output_tokens: count(message.output_tokens),
        cache_read_tokens: count(message.cache_read_tokens),
        cache_write_tokens: count(message.cache_write_tokens),
    })
}

#[cfg(test)]
mod tests;
