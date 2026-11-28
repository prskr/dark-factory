# acp-harness Specification

## Purpose

Runs an external agent (Claude Code first) through the Agent Client Protocol for one run: configuring and starting it, feeding prompts turn by turn, translating its output into the Dark Factory transcript and deciding how the run ends (ADR-0005, ADR-0017).

## Requirements

### Requirement: Harness start
The runtime SHALL write the harness files from `Assign` under `/data/home` and start the adapter command of `Assign` (the project's, otherwise the image's default), under Landlock through its sandbox subcommand, with cwd `/data/repo`, `HOME=/data/home`, the pod's proxy environment and the `Assign` env: the harness's inference configuration (variables or a configuration document), CA variables and fixed variables. It SHALL NOT advertise ACP file-system or terminal client capabilities.

#### Scenario: Adapter from the harness image
- **WHEN** a run of a project without an adapter command starts
- **THEN** the runtime starts `/opt/harness/claude-code/bin/node /opt/harness/claude-code/node_modules/@agentclientprotocol/claude-agent-acp/dist/index.js` through `factory-agent sandbox --`, with `CLAUDE_CODE_EXECUTABLE=/opt/harness/claude-code/bin/claude` in the env

#### Scenario: OpenCode adapter from the harness image
- **WHEN** a run of an `opencode` persona in a project without an adapter command starts
- **THEN** the runtime starts `/opt/harness/opencode/bin/opencode acp` through `factory-agent sandbox --`

#### Scenario: Adapter from the project image
- **WHEN** a run of a project with adapter command `/opt/harness/bin/fake-acp-agent` starts
- **THEN** the runtime starts that command through `factory-agent sandbox --`, and for `claude-code` the env has no `CLAUDE_CODE_EXECUTABLE`

#### Scenario: Adapter without Landlock
- **WHEN** a run starts with `sandbox.landlock: disabled`
- **THEN** the runtime starts the adapter command directly, without `factory-agent sandbox --`

#### Scenario: Claude Code sends no non-essential traffic
- **WHEN** a run of the `claude-code` harness starts, with a subscription or an API key provider
- **THEN** the harness environment contains `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1`, so its telemetry and update checks do not bypass the inference endpoint

#### Scenario: Model traffic bypasses the egress proxy
- **WHEN** the harness calls its base URL
- **THEN** the request goes directly to the gateway's inference endpoint, not through the CONNECT proxy

#### Scenario: Claude Code uses the persona's model
- **WHEN** a run of a `claude-code` persona with model `claude-sonnet-5-5` starts
- **THEN** the harness environment contains `ANTHROPIC_MODEL=claude-sonnet-5-5`, so Claude Code sends that model to the inference endpoint instead of its default

### Requirement: Session continuity
With `Assign.continuation.harness_session_id` set, the runtime SHALL resume via `session/load`; if loading fails or isn't supported, it SHALL start a new session and prepend `continuation.summary` to the first prompt. The factory MCP server SHALL be registered in every session.

#### Scenario: Resume
- **WHEN** run 2 starts with session id S and the adapter supports `session/load`
- **THEN** the session S is loaded and the follow-up message is sent as the first prompt

#### Scenario: Resume fails
- **WHEN** `session/load` fails
- **THEN** a new session is created and the first prompt starts with the summary; a `harness.session_resume_failed` notice is emitted

### Requirement: Turn-based prompts
All prompts the runtime holds when a turn starts SHALL form that turn's input. For each, a `UserMessage` with its prompt id SHALL be emitted at turn start. Prompts arriving during a turn SHALL wait for the next turn. In the turn's input, each prompt SHALL start with a line naming its author (`<author name>:`), in queue order, using the name the control plane sent with the prompt.

#### Scenario: Two queued messages
- **WHEN** two prompts arrive during a turn
- **THEN** the next turn's input contains both and `TurnStarted.prompt_ids` lists both

#### Scenario: Authors in a merged turn
- **WHEN** a turn starts with a message from "Peter Kurfer" followed by a request decision
- **THEN** the harness receives one prompt in which the first message starts with `Peter Kurfer:` and the second with `Request decision:`

#### Scenario: Single message
- **WHEN** a turn starts with one message from "Peter Kurfer"
- **THEN** its text in the harness prompt starts with `Peter Kurfer:`

### Requirement: Permission requests auto-approved
Harness permission requests SHALL be answered with an allow option.

#### Scenario: Shell command permission
- **WHEN** the harness asks permission to run a shell command
- **THEN** the runtime approves it without involving the control plane

### Requirement: Transcript translation
The runtime SHALL translate ACP updates into transcript v1 events: agent text and thought chunks with a message id that changes whenever text resumes after another event, tool calls and updates (origin `FACTORY` for the factory server's tools, raw input/output truncated above 64 KiB with `truncated` set), plans, and `TurnStarted`/`TurnEnded` with stop reason.

#### Scenario: Text after a tool call
- **WHEN** the agent writes text, calls a tool, then writes more text
- **THEN** the two text parts carry different message ids

#### Scenario: Large tool output
- **WHEN** a tool returns 200 KiB of output
- **THEN** the event contains at most 64 KiB of it and `truncated: true`

### Requirement: Run outcome
After each turn the runtime SHALL continue with queued prompts if any; otherwise it SHALL finalize with outcome: `COMPLETED` if a tool result requested ending the run; `RATE_LIMITED` (with retry time if known) if the provider rate-limited; `LIMIT_REACHED` if a budget or max-token/turn stop reason was hit; `CANCELLED` on `Cancel`; `FAILED` if the harness crashed.

#### Scenario: complete_task called
- **WHEN** a `ToolCallResult` with `end_run_after_turn` arrived during the turn
- **THEN** after the turn the run finalizes with `COMPLETED`, even if prompts are queued, and does not wait

#### Scenario: Subscription limit
- **WHEN** the harness reports a provider rate limit
- **THEN** `TurnEnded.stop_reason` is `RATE_LIMITED` and the run finalizes with `RUN_OUTCOME_RATE_LIMITED`

### Requirement: Outcome after a normal turn end
When a turn ended normally and no prompt is queued, the runtime SHALL wait as described in "Idle wait after a normal turn end" and, unless a prompt or `Cancel` arrives, finalize on `Release` with `BLOCKED` if the last turn had a blocking request and `END_TURN` otherwise.

#### Scenario: Agent asks a question in text
- **WHEN** the turn ends normally, no prompts are queued and the control plane sends `Release`
- **THEN** the run finalizes with `END_TURN`

#### Scenario: Nobody answered in time
- **WHEN** the control plane sends `Release` after the deadline of a blocking question passed without a prompt
- **THEN** the run finalizes with `RUN_OUTCOME_BLOCKED`

### Requirement: Budgets enforced locally
The runtime SHALL enforce `Assign.budgets` (wall clock, turns) by cancelling the current turn and finalizing with `LIMIT_REACHED`.

#### Scenario: Turn limit
- **WHEN** `max_turns` is 3 and a fourth turn would start
- **THEN** the run finalizes with `LIMIT_REACHED` instead

### Requirement: Idle wait after a normal turn end
After a turn that ended normally with no queued prompts, the runtime SHALL report `RUN_PHASE_AWAITING_INPUT` and wait with the harness session kept up. A `Prompt` SHALL start the next turn in the same session, `Cancel` SHALL finalize with `CANCELLED`, and `Release` or the end of the wall-clock budget SHALL finalize with `END_TURN`. The runtime SHALL NOT end the wait on its own timer otherwise.

#### Scenario: Follow-up while idle
- **WHEN** a prompt arrives 2 minutes after a normal turn end
- **THEN** the next turn starts in the same harness session without a new run

#### Scenario: Released
- **WHEN** the control plane sends `Release` while the runtime waits
- **THEN** the run finalizes with `END_TURN`

#### Scenario: Budget ends while idle
- **WHEN** the wall-clock budget runs out during the wait
- **THEN** the run finalizes with `END_TURN`, not `LIMIT_REACHED`

#### Scenario: Stream lost while idle
- **WHEN** the control plane stream drops during the wait
- **THEN** the runtime keeps waiting and reconnects as usual; the wait ends only on `Prompt`, `Cancel`, `Release` or the budget

### Requirement: Awaiting input after a blocking request
If a turn received a tool result with `await_input_after_turn` and no prompts are queued after it, the runtime SHALL wait as in "Idle wait after a normal turn end" (`iter1-keep-alive-and-review`); a `Release` then finalizes with `BLOCKED`. A prompt SHALL start the next turn (reported as `RUN_PHASE_RUNNING`); `Cancel` SHALL finalize with `CANCELLED`.

#### Scenario: Answer within the window
- **WHEN** the run awaits input and a prompt arrives after 2 minutes with the default 10-minute deadline
- **THEN** the runtime reports `RUN_PHASE_RUNNING` and starts a turn with that prompt

#### Scenario: Blocking request and completion in one turn
- **WHEN** a turn has both a blocking request result and `end_run_after_turn`
- **THEN** the run finalizes with `COMPLETED` without waiting

### Requirement: Harness files
The runtime SHALL write every file of `Assign.harness.acp.files` below `/data/home` before the harness starts, overwriting what is there, creating missing directories, without following symlinks. A path that is absolute or contains `..` SHALL fail the run before the harness starts. The runtime SHALL write no other harness file of its own.

#### Scenario: Files written
- **WHEN** `Assign` carries files `.claude/settings.json` and `.claude/CLAUDE.md`
- **THEN** both exist under `/data/home` with the given content before the adapter starts

#### Scenario: Path escapes HOME
- **WHEN** `Assign` carries a file `../repo/.git/config`
- **THEN** the run fails before the adapter starts and no file is written outside `/data/home`

#### Scenario: Symlink planted by the agent
- **WHEN** `/data/home/.config` is a symlink to `/data/repo` and `Assign` carries `.config/opencode/AGENTS.md`
- **THEN** the runtime does not write through the symlink

### Requirement: System prompt per harness
The control plane SHALL pass the persona's system prompt as a harness file at the harness's prompt path: `.claude/CLAUDE.md` for `claude-code`, `.config/opencode/AGENTS.md` for `opencode`. For `claude-code` a non-empty `harness.claudeCode.settingsJson` SHALL be passed as `.claude/settings.json`.

#### Scenario: OpenCode system prompt
- **WHEN** a run starts for an `opencode` persona with a system prompt
- **THEN** `Assign` carries `.config/opencode/AGENTS.md` with that prompt and no `.claude` file

#### Scenario: Claude Code files
- **WHEN** a run starts for a `claude-code` persona with a system prompt and `harness.claudeCode.settingsJson` is set
- **THEN** `Assign` carries `.claude/CLAUDE.md` with the prompt and `.claude/settings.json` with the settings

### Requirement: Interrupting a turn
On `Interrupt` for the open turn (its `turn_id`), the runtime SHALL send ACP `session/cancel` and wait up to 5 seconds for the `session/prompt` response. If it is `cancelled`, the turn SHALL end `CANCELLED` with `interrupted_by` and the run SHALL stay. Queued prompts SHALL start the next turn, which begins "Your previous turn was interrupted by <name>."; otherwise the runtime SHALL wait for input. An `Interrupt` outside a turn or for another turn SHALL be ignored.

#### Scenario: Interrupt without waiting messages
- **WHEN** the runtime receives `Interrupt` from "Peter Kurfer" during a turn and no prompt is queued
- **THEN** the turn ends with stop reason `CANCELLED` and detail "Interrupted by Peter Kurfer", and the runtime reports `RUN_PHASE_AWAITING_INPUT`

#### Scenario: Interrupt with a waiting message
- **WHEN** a prompt is queued and the runtime then receives `Interrupt` during the turn
- **THEN** the turn ends and the next turn starts with "Your previous turn was interrupted by Peter Kurfer." followed by the queued prompt

#### Scenario: Interrupt while idle
- **WHEN** the runtime receives `Interrupt` while it waits for input
- **THEN** nothing changes and the run keeps waiting

#### Scenario: Interrupt for another turn
- **WHEN** the runtime receives `Interrupt` whose turn id is not the current turn's
- **THEN** the turn continues

#### Scenario: Interrupted turn and budgets
- **WHEN** a turn is interrupted successfully in a run with `max_turns` 3
- **THEN** the interrupted turn counts as one of the 3 turns and the run does not end with a failure outcome

### Requirement: Tool calls of an interrupted turn
Dark Factory tool calls of an interrupted turn SHALL complete with a cancelled result, also those the harness starts until the turn ends. A late result for a cancelled call SHALL be dropped, except that `end_run_after_turn` still applies.

#### Scenario: Open Dark Factory tool call
- **WHEN** the runtime receives `Interrupt` while a Dark Factory tool call of the turn waits for its result
- **THEN** the tool call gets a cancelled result, and whatever the control plane already did for it stays done; a late `ToolCallResult` for it is dropped, except that `end_run_after_turn` still applies

### Requirement: Interrupt without a clean cancel
A turn that completes before the cancel takes effect (another stop reason than `cancelled`) SHALL NOT count as interrupted: it keeps its real stop reason, has no `interrupted_by`, and the usual outcome logic applies. If the harness answers with an error, or not within 5 seconds, the turn SHALL end `ERROR` without `interrupted_by` and the run `FAILED`; a rate-limit error ends turn and run `RATE_LIMITED`.

#### Scenario: Turn completes as the cancel arrives
- **WHEN** the harness answers the cancel with stop reason `end_turn`
- **THEN** the turn ends with that stop reason and no `interrupted_by`, and the next turn's input has no interrupt line

#### Scenario: Harness does not react to the cancel
- **WHEN** the harness gives no response to the prompt within 5 seconds after `session/cancel`
- **THEN** the turn ends with stop reason `ERROR` and no `interrupted_by`, and the run ends `FAILED`

### Requirement: Third-party tools through the runtime relay
When `Assign` carries an MCP endpoint, the runtime SHALL register a second stdio MCP server `ext` in `session/new` and `session/load`, next to `factory`, for every harness: the command `factory-agent mcp-relay` with the endpoint URL. Without an endpoint, only `factory` SHALL be registered.

#### Scenario: Claude Code with Context7
- **WHEN** a `claude-code` run starts with MCP endpoint `https://<gateway>:8443/mcp`
- **THEN** `session/new` lists `factory` and `ext` (both stdio), and the model sees the tool `mcp__ext__context7__get-library-docs`

#### Scenario: OpenCode
- **WHEN** an `opencode` run of a project with `context7` enabled starts
- **THEN** `session/new` lists `factory` and `ext`, and the model's tool list contains the `context7` tools

#### Scenario: Resumed session
- **WHEN** run 2 of a task resumes with `session/load` and has an MCP endpoint
- **THEN** `session/load` lists `factory` and `ext`

#### Scenario: No endpoint
- **WHEN** `Assign` carries no MCP endpoint
- **THEN** `session/new` lists only `factory`

#### Scenario: Repository defines `ext`
- **WHEN** the repository's harness configuration defines its own MCP server `ext`
- **THEN** the precedence is the harness's, the same as for a repository server named `factory`; this is accepted and checked by spike 1.2

### Requirement: Relay forwards messages unchanged
`factory-agent mcp-relay` SHALL forward every MCP message from stdio to the gateway endpoint as Streamable HTTP and every answer back to stdout with the same content. It SHALL connect directly to the gateway, not through the egress proxy, SHALL trust only the instance CA, SHALL send no credential, and SHALL open no listening socket.

#### Scenario: Call through the relay
- **WHEN** the harness calls `context7__get-library-docs` on `ext`
- **THEN** the relay posts the same JSON-RPC message to `https://<gateway>:8443/mcp` with the session id from `initialize`, and writes the gateway's answer to stdout

#### Scenario: Gateway unreachable
- **WHEN** the gateway cannot be reached for a request
- **THEN** the relay answers that request on stdout with a JSON-RPC error naming the cause, and keeps running

### Requirement: Relay framing and errors
The relay SHALL write exactly one compact JSON line per message to stdout, never interleaving lines. A gateway answer with an HTTP error status to a request SHALL become a JSON-RPC error for that request id. For a notification the relay SHALL write nothing to stdout, whatever the answer; an HTTP error status for a notification, or the gateway being unreachable, SHALL be logged on stderr.

#### Scenario: Pretty-printed answer
- **WHEN** the gateway's answer body contains newlines
- **THEN** the relay writes it as one line without them

#### Scenario: Gateway answers 403
- **WHEN** the gateway answers a `tools/call` with 403
- **THEN** the relay writes a JSON-RPC error for that request id naming status 403

#### Scenario: Notification
- **WHEN** the harness sends `notifications/initialized` and the gateway answers 202
- **THEN** the relay writes nothing to stdout

#### Scenario: Notification refused
- **WHEN** the harness sends `notifications/cancelled` and the gateway answers 400
- **THEN** the relay writes nothing to stdout and logs status 400 on stderr

### Requirement: Relay concurrency and lifetime
The relay SHALL handle requests concurrently, so a slow call does not delay other requests. It SHALL exit with status 0 when stdin ends, and SHALL exit non-zero with a message on stderr when its CA file cannot be read.

#### Scenario: Slow call and ping
- **WHEN** a call waits 100 s for the gateway and the harness sends `ping`
- **THEN** the `ping` answer is written at once

#### Scenario: Harness ends
- **WHEN** the harness closes the relay's stdin
- **THEN** the relay exits with status 0

#### Scenario: CA missing
- **WHEN** the relay starts with a `--ca` path that does not exist
- **THEN** it exits non-zero and names the path on stderr

#### Scenario: Proxy environment
- **WHEN** the relay runs with `HTTPS_PROXY` set to the gateway's proxy port
- **THEN** its requests go directly to the MCP endpoint and the egress log shows no `CONNECT` for them
