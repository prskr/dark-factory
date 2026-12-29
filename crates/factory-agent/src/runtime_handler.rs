//! Runtime handler backing `/run/factory/runtime.sock` for the factory tools (MCP).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use df_proto::agent::v1::{
    AgentMessage, ToolCallRequest, ToolCallResult, ToolDescriptor, agent_message,
};
use df_proto::transcript::v1::ContentBlock;
use tokio::sync::{Mutex, mpsc, oneshot};
use uuid::Uuid;

use crate::artifact_path::prepare_write_artifact;
use crate::jobs::Jobs;
use crate::runtime_socket::RuntimeHandler;

/// Upper bound for a factory tool call to be answered by the control plane.
pub(crate) const TOOL_CALL_TIMEOUT: Duration = Duration::from_mins(30);

/// The Dark Factory tool calls of the harness that wait for the control plane's result, and
/// whether the turn was interrupted: one lock covers both, so a call registered while the turn
/// is interrupted is cancelled, never left waiting.
#[derive(Debug, Default)]
pub struct OpenToolCalls {
    calls: HashMap<String, oneshot::Sender<ToolCallResult>>,
    /// Who interrupted the running turn, until the turn ends.
    interrupted_by: Option<String>,
}

/// Shared handle on [`OpenToolCalls`].
pub type SharedToolCalls = Arc<Mutex<OpenToolCalls>>;

impl OpenToolCalls {
    /// Takes the call `call_id` if it still waits; a late result finds none.
    pub fn take(&mut self, call_id: &str) -> Option<oneshot::Sender<ToolCallResult>> {
        self.calls.remove(call_id)
    }

    /// Interrupts the turn: completes every waiting call as cancelled and cancels the calls
    /// registered until [`Self::end_interrupt`].
    pub fn interrupt(&mut self, by: &str) {
        for (call_id, tx) in std::mem::take(&mut self.calls) {
            tx.send(cancelled_result(call_id, by)).ok(); // the harness may have given up
        }
        self.interrupted_by = Some(by.to_string());
    }

    /// The turn is over: new calls wait for the control plane again.
    pub fn end_interrupt(&mut self) {
        self.interrupted_by = None;
    }
}

/// The result of a call that an interrupt cancelled.
pub fn cancelled_result(call_id: String, by: &str) -> ToolCallResult {
    ToolCallResult {
        call_id,
        is_error: true,
        content: vec![ContentBlock::text(format!("Interrupted by {by}"))],
        ..Default::default()
    }
}

/// Runtime handler backing `/run/factory/runtime.sock` for the factory tools (MCP).
pub struct DriverRuntimeHandler {
    tools: Vec<ToolDescriptor>,
    outbound_tx: mpsc::Sender<AgentMessage>,
    pending_tool_calls: SharedToolCalls,
    /// Directories `write_artifact` may read files from: the workspace, `/tmp` and a mounted
    /// shared directory.
    artifact_roots: Vec<PathBuf>,
    /// Executes `run_job` and `cancel_job`; set once the harness is about to start.
    jobs: Arc<OnceLock<Jobs>>,
}

impl DriverRuntimeHandler {
    pub fn new(
        tools: Vec<ToolDescriptor>,
        outbound_tx: mpsc::Sender<AgentMessage>,
        pending_tool_calls: SharedToolCalls,
        artifact_roots: Vec<PathBuf>,
        jobs: Arc<OnceLock<Jobs>>,
    ) -> Self {
        Self {
            tools,
            outbound_tx,
            pending_tool_calls,
            artifact_roots,
            jobs,
        }
    }

    /// Answers a job tool here, in the sandbox: the control plane never sees the call. `None` for
    /// every other tool.
    async fn call_job_tool(&self, name: &str, arguments_json: &str) -> Option<ToolCallResult> {
        if !matches!(name, "run_job" | "cancel_job") {
            return None;
        }
        // No harness, no caller: the socket is bound before the registry is set.
        let jobs = self.jobs.get()?;
        if let Some(by) = &self.pending_tool_calls.lock().await.interrupted_by {
            return Some(cancelled_result(Uuid::now_v7().to_string(), by));
        }
        Some(if name == "run_job" {
            jobs.run_job(arguments_json)
        } else {
            jobs.cancel_job(arguments_json).await
        })
    }
}

#[tonic::async_trait]
impl RuntimeHandler for DriverRuntimeHandler {
    async fn handle_mcp_list_tools(&self) -> Vec<ToolDescriptor> {
        self.tools.clone()
    }

    async fn handle_mcp_call_tool(
        &self,
        name: &str,
        arguments_json: &str,
    ) -> Result<ToolCallResult, String> {
        if let Some(result) = self.call_job_tool(name, arguments_json).await {
            return Ok(result);
        }
        let (arguments_json, attachment) = if name == "write_artifact" {
            let prepared = prepare_write_artifact(&self.artifact_roots, arguments_json).await?;
            (prepared.arguments_json, prepared.attachment)
        } else {
            (arguments_json.to_string(), None)
        };
        let call_id = Uuid::now_v7().to_string();
        let (tx, rx) = oneshot::channel();

        {
            let mut open = self.pending_tool_calls.lock().await;
            if let Some(by) = &open.interrupted_by {
                // The turn is being cancelled: nothing goes to the control plane.
                return Ok(cancelled_result(call_id, by));
            }
            open.calls.insert(call_id.clone(), tx);
        }

        let req = ToolCallRequest {
            call_id: call_id.clone(),
            tool_name: name.to_string(),
            arguments_json,
            attachment: attachment.unwrap_or_default().into(),
        };

        let msg = AgentMessage {
            seq: 0,
            body: Some(agent_message::Body::ToolCallRequest(req)),
        };

        if self.outbound_tx.send(msg).await.is_err() {
            self.pending_tool_calls.lock().await.take(&call_id);
            return Err("outbound channel closed".to_string());
        }

        // `end_run_after_turn` is recorded by the inbound loop before the result is delivered here
        if let Ok(result) = tokio::time::timeout(TOOL_CALL_TIMEOUT, rx).await {
            result.map_err(|_closed| "tool call was dropped or aborted".to_string())
        } else {
            self.pending_tool_calls.lock().await.take(&call_id);
            Err(format!("tool call timed out after {TOOL_CALL_TIMEOUT:?}"))
        }
    }

    async fn handle_git_sign(&self, payload: &[u8]) -> Result<String, String> {
        crate::sign_relay::request_signature(
            &self.outbound_tx,
            payload,
            crate::sign_relay::SIGN_TIMEOUT,
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn write_artifact_from_a_file_reaches_the_control_plane_as_an_attachment() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("login.png");
        std::fs::write(&file, b"\x89PNG\r\n\x1a\n").unwrap();
        let (tx, mut rx) = mpsc::channel(4);
        let handler = Arc::new(DriverRuntimeHandler::new(
            Vec::new(),
            tx,
            Arc::new(Mutex::new(OpenToolCalls::default())),
            vec![tmp.path().to_path_buf()],
            Arc::default(),
        ));
        let args = serde_json::json!({ "name": "login.png", "path": file }).to_string();

        // The call waits for an answer that never comes: only the sent request matters.
        let call = tokio::spawn({
            let handler = Arc::clone(&handler);
            async move { handler.handle_mcp_call_tool("write_artifact", &args).await }
        });
        let sent = rx.recv().await;
        call.abort();

        let Some(AgentMessage {
            body: Some(agent_message::Body::ToolCallRequest(request)),
            ..
        }) = sent
        else {
            panic!("no tool call was sent");
        };
        assert_eq!(request.attachment.as_ref(), b"\x89PNG\r\n\x1a\n");
        assert!(!request.arguments_json.contains("path"));
    }

    #[tokio::test]
    async fn write_artifact_outside_the_roots_fails_without_sending() {
        let (tx, mut rx) = mpsc::channel(4);
        let handler = DriverRuntimeHandler::new(
            Vec::new(),
            tx,
            Arc::new(Mutex::new(OpenToolCalls::default())),
            vec![PathBuf::from("/data/repo")],
            Arc::default(),
        );

        let err = handler
            .handle_mcp_call_tool("write_artifact", r#"{"name":"x","path":"/etc/passwd"}"#)
            .await
            .unwrap_err();

        assert!(err.contains("/data/repo"), "{err}");
        assert!(rx.try_recv().is_err());
    }

    #[tokio::test]
    async fn a_call_registered_while_the_turn_is_interrupted_is_cancelled_and_not_sent() {
        let (tx, mut rx) = mpsc::channel(4);
        let open: SharedToolCalls = Arc::new(Mutex::new(OpenToolCalls::default()));
        let handler = DriverRuntimeHandler::new(
            Vec::new(),
            tx,
            Arc::clone(&open),
            Vec::new(),
            Arc::default(),
        );

        open.lock().await.interrupt("Peter Kurfer");
        let result = handler
            .handle_mcp_call_tool("ask_question", "{}")
            .await
            .unwrap();

        assert!(result.is_error);
        assert!(format!("{result:?}").contains("Interrupted by Peter Kurfer"));
        assert!(rx.try_recv().is_err(), "nothing goes to the control plane");

        // Once the turn is over, calls wait for the control plane again.
        open.lock().await.end_interrupt();
        let call =
            tokio::spawn(async move { handler.handle_mcp_call_tool("ask_question", "{}").await });
        assert!(rx.recv().await.is_some());
        call.abort();
    }

    /// A handler with an unconfined job registry below `tmp`, and what it needs to interrupt a
    /// turn and to see what goes to the control plane.
    fn handler_with_jobs(
        tmp: &tempfile::TempDir,
    ) -> (
        DriverRuntimeHandler,
        SharedToolCalls,
        mpsc::Receiver<AgentMessage>,
    ) {
        let (tx, rx) = mpsc::channel(4);
        let spawn = crate::sandbox::HarnessSpawn {
            mode: df_sandbox_contract::LandlockMode::Disabled,
            runtime_exe: PathBuf::from("unused"),
            base_env: Vec::new(),
            env: HashMap::new(),
            workspace: tmp.path().to_path_buf(),
        };
        let jobs = Arc::new(OnceLock::new());
        jobs.get_or_init(|| Jobs::new(spawn, tmp.path().to_path_buf(), tx.clone()));
        let open: SharedToolCalls = Arc::new(Mutex::new(OpenToolCalls::default()));
        let handler =
            DriverRuntimeHandler::new(Vec::new(), tx, Arc::clone(&open), Vec::new(), jobs);
        (handler, open, rx)
    }

    #[tokio::test]
    async fn a_job_tool_called_while_the_turn_is_interrupted_is_cancelled_and_starts_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let (handler, open, mut rx) = handler_with_jobs(&tmp);

        open.lock().await.interrupt("Peter Kurfer");
        let result = handler
            .handle_mcp_call_tool("run_job", r#"{"command":"true"}"#)
            .await
            .unwrap();

        assert!(result.is_error);
        assert!(format!("{result:?}").contains("Interrupted by Peter Kurfer"));
        assert!(!tmp.path().join("df-jobs").exists(), "no job was started");
        assert!(rx.try_recv().is_err(), "nothing goes to the control plane");
    }

    #[tokio::test]
    async fn cancel_job_called_while_the_turn_is_interrupted_leaves_the_job_running() {
        let tmp = tempfile::tempdir().unwrap();
        let (handler, open, _rx) = handler_with_jobs(&tmp);
        let started = handler
            .handle_mcp_call_tool("run_job", r#"{"command":"sleep 600"}"#)
            .await
            .unwrap();
        assert!(!started.is_error, "{started:?}");
        let cancel = r#"{"job_id":"job-1"}"#;

        open.lock().await.interrupt("Peter Kurfer");
        let result = handler
            .handle_mcp_call_tool("cancel_job", cancel)
            .await
            .unwrap();

        assert!(result.is_error);
        assert!(format!("{result:?}").contains("Interrupted by Peter Kurfer"));
        // Cancelling an ended job is an error, so this shows that it still ran, and stops it.
        open.lock().await.end_interrupt();
        let stopped = handler
            .handle_mcp_call_tool("cancel_job", cancel)
            .await
            .unwrap();
        assert!(!stopped.is_error, "{stopped:?}");
    }
}
