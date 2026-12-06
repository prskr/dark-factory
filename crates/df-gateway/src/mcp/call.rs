//! `tools/call`: checks the run's enabled servers, forwards the call with the server's
//! credential and records the outcome (iter4-mcp-gateway design D5, D6).

use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use df_core::mcp::{McpCallOutcome, split_tool_name};
use df_proto::gateway::v1 as pb;
use hyper::StatusCode;
use serde_json::{Value, json};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

use super::client::{ClientError, Reply, SessionKey};
use super::jsonrpc::{json_response, rpc_result, tool_error};
use super::record::Pending;
use super::target::Target;
use super::{Mcp, Response, empty};
use crate::policy::{Policy, Sandbox};

/// Time one upstream call may take.
const CALL_TIMEOUT: Duration = Duration::from_secs(120);
/// Calls in progress per run and gateway pod.
pub(super) const MAX_CONCURRENT_CALLS: usize = 8;

/// A registered cancellation entry, removed when the call ends.
struct Registered<'a> {
    mcp: &'a Mcp,
    key: (String, String),
}

impl Drop for Registered<'_> {
    fn drop(&mut self) {
        if let Ok(mut cancels) = self.mcp.cancels.lock() {
            cancels.remove(&self.key);
        }
    }
}

impl Mcp {
    pub(super) async fn tools_call(
        &self,
        policy: &Policy,
        source: IpAddr,
        sandbox: &Sandbox,
        id: &Value,
        params: &Value,
        request_bytes: u64,
    ) -> Response {
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let (server_name, tool) = split_tool_name(name)
            .filter(|(_, tool)| !tool.is_empty())
            .unwrap_or(("", name));
        let pending = Pending::start(
            &self.sink,
            &sandbox.run_id,
            server_name,
            tool,
            request_bytes,
        );
        let Some(server) = policy.mcp_server(source, server_name) else {
            return answer(
                id,
                pending,
                McpCallOutcome::Rejected,
                tool_error(&format!("tool {name} is not available in this run")),
            );
        };
        let slot = self.slot(&sandbox.run_id);
        let Ok(_permit) = slot.try_acquire_owned() else {
            return answer(
                id,
                pending,
                McpCallOutcome::Rejected,
                tool_error("too many concurrent calls"),
            );
        };
        if server.needs_authorization {
            return self.not_authorized(server, id, pending);
        }
        let credential = policy.provider_credential(&server.credential_ref);
        let target = match Target::from_proto(server, credential, self.client.allows_plain_http()) {
            Ok(target) => target,
            Err(error) => {
                tracing::warn!(run_id = %sandbox.run_id, server = server_name, ?error, "MCP server unusable");
                return answer(
                    id,
                    pending,
                    McpCallOutcome::UpstreamError,
                    tool_error(&ClientError::Target(error).message()),
                );
            }
        };
        let cancel = CancellationToken::new();
        let _registered = self.register(&sandbox.run_id, id, &cancel);
        let key = SessionKey {
            run_id: sandbox.run_id.clone(),
            server_id: server.id.clone(),
        };
        let arguments = params
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| json!({}));
        let call = self
            .client
            .call_tool(&key, &target, tool, arguments, &cancel);
        match tokio::time::timeout(CALL_TIMEOUT, call).await {
            Err(_elapsed) => answer(
                id,
                pending,
                McpCallOutcome::Timeout,
                tool_error(&ClientError::TimedOut.message()),
            ),
            Ok(Ok(Reply::Result(result))) => {
                let failed = result.get("isError").and_then(Value::as_bool) == Some(true);
                let outcome = if failed {
                    McpCallOutcome::ToolError
                } else {
                    McpCallOutcome::Ok
                };
                answer(id, pending, outcome, result)
            }
            Ok(Ok(Reply::Error(error))) => {
                let message = error
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("upstream error");
                answer(id, pending, McpCallOutcome::ToolError, tool_error(message))
            }
            Ok(Err(ClientError::Cancelled)) => {
                pending.finish(McpCallOutcome::Cancelled, 0);
                empty(StatusCode::ACCEPTED)
            }
            Ok(Err(error)) => {
                self.report_if_rejected(server, &target, error);
                let message = tool_error(&error_message(server, error));
                answer(id, pending, error_outcome(error), message)
            }
        }
    }

    /// The answer for a server whose OAuth credential needs a board member: there is no
    /// credential to send, so its upstream sessions end without `DELETE` (no token to send it
    /// with) and the upstream is not contacted.
    fn not_authorized(&self, server: &pb::McpServer, id: &Value, pending: Pending) -> Response {
        self.client.end_server_sessions(&server.id);
        answer(
            id,
            pending,
            McpCallOutcome::NotAuthorized,
            tool_error(&not_authorized_message(&server.name)),
        )
    }

    /// A `401` from an OAuth server reports the refused token (design D9); a `403` or a static
    /// credential does not.
    fn report_if_rejected(&self, server: &pb::McpServer, target: &Target, error: ClientError) {
        if server.oauth && matches!(error, ClientError::Status(401)) {
            self.report_rejected(&server.id, target);
        }
    }

    pub(super) fn slot(&self, run_id: &str) -> Arc<Semaphore> {
        let Ok(mut slots) = self.slots.lock() else {
            return Arc::new(Semaphore::new(MAX_CONCURRENT_CALLS));
        };
        slots
            .entry(run_id.to_owned())
            .or_insert_with(|| Arc::new(Semaphore::new(MAX_CONCURRENT_CALLS)))
            .clone()
    }

    fn register(&self, run_id: &str, id: &Value, token: &CancellationToken) -> Registered<'_> {
        let key = (run_id.to_owned(), id.to_string());
        if let Ok(mut cancels) = self.cancels.lock() {
            cancels.insert(key.clone(), token.clone());
        }
        Registered { mcp: self, key }
    }
}

/// The outcome recorded for a call that failed with `error`.
fn error_outcome(error: ClientError) -> McpCallOutcome {
    match error {
        ClientError::TimedOut => McpCallOutcome::Timeout,
        ClientError::TooLarge => McpCallOutcome::TooLarge,
        _ => McpCallOutcome::UpstreamError,
    }
}

/// What an agent is told of `error`: the token of an OAuth server is renewed by the control plane,
/// so its `401` says to call again.
fn error_message(server: &pb::McpServer, error: ClientError) -> String {
    match error {
        ClientError::Status(401) if server.oauth => RENEWAL_MESSAGE.to_owned(),
        other => other.message(),
    }
}

/// What an agent is told when the upstream of an OAuth server refused the access token (`401`).
const RENEWAL_MESSAGE: &str = "upstream refused the credential (401); Dark Factory renews it if it can, call again in a minute";

/// What an agent is told while the OAuth credential of server `name` has no usable grant.
pub(super) fn not_authorized_message(name: &str) -> String {
    format!("MCP server `{name}` needs a board member to connect its credential again")
}

/// The JSON-RPC answer with `result`, reported with `outcome`.
fn answer(id: &Value, pending: Pending, outcome: McpCallOutcome, result: Value) -> Response {
    let message = rpc_result(id, result);
    pending.finish(outcome, message.to_string().len() as u64);
    json_response(StatusCode::OK, &[], &message)
}
