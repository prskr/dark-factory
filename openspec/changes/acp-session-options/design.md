# Design: ACP session options (reasoning effort, mode, live switching)

## Context

**The model is the persona's; the route is the provider's.** A persona stores `harness`, `model` and `model_provider_id` (`crates/df-db/src/catalog.rs`, `PersonaInput`). `build_assign` turns that into the harness environment or configuration document (`crates/df-agent-channel/src/assign.rs`, `inference_env`; profile table in `crates/df-core/src/harness.rs`; the OpenCode document in `crates/df-core/src/harness/opencode.rs`, which lists only the persona's model). The gateway builds the run's route from the persona's provider (`crates/df-gateway-control/src/inference_routes.rs`, `route`): the upstream of **every** API the provider offers, with the persona's model's wire API only deciding the default for `GET /v1/models`. The request path picks the API (`crates/df-gateway/src/inference/route.rs`), and the body is forwarded unchanged (`crates/df-gateway/src/inference/forward.rs`): the gateway does **not** check the request's model. A run can therefore already call any model the provider's credential allows; usage records name the response's model (`crates/df-gateway/src/inference/usage.rs`). That gap is recorded as TD-153 (D10).

**Reasoning effort exists for the minion only.** `minion_settings.reasoning_effort` (`crates/df-db/src/minion.rs`) is sent by the gateway's control-plane `Complete` call (`crates/df-gateway/src/inference/complete/wire.rs`). A run's route has no effort field, so a run cannot be given an effort through the gateway: the harness must do it.

**The runtime ignores the ACP side of it.** `setup_session` (`crates/factory-agent/src/harness.rs`) keeps only `session_id`, `is_resumed` and notices from `NewSessionResponse`/`LoadSessionResponse`, dropping `config_options` and `modes`. `forward_session_update` (`crates/factory-agent/src/runner.rs`) drops `CurrentModeUpdate` and `ConfigOptionUpdate`. Nothing calls `session/set_config_option` or `session/set_mode`; `AcpHarness.model` (`contract/proto/darkfactory/agent/v1/agent.proto`) is not read by the runtime.

**The precedent for a live command is `Interrupt`.** `POST /tasks/{key}/interrupt` (also served under `/chats/`, `crates/df-web/src/task_pages.rs`) calls `df_db::interrupt_turn`, which audits `run.interrupt` and publishes the `run_interrupt` notification; the replica holding the run's stream sends `ControlMessage.interrupt` (`crates/df-agent-channel/src/session.rs`). It is best effort and stores nothing. The precedent for a runtime report that is not a transcript event is `RuntimeTiming` (`AgentMessage` body 17): sequence, outbox, replay, ack. The open changes `acp-context-usage-bar` (`ContextUsage`) and `chat-slash-commands` (`AvailableCommands`) follow it too.

**What the pinned ACP crate offers.** The workspace uses `agent-client-protocol` 5.7.0 (schema 1.23.1). `SessionConfigOption` (with `category`), `SetSessionConfigOptionRequest`, `CurrentModeUpdate` and `ConfigOptionUpdate` are stable `v1` types with no feature gate; only the options-before-setup flow (`session/options`, `InitialSessionConfigOption`) is behind `unstable_session_options`, and v2 is behind `unstable_protocol_v2` (DF-220).

## Research: what the two harnesses report

Sources: **(run)** is the binary of `deploy/images/opencode-harness` (`OPENCODE_VERSION = "2.5.1"` in `MODULE.bazel`), driven over stdio with `initialize` and `session/new`; **(source)** is the published adapter `@agentclientprotocol/claude-agent-acp` 0.115.1, the version pinned in `deploy/images/claude-harness/package.json`, read from its `dist/`.

| | OpenCode 2.5.1 (run) | claude-agent-acp 0.115.1 (source) |
|---|---|---|
| `session/new` `configOptions`, in order | `model` (category `model`), `effort` (`thought_level`), `mode` (`mode`) | `model`, `effort` (`thought_level`), `fast` (`speed`), `ultracode`, `mode` (`mode`), `agent` |
| `modes` in the response | absent | `default` (Manual), `acceptEdits`, `plan`, plus `auto` and `bypassPermissions` when allowed |
| `model` values | every model of the enabled provider's `models` map (`df/m-one`, `df/m-two` with a two-model document) | Claude Code's models, narrowed by the `availableModels` settings allowlist and, for a gateway set through `providers/set`, by the gateway's `GET /v1/models` |
| `effort` values | `low`, `medium`, `high`, `default` | the model's `supportedEffortLevels` when the model reports `supportsEffort`, else absent |
| `mode` values | `build`, `plan` | the modes above |
| What `effort` changes | the provider request options of the AI SDK package (`reasoning_effort` in the body for `@ai-sdk/openai-compatible`; the thinking/effort settings for `@ai-sdk/anthropic`) | Claude Code's own flag settings (`effortLevel`); the adapter shapes the request |
| `session/set_config_option` before the first prompt | works; the result carries the complete option list; values stick | works (the option is set on the session, as any later call) |
| Unknown option / rejected value | `-32602 "unknown config option: nope"`, `-32602 "effort not found: bogus"` | `-32602` with a reason |
| `session/options` | `-32601`; not advertised in `initialize` | implemented and advertised (`sessionCapabilities.options`) |
| `session/set_mode` | accepted (empty result, no update notification) | accepted |

Verified by running: OpenCode's three options, the model list coming from the generated document, both `set_config_option` errors, that a mode/effort change before the first prompt is accepted, and the `plan` agent's permissions (`opencode debug agents`: `*` allow, `edit` deny outside its own plan directory, so shell commands stay allowed).

**Before the first prompt and between turns.** Both harnesses accept `session/set_config_option` while the session is idle — after setup and between two turns — and return the complete option list. The protocol also allows the call while the agent generates; this change does not use that (D7). Setting values before the first prompt was verified by running; a change between turns is the same call in the same idle state and was not exercised against a model (Task 1.2 does).

**Offering more than one model (for the follow-up, D10).** OpenCode lists exactly the models of the provider entry in its configuration document (verified with two models); a model on another wire API needs a second provider entry, because the npm package follows the wire API. claude-agent-acp restricts Claude Code's list to the `availableModels` allowlist of the settings (`applyAvailableModelsAllowlist` in `session-model.js`): an entry Claude Code does not know is listed under its own id, the `default` row always stays, and `ANTHROPIC_MODEL` decides the current model. Without an allowlist it lists Claude Code's built-in models.

**(unverified)** Everything above about claude-agent-acp was read from the pinned source, not observed: the adapter needs Node.js and the Claude Code binary, and neither exists in this sandbox. In particular, under Dark Factory's environment (`ANTHROPIC_BASE_URL`, `ANTHROPIC_MODEL=<the persona's model>`) it is unknown whether `effort` appears at all for a model id Claude Code does not know. Task 1.1 verifies it in the claude-harness image before the runtime code lands.

Appendix A holds the raw exchange of the OpenCode run.

## Goals / Non-Goals

**Goals:**

- A persona's reasoning effort and session mode reach every run through ACP, for both pinned harnesses, with no harness-specific configuration.
- A board member changes effort and mode of a task or chat from its message box, choosing among the values the agent offers, and the change holds for the running run and the task's later runs.
- Every change is visible in the transcript: one the board member made, one the agent made itself, and one the harness refused.

**Non-Goals:**

- Model selection (follow-up change; D10).
- A read-only plan run (backlog; D11).
- Changes while a turn runs (D7), pickers before a task's first run (D8).
- `session/options`, boolean options, `session/set_mode` (D3, D13).
- ACP v2 (DF-220).

## Decisions

Decisions are taken while writing this design and can be corrected in review. The scope (effort and mode with live switching now, models as a follow-up) is the board's decision of 2026-12-19.

### D1: Values are addressed by category, not by option id

ACP gives every option a harness-chosen `id` and an optional `category` (`mode`, `model`, `thought_level`, or a `_`-prefixed custom one). The categories are the protocol's meaning; ids are names (`effort` in both pinned harnesses today, but nothing promises it). Every value Dark Factory sends names a **category**; the runtime resolves it to the first option of that category in the latest list the agent reported. A category the agent does not report is an ignored option (D6).

Only two categories are **offered**: `thought_level` (shown as Effort) and `mode` (shown as Mode). Everything else the agent reports is dropped by the control plane before it is stored: `model` (D10), Claude's `speed`, `ultracode` and `agent`, and custom categories. Adding one is a constant change plus a value source.

### D2: Persona defaults, task choices on top

Two sources, in one direction:

- **Persona:** `personas.reasoning_effort` and `personas.session_mode`, both nullable `TEXT` with the minion's shape check (`^[a-z][a-z0-9_-]{0,31}$`, `df_db::minion::is_valid_reasoning_effort` reused, renamed to a shared shape check). Empty means the harness default. Not checked against the model: the levels differ per harness and model (`default` only in OpenCode, per-model lists in Claude Code), so only the agent knows them; a value it rejects becomes a notice (D6).
- **Task:** a new table `task_session_options (task_id, category, value, set_by, set_at)`, primary key `(task_id, category)`, one row per category a board member chose for this task or chat. Deleted with the task.

`Assign.harness.acp.config_options` is the persona's values with the task's rows replacing them per category, in the order `thought_level`, `mode`. So a chat in which a board member chose `high` keeps `high` in its next run, after the idle run ended, without anyone choosing again.

Harness settings documents (`harness.claudeCode.settingsJson`, the OpenCode document) are not a third source: Dark Factory sets its values after setup, so they win; the docs tell operators not to set effort or mode there.

### D3: `session/set_config_option` after setup, not setup parameters

After `session/new` or `session/load` and before the first prompt, the runtime sends one `session/set_config_option` per entry, in order. It does not send `configOptions` in the setup request: that is part of the unstable options-before-setup flow, and OpenCode 2.5.1 does not advertise it. After a load the values are set again, because a resumed session carries the previous run's state (claude restores its last mode). `session/set_mode` is not used: modes are superseded by the `mode` option and will be removed from the protocol.

### D4: Wire

```
// Assign (control plane -> runtime)
message SessionOptionValue {
  string category = 1;   // "thought_level" or "mode"
  string value = 2;      // a select value the agent offers
}
message AcpHarness {
  // ... existing fields ...
  // Start values, set after session setup and before the first prompt, in this order.
  repeated SessionOptionValue config_options = <n1>;
}

// ControlMessage body <n3>: a board member's change during a run.
message SetSessionOption {
  SessionOptionValue option = 1;
  string by = 2;         // display name of the board member, as in Interrupt
}

// AgentMessage body <n2>: what the agent offers, after setup and after every change.
message SessionOptions {
  repeated SessionOption options = 1;
}
message SessionOption {
  string id = 1;
  string name = 2;
  string category = 3;   // empty when the agent gives none
  string current_value = 4;
  repeated SessionOptionChoice choices = 5;
}
message SessionOptionChoice {
  string value = 1;
  string name = 2;
  string description = 3;
}
```

`SessionOptions` uses the sequence, outbox and replay like `RuntimeTiming`; the runtime sends the complete list of `select` options (grouped options flattened), and the control plane filters and bounds it (D5). `SetSessionOption` is best effort like `Interrupt` (D7). A control plane that does not know a body keeps the sequence and ignores it, so no version negotiation.

### D5: The control plane stores the run's latest offer

The channel session applies `SessionOptions` in its batch transaction: it keeps the options of the two offered categories (the first per category), bounds them as agent-controlled input (at most 50 choices per option; id, value and category at most 64 characters, names 100, descriptions 300; control characters removed; an option whose current value is not among its choices gets it added), and writes them as `runs.session_options jsonb` with a checked `UPDATE ... IS DISTINCT FROM`, publishing `RunChanged` only when the row changed. It is the run's state, not part of the conversation, so it is not a transcript item. The web renders names and descriptions as text through `maud` escaping.

### D6: A refused value is a warning notice, never a failed run

Each value fails on its own: no option of that category, a rejected value (`-32602`), or an adapter without the method (`-32601`, e.g. `fake-acp-agent`). The runtime emits one `harness.session_option_ignored` notice (level `WARNING`) naming the category, the value and the agent's message, and continues. Effort and mode are tuning; the persona's model and prompt are what the run is for.

### D7: Live changes apply between turns

The board member's change reaches the runtime as `SetSessionOption`. While no turn runs (after setup, awaiting input) the runtime applies it at once; during a turn it keeps the latest value per category and applies it after the turn ends, before the next prompt. ACP allows a change while the agent generates, but neither harness's behavior there is verified, and a model or effort change in the middle of a tool loop is hard to reason about. On success the runtime emits a `harness.session_option_set` notice ("Effort set to high by Ada", level `INFO`), on failure the ignored notice (D6), and then a new `SessionOptions` report.

Like `Interrupt`, the message is not stored or re-sent: if the runtime is reconnecting, the change does not reach this run. The task's choice is stored anyway (D2), so the next run gets it, and the picker shows the run's reported value, which stays the old one, so the board member sees it did not take and can choose again. Re-sending on reconnect is the alternative; it needs a pending-change state and is not worth it for a rare case with a visible result.

### D8: The pickers

The message box of tasks and chats (one composer, `composer_action` in `crates/df-web/src/task_pages/view.rs`) shows a compact select per offered option left of Send/Interrupt, labelled with the option's name from the agent ("Effort", "Session Mode"), its choices by name, selected on the reported current value. They come from the `session_options` of the task's latest run that has them, so they stay after an idle run ended and a chat shows them between runs. A task with no such run shows no pickers; the persona's defaults cover the first run.

Choosing a value posts `POST /tasks/{key}/session-option` (and under `/chats/`) with category and value, without a reload. The handler, through `df_db::set_session_option`:

1. rejects a category outside the two and a value that is not among the choices of the latest report (409, "Not offered by the agent");
2. upserts the task's row, audits `task.session_option` with the board member, category and value;
3. if the task's run is active, publishes the `run_session_option` notification, and the replica holding the stream sends `SetSessionOption`.

Who may: whoever may send a message to the task. The picker updates through `RunChanged` when the next report arrives. Interface details follow the composer's existing style and are reviewed with the interface-design skill in Task 6.3.

### D9: Changes the agent makes become notices

The runtime keeps the latest option list (from the setup response, every `set_config_option` result, and every update). On `current_mode_update` or `config_option_update` it compares with that list and emits one `harness.session_options_changed` notice naming only the options whose value changed, then a new `SessionOptions` report. Claude sends both updates for one mode change; the second one no longer differs and adds nothing. A change the runtime itself just made is not reported again, because the result of `set_config_option` already updated the list. A fallback model (claude switches after a refusal) shows in this notice, even though the picker does not offer models.

### D10: Model switching is a follow-up, and what it needs

This change filters the `model` category out (D1). Live model switching was not rejected; it needs four things this change does not build:

1. a list of allowed models per persona, a subset of the catalogue, with the persona's model as default;
2. that list in the harness configuration: OpenCode's provider `models` map (one provider entry per wire API), Claude Code's `availableModels`;
3. a gateway check that a request's model is in the run's list (TD-153);
4. dropping the filter of D1.

Without 2, OpenCode offers one model and claude-agent-acp offers Claude's built-in models, which are not the catalogue. Without 3, a picker would let a run call any model of the provider with no record of the choice beyond usage. The pickers, the task choices and `SetSessionOption` of this change need no change for it.

TD-153 exists today, independent of the picker: the harness can be told another model through its own configuration or by the agent itself. This change does not widen it.

### D11: Plan mode is advisory, and the docs say so

- OpenCode's `plan` agent denies only its `edit` tool; every other permission is `allow`, including shell commands, so `sed -i`, `git commit` and a push still work.
- claude-agent-acp's modes are Claude Code permission modes, and the runtime approves every permission request (`approve_permission` in `crates/factory-agent/src/harness.rs`). So `default`, `acceptEdits`, `auto` and `bypassPermissions` behave alike in a sandbox, and the agent's own "exit plan mode" request is approved without a human.

The picker offers what the agent reports, without filtering values; the docs explain that only `plan` changes behavior and that it is an instruction to the agent, not a guarantee. A guaranteed "propose only" run pairs the mode with a read-only workspace (`Workspace.read_only`, already used for chats and read-only subtasks): backlog.

### D12: Audit and transcript

A board member's choice is audited (`task.session_option`) whether or not a run is active; the transcript shows it only when a runtime applied it (`harness.session_option_set`), so the transcript records what the agent actually ran with. Notices are transcript items in the `transcript-items` change as they are today; no new transcript event.

### D13: Stable v1 only

No new `agent-client-protocol` feature (`unstable_session_options` stays off), no new protocol version, no `_meta` extension. `session/options` is not called: OpenCode answers `-32601`, and the setup response already carries the list.

## Risks

- A value the provider rejects (e.g. an effort the model does not take) fails the provider call, not the option call. The run shows the provider error; the docs point at the effort as the first suspect, as `REASONING_EFFORT_HINT` does for the minion.
- claude-agent-acp may not offer `effort` for a model id it does not know (unverified, Task 1.1). Then a `claude-code` persona on a non-Anthropic model gets the ignored notice on every run with an effort, and no Effort picker; noisy but correct.
- A board member's choice during a reconnect does not reach the running run (D7); the picker shows it.
- `jsonb` on `runs` is agent-controlled; it is bounded before storing (D5) and only rendered as text.
- The notice messages are English, as the existing notices are.

## Migration Plan

Additive: two nullable persona columns, one nullable run column, one new table; deploy the control plane first, then the runtime image. An old runtime ignores `config_options` and `SetSessionOption`, sends no report, so no pickers appear; an old control plane ignores `SessionOptions`. Rollback: revert; the columns and table stay unused or are dropped by a revert migration.

## Follow-ups

- Live model switching (D10): a follow-up change, proposed for the backlog at archive, together with TD-153.
- Read-only plan runs (D11): backlog, proposed at archive.

## Appendix A: the OpenCode 2.5.1 exchange

`opencode acp` with `OPENCODE_CONFIG_CONTENT` set to the document `render_config` produces for a provider with two models (`df/m-one`, `df/m-two`), driven over stdio with

```json
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1,"clientCapabilities":{}}}
{"jsonrpc":"2.0","id":2,"method":"session/new","params":{"cwd":"/tmp/oc-work","mcpServers":[]}}
```

answers (trimmed):

```json
{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentCapabilities":{"loadSession":true,"mcpCapabilities":{"http":true,"sse":false},"promptCapabilities":{"embeddedContext":true,"image":true},"sessionCapabilities":{"additionalDirectories":{},"close":{},"delete":{},"fork":{},"list":{},"resume":{}},"_meta":{"opencode/child-session-updates":true}},"authMethods":[{"description":"Run `opencode auth login` in the terminal","name":"Login with opencode","id":"opencode-login"}],"_meta":{"steering":{"supported":true}},"agentInfo":{"name":"OpenCode","version":"2.5.1"}}}
{"jsonrpc":"2.0","id":2,"result":{"sessionId":"ses_d7a631443ffeVax4uxdx7FyPU9","configOptions":[{"id":"model","name":"Model","category":"model","type":"select","currentValue":"df/m-one","options":[{"value":"df/m-one","name":"Dark Factory / m-one"},{"value":"df/m-two","name":"Dark Factory / m-two"}]},{"id":"effort","name":"Effort","description":"Available effort levels for this model","category":"thought_level","type":"select","currentValue":"default","options":[{"value":"low","name":"Low"},{"value":"medium","name":"Medium"},{"value":"high","name":"High"},{"value":"default","name":"Default"}]},{"id":"mode","name":"Session Mode","category":"mode","type":"select","currentValue":"build","options":[{"value":"build","name":"Build","description":"The default agent. Executes tools based on configured permissions."},{"value":"plan","name":"Plan","description":"Read-only agent for exploring the codebase and planning work before implementation."}]}]}}
```

In the same session, `session/set_config_option` with `{"configId":"mode","value":"plan"}` and then `{"configId":"effort","value":"high"}` each answered with the complete list, carrying `plan` and then `high` as the `currentValue`; `{"configId":"nope","value":"x"}` answered `{"code":-32602,"message":"Invalid params: unknown config option: nope","data":{"configId":"nope"}}`; `{"configId":"effort","value":"bogus"}` answered `{"code":-32602,"message":"Invalid params: effort not found: bogus","data":{"effort":"bogus"}}`; `session/options` answered `{"code":-32601,"message":"\"Method not found\": session/options"}`.
