# Claude Agent ACP Spike Findings & Specification

This document captures the behavior, constraints, and integration specifics of `@zed-industries/claude-agent-acp` (and its updated package `@agentclientprotocol/claude-agent-acp`) when running headless inside the Dark Factory sandbox environment (`crates/factory-agent`).

## 1. Execution & Process Model

- **Default command**: With the harness image mounted at `/opt/harness/claude-code`, the control plane starts `/opt/harness/claude-code/bin/node` with `/opt/harness/claude-code/node_modules/@agentclientprotocol/claude-agent-acp/dist/index.js` (`harness.claudeCode.adapterCommand`). A project with its own adapter command mounts no harness image and starts that command instead.
- **Invocation**: The adapter is invoked as a headless child process communicating over standard input and standard output using JSON-RPC according to the Agent Client Protocol (ACP).
- **Process Working Directory**: `/data/repo`
- **Environment**:
  - `HOME=/data/home`
  - `CLAUDE_CODE_EXECUTABLE=/opt/harness/claude-code/bin/claude`: the Claude Code CLI the adapter starts. Set only when the run mounts the harness image; with a project's own adapter command it is absent.
  - `ANTHROPIC_MODEL`: the persona's model ID, set for every run (`ANTHROPIC_SMALL_FAST_MODEL` is not set).
  - `CLAUDE_CODE_OAUTH_TOKEN`: Injected into the subprocess environment; never persisted to files under `/data`.
  - `HTTPS_PROXY`, `HTTP_PROXY`, `NO_PROXY`: Inherited from pod environment to route all external network requests through the sandbox egress gateway.
- **Client Capabilities**: `factory-agent` advertises no client filesystem or terminal capabilities to ensure all actions route through designated tools or monitored sandbox operations.

## 2. Session Lifecycle & Continuity

### `session/new`
- Settings are configured by the harness file `.claude/settings.json` of `Assign.harness.acp.files`, written below `/data/home` before the adapter starts.
- The factory stdio MCP server (`/opt/factory/factory-agent mcp`) is passed in `session/new` options as the `factory` server.
- After it come `ext` (the gateway's MCP endpoint, when `Assign` carries one) and one server per sidecar MCP server of the run (`AcpHarness.sidecar_mcp_servers`) under its name. Each runs `/opt/factory/factory-agent mcp-relay --url <url>`; `session/load` passes the same list.

### `session/load` & Resumption
- When `Assign.continuation.harness_session_id` is present, `factory-agent` attempts `session/load`.
- If the adapter returns an error or does not support `session/load`, `factory-agent` falls back to `session/new`, prepending `Assign.continuation.summary` to the first prompt as its own text block, framed as data (a fixed preamble, then the summary between `<earlier-work-summary>` and `</earlier-work-summary>`; tags of that name inside the summary get their `<` replaced with `[`), and emits a `harness.session_resume_failed` notice to the control plane.
- **Read-only workspaces (no volume).** Claude Code keeps its session in
  `~/.claude/projects/<working directory slug>/<session>.jsonl`, so `/data/home/.claude/projects`
  is the session state directory of the profile (`Assign.harness.acp.session_state_dirs`). With a
  non-empty list `factory-agent` restores `Assign.continuation.session_state` into the fresh home
  before the adapter starts, then calls `session/load` as above. Without a stored state the control
  plane sends no session id, so `session/load` is not called and the run starts a new session with
  the summary. After a failed restore (notice `harness.session_restore_failed`) `session/load` is
  skipped as well. When the run ends, `factory-agent` packs the directory into
  `RunReport.session_state`. See `configuration.md`, "Session state".

### `context_compacted` notice
- Whenever a run starts a new session seeded with a non-empty `Assign.continuation.summary` (the previous session could not be resumed, or there was none to resume), `factory-agent` emits a notice with code `context_compacted`, level `INFO` and the summary as its message. It comes before the first prompt of the run, applies to tasks and chats alike, and the web UI shows it as one line, expandable to the summary.
- A run that resumes the previous session, a first run and a run with an empty summary emit none.

## 3. Persona System Prompt Injection

- Claude Code allows appending project guidelines via `/data/home/.claude/CLAUDE.md` or through `_meta` attributes on prompt requests.
- The control plane passes the persona's system prompt as the harness file `.claude/CLAUDE.md` in `Assign.harness.acp.files`. `factory-agent` writes the files of `Assign` below `/data/home` before launching the adapter and knows no Claude Code path itself.

## 4. Token Usage

The runtime reports no token usage. Claude Code gets the gateway's inference endpoint as `ANTHROPIC_BASE_URL`, the persona's model as `ANTHROPIC_MODEL`, a placeholder key, `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1` (no telemetry or update checks) and, with the harness image mounted, `CLAUDE_CODE_EXECUTABLE`; the gateway reads the usage of every `/v1/messages` response and reports it to the control plane. The adapter's ACP `usage_update` is not usage: the runtime forwards only its `used` and `size` (the context usage, cost dropped) as a `ContextUsage` message, at most one every 5 seconds, and the latest value of a turn when the turn ends, before that turn's `RuntimeTiming`. A value equal to the last one sent is not sent again. A harness that sends no `usage_update` causes no message and no notice. The session log is not read.

## 5. Rate Limiting & Stop Reasons

- A provider rate limit fails `session/prompt` with `errorKind: "rate_limit"` in the error data (adapter 0.118.1):
  - A used-up quota (session or weekly limit) has code `-32003` and, if Claude Code reported it, the reset time as RFC 3339 in `resetsAt`.
  - Any other rate limit, such as a 429 after a burst of requests, is an internal error without `resetsAt`.
- When detected:
  - The runtime maps this to `TurnEnded.stop_reason = RATE_LIMITED`.
  - The retry time is the time until `resetsAt`. A missing, invalid or past `resetsAt` gives none, and the control plane resumes the task after one hour.
  - The run finalizes with `RUN_OUTCOME_RATE_LIMITED`.

## 6. Network Egress & Egress Hosts

When running behind the sandbox egress proxy with `HTTPS_PROXY`, the adapter contacts:
- `api.anthropic.com` (Claude API)
- `statsig.anthropic.com` / telemetry endpoints (blocked or allowed depending on gateway policy)
- Any external hosts accessed by harness tools if permitted by gateway allowlists.
No direct TCP connections outside the configured proxy are permitted in the sandbox.

## 7. Factory Tool Correlation

- Tools provided by `factory-agent mcp` are registered under server name `factory`.
- Tool calls emitted by Claude ACP are prefixed as `mcp__factory__<tool_name>`.
- The runtime maps these calls to `EventOrigin::FACTORY` and correlates `factory_call_id` with `ToolCallRequest` dispatched to the control plane.
- Text and image content blocks of a `ToolCallResult` reach the harness as MCP text and image content (images with their MIME type); `read_artifact` returns screenshots this way.

### `write_artifact` with `path`

The runtime reads the file itself and sends its bytes as `ToolCallRequest.attachment`, without `path`:

- `path` is absolute and lies under the repository checkout (`$DF_DATA_DIR/repo`), `/tmp` or, when the pod mounts the sidecars' shared directory there, `/var/factory/shared`. Any other path fails with an error naming the allowed roots.
- The file is opened with `openat2` (`RESOLVE_BENEATH | RESOLVE_NO_SYMLINKS | RESOLVE_NO_MAGICLINKS`). A symlink in any component, also a directory, or a `..` that leaves the root fails with "the path passes through a symlink or leaves the allowed directory". A kernel without `openat2` (Linux before 5.6) fails the call; `content` still works for text.
- The file must be a regular file of at most 8 MiB; the size is read from the opened descriptor before the file is read.
- Before sending, the runtime checks that the content is UTF-8 text without NUL bytes or a PNG, JPEG, WebP or GIF image, and fails the call locally otherwise. The control plane checks again and stays authoritative.
- `tool_calls.arguments` on the control plane keeps `attachment_sha256` instead of the bytes.

## Tool Call Kinds and Diffs

- Every ACP tool kind (`read`, `edit`, `delete`, `move`, `search`, `execute`, `think`, `fetch`, `switch_mode`, `other`) is stored as the transcript tool kind of the same name; a kind string that ACP v1 does not define arrives as `other` and is stored as `OTHER`; only a kind the runtime's mapping does not cover is stored as unspecified.
- `diff` content of a tool call and of a tool call update is stored as a transcript `Diff` (path, old text, new text), in the order the harness sent it. A diff without old text creates a file. Other content kinds (`terminal`) stay empty text blocks.
- Size limits, applied before the event leaves the sandbox:
  - Each text of a diff holds at most 64 KiB (`MAX_RAW_IO_BYTES`).
  - A changed file above the limit loses the leading and trailing lines both texts share, except 3 lines next to the change. A diff that still does not fit keeps its path, an empty old text and an empty new text.
  - A new file above the limit keeps its first 64 KiB, cut at a line end.
  - The diffs of one event hold at most 1 MiB of text together, counted in send order; every later diff keeps its path and no text.
  - A shortened diff has `Diff.truncated`, and its tool call or update has `truncated`.
- The control plane stores every NUL character of an event's text (diff texts, messages, tool output) as U+FFFD, because PostgreSQL cannot store NUL.

## 8. Manual Verification with Real Claude ACP Adapter

An integration test `test_manual_claude_acp_run` in `crates/factory-agent/src/tests/runner_runtime.rs` is provided to manually verify `factory-agent` against the real `@agentclientprotocol/claude-agent-acp` adapter and Anthropic Claude APIs using a subscription token.

### Prerequisites

1. Active Claude Code subscription / OAuth token.
2. Local Node.js (`npx`) environment.
3. Network access to Anthropic API endpoints (`api.anthropic.com`).

### Execution Command

```bash
CLAUDE_CODE_OAUTH_TOKEN="sk-ant-oat01-..." cargo test -p factory-agent -- --ignored test_manual_claude_acp_run --nocapture
```

### Verification Flow

1. **Bootstrap**: Initializes a temporary local git repository with `README.md` and spins up the local git server.
2. **Configuration**: Constructs `Assign` message with MCP tool `complete_task`, persona system prompt, and workspace configuration for task branch `factory/task/DF-1`.
3. **Execution**: Spawns `@agentclientprotocol/claude-agent-acp` via stdio ACP, sets up `factory-agent mcp` Unix domain socket, and sends the prompt: `"Read README.md, append '# Claude Edit' and call complete_task."`.
4. **Tool Dispatch**: Claude reads the file, edits it, and invokes `mcp__factory__complete_task`. The scripted control plane receives the tool request over mTLS and replies with `end_run_after_turn: true`.
5. **Outcome**: The turn ends with `RunOutcome::Completed`. The workspace commits the modified `README.md` and pushes it to the remote task branch.

## 9. Sample Transcript

The following sample transcript illustrates the real-time event stream generated during an execution turn with Claude ACP:

```json
{"turn_started": {"turn_id": "turn-1", "started_at": "2026-10-18T15:30:00.100Z"}}
{"user_message": {"message_id": "msg-prompt-1", "origin": "EVENT_ORIGIN_USER", "content": [{"text": {"text": "Read README.md, append '# Claude Edit' and call complete_task."}}]}}
{"agent_thought_chunk": {"chunk_id": "thought-1", "text": "I will read README.md first to inspect its contents, modify it to append '# Claude Edit', and then call the complete_task tool."}}
{"tool_call": {"call_id": "call-read-file-1", "tool_name": "read_file", "origin": "EVENT_ORIGIN_HARNESS", "input_json": "{\"path\":\"README.md\"}"}}
{"tool_call_update": {"call_id": "call-read-file-1", "status": "COMPLETED", "output_json": "{\"content\":\"# Example Project\\nInitial content.\"}"}}
{"agent_thought_chunk": {"chunk_id": "thought-2", "text": "Now appending '# Claude Edit' to README.md."}}
{"tool_call": {"call_id": "call-write-file-1", "tool_name": "write_file", "origin": "EVENT_ORIGIN_HARNESS", "input_json": "{\"path\":\"README.md\",\"content\":\"# Example Project\\nInitial content.\\n\\n# Claude Edit\\n\"}"}}
{"tool_call_update": {"call_id": "call-write-file-1", "status": "COMPLETED", "output_json": "{\"success\":true}"}}
{"agent_thought_chunk": {"chunk_id": "thought-3", "text": "Task edits complete. Now notifying the control plane via complete_task."}}
{"tool_call": {"call_id": "call-complete-task-1", "tool_name": "mcp__factory__complete_task", "origin": "EVENT_ORIGIN_FACTORY", "factory_call_id": "0192a3f0-4567-789a-bcde-f0123456789a", "input_json": "{}"}}
{"tool_call_update": {"call_id": "call-complete-task-1", "status": "COMPLETED", "output_json": "{}"}}
{"agent_message_chunk": {"chunk_id": "msg-chunk-1", "text": "I have updated README.md and marked the task as complete."}}
{"turn_ended": {
  "turn_id": "turn-1",
  "stop_reason": "STOP_REASON_END_TURN",
  "ended_at": "2026-10-18T15:30:12.450Z"
}}
{"run_report": {
  "run_id": "run-claude-manual",
  "outcome": "RUN_OUTCOME_COMPLETED",
  "turns_completed": 1,
  "head_commit": "a1b2c3d4e5f67890123456789abcdef01234567",
  "task_branch": "factory/task/DF-1",
  "pushed": true
}}
```

