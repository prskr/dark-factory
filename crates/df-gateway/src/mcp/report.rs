//! Call records on their way to the control plane (iter4-mcp-gateway design D9), sent with
//! `GatewayMcp.Report` by the shared [`BatchReporter`], like the usage records of the inference
//! endpoint.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use df_proto::gateway::v1 as pb;
use df_proto::gateway::v1::gateway_mcp_client::GatewayMcpClient;
use tokio::task::JoinSet;
use tonic::transport::Channel;

use crate::batch::{Batch, BatchReporter};
use crate::link::GrpcConnector;
use crate::metrics::Metrics;

/// Where finished calls put their record.
pub trait CallSink: Send + Sync {
    fn record(&self, record: pb::McpCallRecord);
}

/// The call records of the MCP endpoint.
pub struct Calls;

impl Batch for Calls {
    type Record = pb::McpCallRecord;
    const NAME: &'static str = "MCP call";

    async fn send(
        channel: Channel,
        pod: String,
        records: Vec<pb::McpCallRecord>,
    ) -> Result<(), tonic::Status> {
        GatewayMcpClient::new(channel)
            .report(pb::McpCallBatch {
                gateway_pod: pod,
                records,
            })
            .await
            .map(|_response| ())
    }

    fn dropped(metrics: &Metrics, count: u64) {
        metrics.mcp_calls_dropped(count);
    }
}

/// Where the token an OAuth upstream refused goes (design D9).
#[async_trait::async_trait]
pub trait CredentialRejector: Send + Sync {
    /// Tells the control plane that the upstream of `server_id` answered `401` to `token`. Never
    /// blocks the call: the report runs in the background.
    fn reject(&self, server_id: &str, token: &str);

    /// Lets the running reports finish for up to `grace` at shutdown, then aborts them.
    async fn shutdown(&self, _grace: Duration) {}
}

/// One attempt of a rejection report (connect and call) gives up after this long.
const ATTEMPT_TIMEOUT: Duration = Duration::from_secs(5);

/// Sends `GatewayMcp.RejectCredential` over the link the policy came on, with one retry. The
/// report tasks belong to the rejector: dropping it aborts them, [`Self::shutdown`] lets them
/// finish for a while first.
pub struct GrpcRejector {
    connector: Arc<dyn GrpcConnector>,
    control_plane: String,
    attempt_timeout: Duration,
    tasks: Mutex<JoinSet<()>>,
}

impl GrpcRejector {
    pub fn new(connector: Arc<dyn GrpcConnector>, control_plane: String) -> Self {
        Self {
            connector,
            control_plane,
            attempt_timeout: ATTEMPT_TIMEOUT,
            tasks: Mutex::new(JoinSet::new()),
        }
    }

    /// Shortens the time of one attempt.
    #[cfg(test)]
    fn with_attempt_timeout(mut self, timeout: Duration) -> Self {
        self.attempt_timeout = timeout;
        self
    }
}

#[async_trait::async_trait]
impl CredentialRejector for GrpcRejector {
    async fn shutdown(&self, grace: Duration) {
        // A poisoned lock still guards a valid `JoinSet`.
        let mut tasks =
            std::mem::take(&mut *self.tasks.lock().unwrap_or_else(PoisonError::into_inner));
        let drained =
            tokio::time::timeout(grace, async { while tasks.join_next().await.is_some() {} }).await;
        if drained.is_err() {
            tasks.abort_all();
        }
    }

    fn reject(&self, server_id: &str, token: &str) {
        let (connector, control_plane) = (self.connector.clone(), self.control_plane.clone());
        let timeout = self.attempt_timeout;
        let request = pb::RejectMcpCredentialRequest {
            server_id: server_id.to_owned(),
            rejected: token.to_owned(),
        };
        let mut tasks = self.tasks.lock().unwrap_or_else(PoisonError::into_inner);
        // Finished reports are collected, so the set does not grow.
        while tasks.try_join_next().is_some() {}
        tasks.spawn(async move {
            for attempt in 1..=2 {
                let attempt_result = tokio::time::timeout(timeout, async {
                    let channel = connector
                        .connect(&control_plane)
                        .await
                        .map_err(|error| error.to_string())?;
                    GatewayMcpClient::new(channel)
                        .reject_credential(request.clone())
                        .await
                        .map_err(|status| status.to_string())
                })
                .await;
                let sent = attempt_result.unwrap_or_else(|_elapsed| Err("timed out".to_owned()));
                match sent {
                    Ok(_response) => return,
                    // The text never holds the token: it comes from the transport or the status.
                    Err(error) if attempt == 2 => {
                        tracing::warn!(%error, server = %request.server_id, "a rejected MCP credential could not be reported");
                    }
                    Err(_transient) => tokio::time::sleep(Duration::from_millis(500)).await,
                }
            }
        });
    }
}

/// Buffers call records and reports them to the control plane.
pub type CallReporter = BatchReporter<Calls>;

impl CallSink for CallReporter {
    fn record(&self, record: pb::McpCallRecord) {
        self.push(record);
    }
}

#[cfg(test)]
mod tests;
