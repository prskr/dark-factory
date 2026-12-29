//! ACP Agent implementation for `fake-acp-agent`.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use agent_client_protocol::v1::schema::{
    AgentCapabilities, CancelNotification, Content, ContentBlock, ContentChunk, InitializeRequest,
    InitializeResponse, LoadSessionRequest, LoadSessionResponse, McpServer, McpServerStdio,
    NewSessionRequest, NewSessionResponse, Plan, PlanEntry, PlanEntryPriority, PlanEntryStatus,
    PromptRequest, PromptResponse, SessionId, SessionNotification, SessionUpdate, StopReason,
    TextContent, ToolCall, ToolCallContent, ToolCallId, ToolCallStatus, ToolCallUpdate,
    ToolCallUpdateFields, UsageUpdate,
};
use agent_client_protocol::v1::{Builder, ConnectionTo, Responder};
use agent_client_protocol::{Agent, Client, Error, HandleDispatchFrom, Stdio};
use rmcp::ServiceExt;
use tokio::sync::{Mutex, Notify};
use uuid::Uuid;

use crate::model::{ModelEnv, ModelStep};
use crate::script::{
    EndStep, FetchStep, McpStep, PlanStep, RetryStep, Script, Step, ToolCallStep, Turn,
};

/// Pause between the attempts of a `fetch` step.
const FETCH_RETRY: Duration = Duration::from_secs(1);
/// Limit of one attempt of a `fetch` step.
const FETCH_ATTEMPT: Duration = Duration::from_secs(10);
/// Limit of the MCP handshake and of one tool call; factory tools wait up to 30 s for the forge.
const MCP_CALL_TIMEOUT: Duration = Duration::from_secs(120);
/// Name of the file that keeps the values saved by `mcp` steps across turns.
pub(crate) const VARS_FILE: &str = "fake-agent-vars.json";

/// Tracks active session state.
#[derive(Debug, Clone)]
pub struct SessionState {
    pub session_id: SessionId,
    pub cwd: PathBuf,
    pub is_loaded: bool,
    pub turn_index: usize,
    pub mcp_servers: Vec<McpServer>,
}

/// Shared state across all agent request handlers.
#[derive(Debug)]
pub struct AgentState {
    pub script: Script,
    pub sessions: HashMap<String, SessionState>,
    pub cancel_notify: Arc<Notify>,
    pub cancelled: Arc<AtomicBool>,
    pub session_dir: PathBuf,
}

impl AgentState {
    pub fn new(script: Script, session_dir: PathBuf) -> Self {
        Self {
            script,
            sessions: HashMap::new(),
            cancel_notify: Arc::new(Notify::new()),
            cancelled: Arc::new(AtomicBool::new(false)),
            session_dir,
        }
    }

    /// The session directory: `relative` below `HOME`. By default that is the session state
    /// directory of the `claude-code` profile (`HarnessProfile::session_state`): a run with a
    /// read-only workspace carries these files from one run to the next, and `session/load` fails
    /// without them. A run of another profile passes its own session state directory.
    #[expect(
        clippy::disallowed_methods,
        reason = "stable fallback dir when HOME is unset; a tempfile dir would be deleted, sessions outlive the process"
    )]
    pub fn session_dir_below_home(relative: &Path) -> PathBuf {
        let home = std::env::var_os("HOME").map_or_else(std::env::temp_dir, PathBuf::from);
        home.join(relative)
    }
}

/// Build an ACP Agent instance wired with scripted handlers.
pub fn build_agent(
    state: Arc<Mutex<AgentState>>,
) -> Builder<
    Agent,
    impl HandleDispatchFrom<<Agent as agent_client_protocol::role::Role>::Counterpart>,
> {
    let state_new = Arc::clone(&state);
    let state_load = Arc::clone(&state);
    let state_prompt = Arc::clone(&state);
    let state_cancel = Arc::clone(&state);

    Agent
        .v1()
        .name("fake-acp-agent")
        .on_receive_request(
            async move |req: InitializeRequest,
                        responder: Responder<InitializeResponse>,
                        _cx: ConnectionTo<Client>| {
                handle_initialize(req, responder)
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_request(
            async move |req: NewSessionRequest,
                        responder: Responder<NewSessionResponse>,
                        _cx: ConnectionTo<Client>| {
                handle_new_session(&state_new, req, responder).await
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_request(
            async move |req: LoadSessionRequest,
                        responder: Responder<LoadSessionResponse>,
                        cx: ConnectionTo<Client>| {
                handle_load_session(&state_load, req, responder, &cx).await
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_request(
            async move |req: PromptRequest,
                        responder: Responder<PromptResponse>,
                        cx: ConnectionTo<Client>| {
                let state = Arc::clone(&state_prompt);
                let cx_task = cx.clone();
                cx.spawn(async move { handle_prompt(&state, req, responder, &cx_task).await })
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_notification(
            async move |_cancel: CancelNotification, _cx: ConnectionTo<Client>| {
                let st = state_cancel.lock().await;
                st.cancelled.store(true, Ordering::SeqCst);
                st.cancel_notify.notify_waiters();
                Ok(())
            },
            agent_client_protocol::on_receive_notification!(),
        )
}

fn handle_initialize(
    req: InitializeRequest,
    responder: Responder<InitializeResponse>,
) -> Result<(), Error> {
    let caps = AgentCapabilities::new().load_session(true);
    responder.respond(InitializeResponse::new(req.protocol_version).agent_capabilities(caps))
}

async fn handle_new_session(
    state: &Mutex<AgentState>,
    req: NewSessionRequest,
    responder: Responder<NewSessionResponse>,
) -> Result<(), Error> {
    let session_uuid = Uuid::now_v7().to_string();
    let session_id = SessionId::new(&*session_uuid);

    let mut st = state.lock().await;
    // The session file only marks the session as existing; the fake agent does not need it.
    std::fs::create_dir_all(&st.session_dir).ok();
    std::fs::write(st.session_dir.join(&session_uuid), "").ok();

    st.sessions.insert(
        session_uuid,
        SessionState {
            session_id: session_id.clone(),
            cwd: req.cwd,
            is_loaded: false,
            turn_index: 0,
            mcp_servers: req.mcp_servers,
        },
    );

    responder.respond(NewSessionResponse::new(session_id))
}

async fn handle_load_session(
    state: &Mutex<AgentState>,
    req: LoadSessionRequest,
    responder: Responder<LoadSessionResponse>,
    cx: &ConnectionTo<Client>,
) -> Result<(), Error> {
    let session_id_str = req.session_id.to_string();
    let mut st = state.lock().await;

    let session_file = st.session_dir.join(&session_id_str);
    if !session_file.exists() && !st.sessions.contains_key(&session_id_str) {
        return responder.respond_with_error(Error::invalid_params().data("session not found"));
    }

    st.sessions.insert(
        session_id_str,
        SessionState {
            session_id: req.session_id.clone(),
            cwd: req.cwd,
            is_loaded: true,
            turn_index: 0,
            mcp_servers: req.mcp_servers,
        },
    );

    // Like real adapters, replay the history before answering the load. The script
    // has no recording of it, so the `Say` steps of the first-run turns stand in.
    for step in st.script.sessions.new.iter().flat_map(|turn| &turn.steps) {
        if let Step::Say(text) = step {
            send_update(cx, &req.session_id, text_chunk_update(text.clone(), false));
        }
    }

    responder.respond(LoadSessionResponse::new())
}

/// What a scripted turn needs besides its steps.
struct TurnContext {
    session_id: SessionId,
    cwd: PathBuf,
    mcp_servers: Vec<McpServer>,
    cancel_notify: Arc<Notify>,
    cancelled: Arc<AtomicBool>,
    /// Values saved by `mcp` steps (`save`), used as `${name}` in later arguments: of this turn
    /// and, through the [`VARS_FILE`] of the task, of the turns before.
    vars: HashMap<String, String>,
}

/// How a step affects the rest of the turn.
enum StepOutcome {
    Continue,
    /// The turn ends with this stop reason.
    Stop(StopReason),
    /// The prompt fails with a rate-limit error.
    RateLimited {
        retry_after_seconds: u64,
    },
    /// The prompt fails with this message.
    Failed(String),
    /// The prompt fails with this ACP error, as the script shapes it.
    ErrorResponse(Error),
}

async fn handle_prompt(
    state: &Mutex<AgentState>,
    req: PromptRequest,
    responder: Responder<PromptResponse>,
    cx: &ConnectionTo<Client>,
) -> Result<(), Error> {
    let (turn, mut ctx) = match take_next_turn(state, &req.session_id).await {
        NextTurn::Missing => {
            return responder.respond_with_error(Error::invalid_params().data("session not found"));
        }
        NextTurn::Exhausted => {
            return responder.respond(PromptResponse::new(StopReason::EndTurn));
        }
        NextTurn::Turn(turn, ctx) => (turn, ctx),
    };

    let prompt = req
        .prompt
        .iter()
        .filter_map(|block| match block {
            ContentBlock::Text(text) => Some(text.text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    let mut stop_reason = StopReason::EndTurn;
    let mut failure = None;
    ctx.vars.extend(crate::prompt_vars::prompt_vars(&prompt));
    for step in Step::expand(turn.steps, &prompt) {
        match play_step(step, &mut ctx, cx).await {
            StepOutcome::Continue => {}
            StepOutcome::Stop(reason) => stop_reason = reason,
            StepOutcome::Failed(message) => {
                failure = Some(Error::internal_error().data(message));
                break;
            }
            StepOutcome::RateLimited {
                retry_after_seconds,
            } => {
                failure = Some(Error::internal_error().data(serde_json::json!({
                    "error": "rate_limited",
                    "retry_after_seconds": retry_after_seconds,
                    "message": format!(
                        "Rate limit exceeded. Retry after {retry_after_seconds} seconds."
                    )
                })));
                break;
            }
            StepOutcome::ErrorResponse(error) => {
                failure = Some(error);
                break;
            }
        }
    }

    // A cancel only applies to the prompt it was sent for, however the prompt ends. Resetting
    // here, not at the start, keeps a cancel that arrives before this task is scheduled.
    ctx.cancelled.store(false, Ordering::SeqCst);
    match failure {
        Some(error) => responder.respond_with_error(error),
        None => responder.respond(PromptResponse::new(stop_reason)),
    }
}

/// The next scripted turn of a session.
enum NextTurn {
    /// The session is unknown.
    Missing,
    /// The script has no turn left for the session.
    Exhausted,
    Turn(Turn, TurnContext),
}

/// Takes the next scripted turn of the session (the first-run or the loaded script) and advances
/// its turn index.
async fn take_next_turn(state: &Mutex<AgentState>, session_id: &SessionId) -> NextTurn {
    let session_id_str = session_id.to_string();
    let mut st = state.lock().await;

    let Some(is_loaded) = st.sessions.get(&session_id_str).map(|s| s.is_loaded) else {
        return NextTurn::Missing;
    };
    let turns = if is_loaded {
        st.script.sessions.loaded.clone()
    } else {
        st.script.sessions.new.clone()
    };
    let cancel_notify = Arc::clone(&st.cancel_notify);
    let cancelled = Arc::clone(&st.cancelled);
    let Some(session) = st.sessions.get_mut(&session_id_str) else {
        return NextTurn::Missing;
    };
    let Some(turn) = turns.get(session.turn_index).cloned() else {
        return NextTurn::Exhausted;
    };
    session.turn_index += 1;
    NextTurn::Turn(
        turn,
        TurnContext {
            session_id: session_id.clone(),
            cwd: session.cwd.clone(),
            mcp_servers: session.mcp_servers.clone(),
            cancel_notify,
            cancelled,
            vars: load_vars(&session.cwd),
        },
    )
}

/// Sends a session update to the client; a closed connection is not an error for the script.
fn send_update(cx: &ConnectionTo<Client>, session_id: &SessionId, update: SessionUpdate) {
    cx.send_notification(SessionNotification::new(session_id.clone(), update))
        .ok();
}

/// A text chunk of the agent's message, or of its thoughts if `thought`.
fn text_chunk_update(text: String, thought: bool) -> SessionUpdate {
    let chunk = ContentChunk::new(ContentBlock::Text(TextContent::new(text)));
    if thought {
        SessionUpdate::AgentThoughtChunk(chunk)
    } else {
        SessionUpdate::AgentMessageChunk(chunk)
    }
}

/// Plays one step of a turn.
async fn play_step(step: Step, ctx: &mut TurnContext, cx: &ConnectionTo<Client>) -> StepOutcome {
    match step {
        Step::Say(text) => send_update(cx, &ctx.session_id, text_chunk_update(text, false)),
        Step::Think(thought) => send_update(cx, &ctx.session_id, text_chunk_update(thought, true)),
        Step::ToolCall(tool_step) => play_tool_call(tool_step, ctx, cx),
        Step::Plan(plan_step) => play_plan(plan_step, ctx, cx),
        Step::UsageUpdate(usage) => send_update(
            cx,
            &ctx.session_id,
            SessionUpdate::UsageUpdate(UsageUpdate::new(usage.used, usage.size)),
        ),
        Step::Shell(cmd) => {
            run_shell(&cmd, &ctx.cwd).await;
        }
        Step::SayShell(cmd) => {
            let output = run_shell(&cmd, &ctx.cwd).await;
            send_update(cx, &ctx.session_id, text_chunk_update(output, false));
        }
        Step::ShellVar(var) => {
            let output = match try_shell(&var.shell, &ctx.cwd).await {
                Ok(output) => output,
                Err(message) => {
                    return StepOutcome::Failed(format!(
                        "shell_var '{}' failed: {message}",
                        var.save
                    ));
                }
            };
            ctx.vars.insert(var.save, output.trim().to_string());
            store_vars(&ctx.cwd, &ctx.vars);
        }
        Step::Fetch(fetch) => play_fetch(&fetch, ctx, cx).await,
        Step::Model(model) => play_model(&model, ctx, cx).await,
        Step::Mcp(mcp_step) => play_mcp(mcp_step, ctx, cx).await,
        Step::End(end_step) => return play_end(end_step, ctx).await,
        // Replaced by `Step::expand` before the turn is played.
        Step::When(_) => {}
    }
    StepOutcome::Continue
}

fn play_tool_call(tool_step: ToolCallStep, ctx: &TurnContext, cx: &ConnectionTo<Client>) {
    let call_id = ToolCallId::new(&*tool_step.id);
    let title = tool_step.title.unwrap_or_else(|| "Tool Call".to_string());
    let mut call = ToolCall::new(call_id.clone(), title);
    if let Some(name) = tool_step.name {
        call.name = Some(name);
    }
    send_update(cx, &ctx.session_id, SessionUpdate::ToolCall(call));

    let mut update_fields = ToolCallUpdateFields::new();
    if let Some(out) = tool_step.output {
        update_fields = update_fields.content(vec![text_content(out.to_string())]);
    }
    let status = match tool_step.status.as_deref() {
        Some("failed") => ToolCallStatus::Failed,
        Some("in_progress") => ToolCallStatus::InProgress,
        _ => ToolCallStatus::Completed,
    };
    let update = ToolCallUpdate::new(call_id, update_fields.status(status));
    send_update(cx, &ctx.session_id, SessionUpdate::ToolCallUpdate(update));
}

fn text_content(text: String) -> ToolCallContent {
    ToolCallContent::Content(Content::new(ContentBlock::Text(TextContent::new(text))))
}

fn play_plan(plan_step: PlanStep, ctx: &TurnContext, cx: &ConnectionTo<Client>) {
    let entries = plan_step
        .entries
        .into_iter()
        .map(|e| {
            let status = match e.status.as_str() {
                "completed" => PlanEntryStatus::Completed,
                "in_progress" => PlanEntryStatus::InProgress,
                _ => PlanEntryStatus::Pending,
            };
            PlanEntry::new(e.content, PlanEntryPriority::Medium, status)
        })
        .collect();
    send_update(cx, &ctx.session_id, SessionUpdate::Plan(Plan::new(entries)));
}

/// Runs a shell command in the session's working directory and returns its stdout; failures are
/// only logged and return nothing.
#[expect(
    clippy::print_stderr,
    reason = "the fake agent reports failures on stderr, the harness captures it"
)]
pub(crate) async fn run_shell(cmd: &str, cwd: &Path) -> String {
    match try_shell(cmd, cwd).await {
        Ok(stdout) => stdout,
        Err(message) => {
            eprintln!("fake-acp-agent: {message}");
            String::new()
        }
    }
}

/// Runs a shell command and returns its stdout, or why it failed.
async fn try_shell(cmd: &str, cwd: &Path) -> Result<String, String> {
    let out = tokio::process::Command::new("sh")
        .arg("-c")
        .arg(cmd)
        .current_dir(cwd)
        .output()
        .await
        .map_err(|e| format!("failed to execute shell command '{cmd}': {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let stderr = String::from_utf8_lossy(&out.stderr);
        Err(format!(
            "shell command '{cmd}' exited with {}: {stderr}",
            out.status
        ))
    }
}

/// Plays a `model` step and says the answer, or `Model call failed: <status or error>`, the key
/// the harness environment holds (`Model key in the sandbox: <key>`) and the whole environment
/// (`NAME=value` per line), so a test can check that no real credential is in it.
async fn play_model(step: &ModelStep, ctx: &TurnContext, cx: &ConnectionTo<Client>) {
    let (outcome, key) = match ModelEnv::from_env() {
        Ok(env) => (crate::model::call(step, &env).await, Some(env.key)),
        Err(error) => (Err(format!("Model call failed: {error}")), None),
    };
    let answer = outcome.unwrap_or_else(|failure| failure);
    let text = match key {
        Some(key) => format!("{answer}\nModel key in the sandbox: {key}"),
        None => answer,
    };
    let mut variables: Vec<String> = std::env::vars()
        .map(|(name, value)| format!("{name}={value}"))
        .collect();
    variables.sort();
    let text = format!("{text}\nSandbox environment:\n{}", variables.join("\n"));
    send_update(cx, &ctx.session_id, text_chunk_update(text, false));
}

/// Plays a `fetch` step and says its outcome: `Fetched <url>.` or `Could not fetch <url>: <error>`.
async fn play_fetch(fetch: &FetchStep, ctx: &TurnContext, cx: &ConnectionTo<Client>) {
    let text = match fetch_until_ok(fetch, ctx).await {
        Ok(()) => format!("Fetched {}.", fetch.url),
        Err(error) => format!("Could not fetch {}: {error}", fetch.url),
    };
    send_update(cx, &ctx.session_id, text_chunk_update(text, false));
}

/// GETs the URL until it succeeds, the timeout has passed or the turn is cancelled. At least one
/// attempt is made; a failed attempt returns its error when no retry fits before the deadline,
/// or that error prefixed with `cancelled` if the turn is cancelled. An unrepresentable timeout
/// returns an error before the first attempt.
async fn fetch_until_ok(fetch: &FetchStep, ctx: &TurnContext) -> Result<(), String> {
    let deadline = tokio::time::Instant::now()
        .checked_add(Duration::from_secs(fetch.timeout_seconds))
        .ok_or_else(|| format!("timeout_seconds {} is too large", fetch.timeout_seconds))?;
    loop {
        let limit =
            fetch_attempt_limit(deadline, tokio::time::Instant::now(), fetch.single_attempt);
        let error = match fetch_once(&fetch.url, limit).await {
            Ok(()) => return Ok(()),
            Err(error) => error,
        };
        if fetch.single_attempt {
            return Err(error);
        }
        if ctx.cancelled.load(Ordering::SeqCst) {
            return Err(format!("cancelled ({error})"));
        }
        if tokio::time::Instant::now() + FETCH_RETRY > deadline {
            return Err(error);
        }
        if sleep_unless_cancelled(FETCH_RETRY, &ctx.cancel_notify, &ctx.cancelled).await {
            return Err(format!("cancelled ({error})"));
        }
    }
}

/// Limit of the next attempt of a `fetch` step: the time left until `deadline`, at least a
/// second and, unless it is the `single_attempt`, at most [`FETCH_ATTEMPT`].
pub(crate) fn fetch_attempt_limit(
    deadline: tokio::time::Instant,
    now: tokio::time::Instant,
    single_attempt: bool,
) -> Duration {
    let max = if single_attempt {
        Duration::MAX
    } else {
        FETCH_ATTEMPT
    };
    deadline
        .saturating_duration_since(now)
        .clamp(Duration::from_secs(1), max)
}

/// Calls the tool until it answers without an error, at most `retry.attempts` times (once without
/// `retry`), pausing `retry.delay_seconds` between calls. A cancelled turn stops the retries; the
/// last outcome is returned.
pub(crate) async fn call_with_retry<F, Fut>(
    retry: Option<&RetryStep>,
    cancel_notify: &Notify,
    cancelled: &AtomicBool,
    mut call: F,
) -> Result<rmcp::model::CallToolResult, String>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<rmcp::model::CallToolResult, String>>,
{
    let (attempts, delay) = retry.map_or((1, 0), |r| (r.attempts.max(1), r.delay_seconds));
    let mut attempt = 1;
    loop {
        let outcome = call().await;
        let failed = outcome
            .as_ref()
            .map_or(true, |res| res.is_error == Some(true));
        if !failed || attempt >= attempts {
            return outcome;
        }
        attempt += 1;
        if sleep_unless_cancelled(Duration::from_secs(delay), cancel_notify, cancelled).await {
            return outcome;
        }
    }
}

/// Sleeps for `duration` unless the turn is or gets cancelled; returns whether it was.
pub(crate) async fn sleep_unless_cancelled(
    duration: Duration,
    cancel_notify: &Notify,
    cancelled: &AtomicBool,
) -> bool {
    // Register for the wakeup before checking the flag, so a cancel in between is not lost.
    let notified = cancel_notify.notified();
    tokio::pin!(notified);
    notified.as_mut().enable();
    if cancelled.load(Ordering::SeqCst) {
        return true;
    }
    tokio::select! {
        () = notified => true,
        () = tokio::time::sleep(duration) => false,
    }
}

async fn fetch_once(url: &str, limit: Duration) -> Result<(), String> {
    let output = tokio::process::Command::new("curl")
        .args([
            "--silent",
            "--show-error",
            "--fail",
            "--output",
            "/dev/null",
        ])
        .args(["--max-time", &limit.as_secs().to_string(), "--url", url])
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|e| format!("cannot run curl: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_owned())
    }
}

/// Reports a tool call to a stdio MCP server of the session and its result, and saves the values
/// of `save` from the structured result.
async fn play_mcp(mcp_step: McpStep, ctx: &mut TurnContext, cx: &ConnectionTo<Client>) {
    let mcp_step = McpStep {
        tool: crate::prompt_vars::expand(&mcp_step.tool, &ctx.vars),
        ..mcp_step
    };
    let matched_server = ctx.mcp_servers.iter().find_map(|s| match s {
        McpServer::Stdio(stdio) if stdio.name == mcp_step.server => Some(stdio.clone()),
        _ => None,
    });

    let call_id = ToolCallId::new(&*format!("call_{}", Uuid::now_v7()));
    let tool_title = format!("mcp__{}__{}", mcp_step.server, mcp_step.tool);
    let mut call = ToolCall::new(call_id.clone(), tool_title.clone());
    call.name = Some(tool_title);
    let args = substitute_vars(&mcp_step.args, &ctx.vars);
    call.raw_input = mcp_step.report_input.then(|| args.clone());
    send_update(cx, &ctx.session_id, SessionUpdate::ToolCall(call));

    let outcome = call_with_retry(
        mcp_step.retry.as_ref(),
        &ctx.cancel_notify,
        &ctx.cancelled,
        || async {
            match &matched_server {
                Some(stdio) => call_mcp_tool(stdio, &mcp_step.tool, &args).await,
                None => Err(format!(
                    "MCP server '{}' not found in session",
                    mcp_step.server
                )),
            }
        },
    )
    .await;
    let (tool_result_text, status) = match outcome {
        Ok(res) if res.is_error == Some(true) => (
            serde_json::to_string(&res).unwrap_or_default(),
            ToolCallStatus::Failed,
        ),
        Ok(res) => {
            if let Some(structured) = &res.structured_content {
                ctx.vars.extend(saved_values(&mcp_step.save, structured));
                store_vars(&ctx.cwd, &ctx.vars);
            }
            (
                serde_json::to_string(&res).unwrap_or_default(),
                ToolCallStatus::Completed,
            )
        }
        Err(e) => (e, ToolCallStatus::Failed),
    };

    let update_fields = ToolCallUpdateFields::new()
        .content(vec![text_content(tool_result_text)])
        .status(status);
    let update = ToolCallUpdate::new(call_id, update_fields);
    send_update(cx, &ctx.session_id, SessionUpdate::ToolCallUpdate(update));
}

/// `args` with every string `${name}` replaced by the saved value `name`; unknown names stay.
pub(crate) fn substitute_vars(
    args: &serde_json::Value,
    vars: &HashMap<String, String>,
) -> serde_json::Value {
    use serde_json::Value;
    match args {
        Value::String(s) => s
            .strip_prefix("${")
            .and_then(|rest| rest.strip_suffix('}'))
            .and_then(|name| vars.get(name))
            .map_or_else(|| args.clone(), |v| Value::String(v.clone())),
        Value::Array(items) => {
            Value::Array(items.iter().map(|i| substitute_vars(i, vars)).collect())
        }
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, v)| (k.clone(), substitute_vars(v, vars)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// Where the saved values of the task in `cwd` are kept across turns: in its `.git` directory, which
/// `git add -A` does not commit and a push does not send, and which a resumed session finds on the
/// workspace volume. Without a `.git` directory (a test) in `cwd` itself.
fn vars_path(cwd: &Path) -> PathBuf {
    let git = cwd.join(".git");
    let dir = if git.is_dir() { git } else { cwd.to_path_buf() };
    dir.join(VARS_FILE)
}

/// The values saved by earlier turns of the task in `cwd`; none when there is no readable file.
pub(crate) fn load_vars(cwd: &Path) -> HashMap<String, String> {
    std::fs::read_to_string(vars_path(cwd))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// Keeps `vars` for later turns. A failure only means a later turn does not find the values, which
/// its calls report.
pub(crate) fn store_vars(cwd: &Path, vars: &HashMap<String, String>) {
    if let Ok(text) = serde_json::to_string(vars) {
        std::fs::write(vars_path(cwd), text).ok();
    }
}

/// The values `save` points to in `result`; strings as they are, other values as JSON.
pub(crate) fn saved_values(
    save: &BTreeMap<String, String>,
    result: &serde_json::Value,
) -> Vec<(String, String)> {
    save.iter()
        .filter_map(|(name, pointer)| {
            let value = result.pointer(pointer)?;
            let text = value
                .as_str()
                .map_or_else(|| value.to_string(), str::to_owned);
            Some((name.clone(), text))
        })
        .collect()
}

/// Starts the MCP server and calls `tool` with `args`.
async fn call_mcp_tool(
    stdio: &McpServerStdio,
    tool: &str,
    args: &serde_json::Value,
) -> Result<rmcp::model::CallToolResult, String> {
    let mut child_cmd = tokio::process::Command::new(&stdio.command);
    child_cmd.args(&stdio.args);
    for env in &stdio.env {
        child_cmd.env(&env.name, &env.value);
    }
    child_cmd.stdin(std::process::Stdio::piped());
    child_cmd.stdout(std::process::Stdio::piped());
    // Don't leave the MCP server running after the call
    child_cmd.kill_on_drop(true);

    let mut child = child_cmd
        .spawn()
        .map_err(|e| format!("Failed to spawn MCP server '{}': {e}", stdio.name))?;
    let (Some(stdout), Some(stdin)) = (child.stdout.take(), child.stdin.take()) else {
        return Err("Failed to capture stdio".to_string());
    };
    // A timeout returns early and drops `child`, which kills the server.
    let client = tokio::time::timeout(MCP_CALL_TIMEOUT, ().serve((stdout, stdin)))
        .await
        .map_err(|_elapsed| "Timed out connecting to MCP server".to_string())?
        .map_err(|e| format!("Failed to connect to MCP server: {e}"))?;
    let mut params = rmcp::model::CallToolRequestParams::new(tool.to_owned());
    if let serde_json::Value::Object(map) = args {
        params = params.with_arguments(map.clone());
    }
    tokio::time::timeout(MCP_CALL_TIMEOUT, client.call_tool(params))
        .await
        .map_err(|_elapsed| "Tool call timed out".to_string())?
        .map_err(|e| format!("Tool call failed: {e}"))
}

/// Plays an `end` step: the stop reason of the turn, a crash, a hang until cancelled, or a rate
/// limit error.
async fn play_end(end_step: EndStep, ctx: &TurnContext) -> StepOutcome {
    match end_step {
        EndStep::EndTurn => StepOutcome::Stop(StopReason::EndTurn),
        EndStep::Cancelled => StepOutcome::Stop(StopReason::Cancelled),
        EndStep::MaxTokens => StepOutcome::Stop(StopReason::MaxTokens),
        EndStep::MaxTurnRequests => StepOutcome::Stop(StopReason::MaxTurnRequests),
        EndStep::Refusal => StepOutcome::Stop(StopReason::Refusal),
        EndStep::Crash => std::process::exit(1),
        EndStep::Hang => {
            wait_for_cancel(ctx).await;
            StepOutcome::Stop(StopReason::Cancelled)
        }
        EndStep::HangThenEndTurn => {
            wait_for_cancel(ctx).await;
            StepOutcome::Stop(StopReason::EndTurn)
        }
        EndStep::HangForever => std::future::pending().await,
        EndStep::HangThenCrash => {
            wait_for_cancel(ctx).await;
            std::process::exit(1)
        }
        EndStep::RateLimited(rl) => StepOutcome::RateLimited {
            retry_after_seconds: rl.retry_after_seconds.unwrap_or(3600),
        },
        EndStep::Error(step) => {
            StepOutcome::ErrorResponse(Error::new(step.code, step.message).data(step.data))
        }
    }
}

/// Waits until the turn is cancelled.
async fn wait_for_cancel(ctx: &TurnContext) {
    // Register for the wakeup before checking the flag, so a cancel
    // arriving in between is not lost.
    let notified = ctx.cancel_notify.notified();
    tokio::pin!(notified);
    notified.as_mut().enable();
    if !ctx.cancelled.load(Ordering::SeqCst) {
        notified.await;
    }
}

/// Run the fake ACP agent over standard I/O until connection close.
pub async fn run_stdio(script: Option<Script>, session_dir: &Path) -> anyhow::Result<()> {
    let script = script.unwrap_or_default();
    let session_dir = AgentState::session_dir_below_home(session_dir);
    let state = Arc::new(Mutex::new(AgentState::new(script, session_dir)));
    let agent = build_agent(state);
    agent.connect_to(Stdio::new()).await?;
    Ok(())
}
