//! `GatewayMcp`: the control plane side of call reports (iter4-mcp-gateway design D9).

use std::sync::Arc;

use df_core::{CredentialKind, CredentialTokens};
use df_db::catalog::get_credential_ref;
use df_db::mcp_servers::{McpCallRecord, get_mcp_server, insert_mcp_call};
use df_db::model_usage::Inserted;
use df_db::{Notification, PgPool, publish};
use df_proto::gateway::v1 as pb;
use df_proto::gateway::v1::gateway_mcp_server::GatewayMcp;
use df_proto::time;
use secrecy::SecretString;
use tonic::{Request, Response, Status};
use uuid::Uuid;

use df_gateway::convert;

/// Serves `Report` from the database and `RejectCredential` through the credential's tokens.
pub struct McpCalls {
    pool: PgPool,
    tokens: Arc<dyn CredentialTokens>,
}

impl McpCalls {
    pub fn new(pool: PgPool, tokens: Arc<dyn CredentialTokens>) -> Self {
        Self { pool, tokens }
    }
}

#[tonic::async_trait]
impl GatewayMcp for McpCalls {
    /// The upstream of an OAuth server refused `rejected` (design D10): the grant is refreshed
    /// once if it still holds that token, then every gateway gets a new snapshot. A server that
    /// is unknown or has no OAuth credential is ignored; the log names the server id only.
    async fn reject_credential(
        &self,
        request: Request<pb::RejectMcpCredentialRequest>,
    ) -> Result<Response<pb::RejectMcpCredentialResponse>, Status> {
        let request = request.into_inner();
        let unavailable = |error: df_db::DbError| {
            tracing::warn!(%error, "a rejected MCP credential could not be handled");
            Status::unavailable("rejection not handled")
        };
        let server = match Uuid::parse_str(&request.server_id) {
            Ok(id) => get_mcp_server(&self.pool, id).await.map_err(unavailable)?,
            Err(_invalid) => None,
        };
        let credential = match &server {
            Some(server) => get_credential_ref(&self.pool, server.input.credential_ref_id)
                .await
                .map_err(unavailable)?,
            None => None,
        };
        match credential {
            Some(credential) if matches!(credential.kind, CredentialKind::OAuth { .. }) => {
                let rejected = SecretString::from(request.rejected);
                self.tokens.reject(&credential, &rejected).await;
                publish(&self.pool, &Notification::EgressPolicy)
                    .await
                    .map_err(unavailable)?;
            }
            _ => {
                tracing::warn!(server = %request.server_id, "a rejected credential was reported for an MCP server without OAuth credential; ignored");
            }
        }
        Ok(Response::new(pb::RejectMcpCredentialResponse {}))
    }

    async fn report(
        &self,
        request: Request<pb::McpCallBatch>,
    ) -> Result<Response<pb::ReportMcpCallsResponse>, Status> {
        let batch = request.into_inner();
        for message in batch.records {
            let Some(record) = stored(&message) else {
                tracing::warn!(gateway = %batch.gateway_pod, call_id = %message.call_id, "MCP call record dropped: invalid");
                continue;
            };
            match insert_mcp_call(&self.pool, &record).await {
                // A deleted task takes no new records; logged in df-db (task-retention D9).
                Ok(Inserted::New | Inserted::Duplicate | Inserted::DeletedTask) => {}
                Ok(Inserted::UnknownRun) => {
                    tracing::warn!(run_id = %record.run_id, call_id = %record.call_id, "MCP call record dropped: unknown run");
                }
                Err(error) => {
                    tracing::warn!(%error, "storing MCP call records failed");
                    return Err(Status::unavailable("MCP call records not stored"));
                }
            }
        }
        Ok(Response::new(pb::ReportMcpCallsResponse {}))
    }
}

/// The record to store; `None` if an id or the outcome does not parse.
fn stored(message: &pb::McpCallRecord) -> Option<McpCallRecord> {
    let count = |value: u64| i64::try_from(value).unwrap_or(i64::MAX);
    Some(McpCallRecord {
        call_id: Uuid::parse_str(&message.call_id).ok()?,
        run_id: Uuid::parse_str(&message.run_id).ok()?,
        server_name: message.server_name.clone(),
        tool: message.tool.clone(),
        outcome: convert::mcp_outcome_from_proto(message.outcome)?,
        started_at: message
            .started_at
            .as_ref()
            .and_then(time::from_proto)
            .unwrap_or_else(jiff::Timestamp::now),
        duration_ms: count(message.duration_ms),
        request_bytes: count(message.request_bytes),
        response_bytes: count(message.response_bytes),
    })
}
