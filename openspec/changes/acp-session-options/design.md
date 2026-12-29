# Design: ACP session options (reasoning effort, mode, live switching)

## Context

**The model is the persona's; the route is the provider's.** A persona stores `harness`, `model` and `model_provider_id` (`crates/df-db/src/catalog.rs`, `PersonaInput`). `build_assign` turns that into the harness environment or configuration document (`crates/df-agent-channel/src/assign.rs`, `inference_env`; profile table in `crates/df-core/src/harness.rs`; the OpenCode document in `crates/df-core/src/harness/opencode.rs`, which lists only the persona's model). The gateway builds the run's route from the persona's provider (`crates/df-gateway-control/src/inference_routes.rs`, `route`): the upstream of **every** API the provider offers, with the persona's model's wire API only deciding the default for `GET /v1/models`. The request path picks the API (`crates/df-gateway/src/inference/route.rs`), and the body is forwarded unchanged (`crates/df-gateway/src/inference/forward.rs`): the gateway does **not** check the request's model. A run can therefore already call any model the provider's credential allows; usage records name the response's model (`crates/df-gateway/src/inference/usage.rs`). That gap is recorded as TD-161 (D10).

**Reasoning effort exists for the minion only.** `minion_settings.reasoning_effort` (`crates/df-db/src/minion.rs`) is sent by the gateway's control-plane `Complete` call (`crates/df-gateway/src/inference/complete/wire.rs`). A run's route has no effort field, so a run cannot be given an effort through the gateway: the harness must do it.

**The runtime ignores the ACP side of it.** `setup_session` (`crates/factory-agent/src/harness.rs`) keeps only `session_id`, `is_resumed` and notices from `NewSessionResponse`/`LoadSessionResponse`, dropping `config_options` and `modes`. `forward_session_update` (`crates/factory-agent/src/runner.rs`) drops `CurrentModeUpdate` and `ConfigOptionUpdate`. Nothing calls `session/set_config_option` or `session/set_mode`; `AcpHarness.model` (`contract/proto/darkfactory/agent/v1/agent.proto`) is not read by the runtime.

**Precedents.** A live command: `POST /tasks/{key}/interrupt` (also under `/chats/`, `crates/df-web/src/task_pages.rs`) calls `df_db::interrupt_turn`, which audits `run.interrupt` and publishes the `run_interrupt` notification; the replica holding the run's stream sends `ControlMessage.interrupt` (`crates/df-agent-channel/src/session.rs`). It is best effort, stores nothing, and the runtime drops an `Interrupt` outside a turn, because a turn subscribes to it when it starts. A runtime report that is not a transcript event: `RuntimeTiming` (`AgentMessage` body 17) and `ContextUsage` (body 19, merged with `acp-context-usage-bar`, stored with `df_db::runs::set_context_usage` as `UPDATE ... IS DISTINCT FROM` and `RunChanged` only on change). An agent-reported list shown in the composer: the open change `chat-slash-commands` (`AvailableCommands`, stored per project and persona in `harness_commands`).

**What the pinned ACP crate offers.** The workspace uses `agent-client-protocol` 5.7.0 (schema 1.23.1). `SessionConfigOption` (with `category`), `SetSessionConfigOptionRequest`, `CurrentModeUpdate`, `ConfigOptionUpdate` and boolean options (`SessionConfigKind::Boolean`) are stable `v1` types with no feature gate; only the options-before-setup flow (`session/options`, `InitialSessionConfigOption`) is behind `unstable_session_options`, and v2 is behind `unstable_protocol_v2` (DF-220).

## Research: what the three harnesses report

Sources: **OpenCode** is the binary of `deploy/images/opencode-harness` (`OPENCODE_VERSION = "2.5.1"` in `MODULE.bazel`), run over stdio with `initialize` and `session/new` (Appendix A). **claude-agent-acp** is `@agentclientprotocol/claude-agent-acp` 0.118.1, the version pinned in `deploy/images/claude-harness/package.json`, run over stdio in a sandbox of the claude harness image with the run environment (`ANTHROPIC_BASE_URL` of the gateway, `ANTHROPIC_MODEL`), without a prompt (Appendix B: recorded by the first review DF-116 with 0.115.1, repeated by the second review DF-165 with the pinned 0.118.1, same behavior), and read from its `dist/`. **Mistral Vibe** is `vibe-acp` 3.2.9 (`VIBE_VERSION` in `MODULE.bazel`), run over stdio by the authoring task with the generated run configuration (`.vibe/config.toml` as `render_config` in `crates/df-core/src/harness/mistral_vibe.rs` produces it) and no prompt (Appendix C). All three profiles are in `crates/df-core/src/harness.rs`; the native `df-harness` of `full-harness-mode` is not scheduled and reports nothing yet.

| | OpenCode 2.5.1 | claude-agent-acp 0.118.1 |
|---|---|---|
| `session/new` `configOptions`, in order | `model` (category `model`), `effort` (`thought_level`), `mode` (`mode`) | `model` (`model`), `effort` (`thought_level`), `fast` (`speed`, absent for an unknown model), `ultracode` (`model_config`), `mode` (`mode`); `agent` only when custom agents exist |
| `model` values | every model of the enabled provider's `models` map (`df/m-one`, `df/m-two` with a two-model document) | `default`, `opus`, `fable`, `sonnet`, `haiku`, plus the `ANTHROPIC_MODEL` id when Claude Code does not know it (`glm-5.3`, "Custom model"); narrowed by the `availableModels` settings allowlist |
| `effort` values | `low`, `medium`, `high`, `default` | `default`, `low`, `medium`, `high`, `xhigh`, `max` — also for a model id Claude Code does not know (`glm-5.3`) |
| `mode` values; current in a new session | `build`, `plan`; `build` | `default`, `acceptEdits`, `plan`, `auto`, `bypassPermissions`; `auto` |
| What `effort` changes | the provider request options of the AI SDK package (`reasoning_effort` in the body for `@ai-sdk/openai-compatible`; the thinking/effort settings for `@ai-sdk/anthropic`) | Claude Code's own setting (`effortLevel`); the adapter shapes the request |
| `session/set_config_option` before the first prompt | works; the result carries the complete option list | works; the result carries the complete option list |
| Order of update and result | no update notification for a change the client made | `current_mode_update` arrives **before** the result of `set_config_option(mode, …)`; `config_option_update` for `effort` arrives **after** its result |
| Unknown option / rejected value | `-32602 "unknown config option: nope"`, `-32602 "effort not found: bogus"` | `-32602 "Unknown config option: nope"`, `-32602 "Invalid value for config option effort: bogus"` |
| `session/options` | `-32601`; not advertised | implemented and advertised (`sessionCapabilities.options`) |
| `session/set_mode` | accepted (empty result, no update notification) | accepted (empty result) |

**Mistral Vibe 3.2.9** reports `mode` (`ask`, `accept-edits`, `auto-approve`), `model` and `thinking` (`thought_level`). With the generated run configuration the current values follow it: the mode is `auto-approve` (from `default_approval_policy`), the model option lists only the persona's model, and `thinking` offers the thinking levels of that model (`off`, `low`, `medium`, `high`, `max` for the probed model; current `off`). It has no `plan` mode: its modes are permission modes, like Claude's. `session/set_config_option` (with `sessionId`) before the first prompt works and returns the complete list, sending `config_option_update` **before** the result; `session/options` answers `-32601`. An unlisted value behaves differently per option: an unlisted `mode` is **refused** (`-32602`), but an unlisted `thinking` value is **accepted** and added to its own list. So without the rule of D6 (the runtime does not send a value the agent did not list) the ignored notice would not fire for a bad `thinking` value.

Also verified for OpenCode: the `plan` agent's permissions (`opencode debug agents`: `*` allow, `edit` deny outside its own plan directory, so shell commands stay allowed).

**Before the first prompt and between turns.** All three harnesses accept `session/set_config_option` while the session is idle — after setup and between two turns — and return the complete option list. The protocol also allows the call while the agent generates; this change does not use that (D7). Not yet observed: that a value set between two prompts reaches the upstream request, and claude's mode after `session/load`. Task 1.1 checks both with a prompt through the gateway.

**Offering more than one model (for the follow-up, D10).** OpenCode lists exactly the models of the provider entry in its configuration document; a model on another wire API needs a second provider entry, because the npm package follows the wire API. claude-agent-acp restricts Claude Code's list to the `availableModels` allowlist of the settings (`applyAvailableModelsAllowlist` in `session-model.js`): an entry Claude Code does not know is listed under its own id, and the `default` row always stays — it means Claude Code's default model ("Opus"), not the persona's.

## Goals / Non-Goals

**Goals:**

- A persona's reasoning effort and session mode reach every run through ACP, for all three pinned harnesses, with no harness-specific configuration.
- A board member sets effort and mode of a task or chat from its message box, choosing among the values the persona's harness offers, and the setting holds for the running run and the task's later runs.
- Every change is visible in the transcript: one a board member made, one the agent made itself, and one the harness refused.

**Non-Goals:**

- Model selection (follow-up change; D10).
- A read-only plan run (backlog; D11).
- Changes while a turn runs (D7).
- `session/options` and `session/set_mode` (D3, D13); boolean options (no pinned harness uses one for effort or mode).
- ACP v2 (DF-220).

## Decisions

Decisions are taken while writing this design and can be corrected in review. The scope (effort and mode with live switching now, models as a follow-up) is the board's decision of 2026-12-19; the review task DF-116 shaped D2, D5, D7, D8 and D9.

### D1: Values are addressed by category, not by option id

ACP gives every option a harness-chosen `id` and an optional `category` (`mode`, `model`, `thought_level`, or a custom one). The categories are the protocol's meaning; ids are names (`effort` in OpenCode and claude-agent-acp, `thinking` in Mistral Vibe, but nothing promises it). Every value Dark Factory sends names a **category**; the runtime resolves it to the first option of that category in the option list of the setup response. A category the agent does not report is an ignored option (D6).

Only two categories are **offered**: `thought_level` (shown as Effort) and `mode` (shown as Mode). Everything else is dropped by the control plane before it is stored: `model` (D10), Claude's `speed` and `model_config`, and custom categories. Adding one is a constant change plus a value source.

### D2: Persona defaults, task choices on top

Two sources, in one direction:

- **Persona:** `personas.reasoning_effort` and `personas.session_mode`, both nullable `TEXT`. Empty means the harness default. Both use the session-option value shape `^[A-Za-z][A-Za-z0-9_.-]{0,63}$` (a new `df_db` check; the minion keeps its own lowercase check), because Claude's modes are camelCase (`acceptEdits`, `bypassPermissions`) and the D5 bound is 64 characters. Not checked against the model: the values differ per harness and model, so only the agent knows them; a value it does not list or rejects becomes a notice (D6).
- **Task:** a new table `task_session_options (task_id, category, value, set_by, set_at)`, primary key `(task_id, category)`, one row per category a board member chose for this task or chat. Deleted with the task.

`Assign.harness.acp.config_options` is the persona's values with the task's rows replacing them per category, in the order `thought_level`, `mode`. A chat in which a board member chose `high` keeps `high` in its next run, after the idle run ended.

**The stored setting wins over the live state.** The task's row (or the persona's value) is what every run of the task starts with. A change the agent makes itself — leaving plan mode through its own approved permission request, a `/plan` or `/model` a board member typed, claude's fallback model — is reported (D9) but does not change the task's row, so the next run starts with the setting again. A board member who wants the agent's change to stick chooses it in the picker.

Harness settings documents (`harness.claudeCode.settingsJson`, the OpenCode document) are not a third source: Dark Factory sets its values after setup, so they win; the docs tell operators not to set effort or mode there.

### D3: `session/set_config_option` after setup, not setup parameters

After `session/new` or `session/load` and before the first prompt, the runtime sends one `session/set_config_option` per entry, in order. It does not send `configOptions` in the setup request: that is part of the unstable options-before-setup flow, and OpenCode 2.5.1 does not advertise it. After a load the values are set again, because a resumed session carries the previous run's state. `session/set_mode` is not used: modes are superseded by the `mode` option and will be removed from the protocol.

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
  repeated SessionOptionValue config_options = 13;   // next free field of AcpHarness
}

// ControlMessage body <n3>: a board member's change during a run. 21 is the next free
// body number of ControlMessage (after SignResponse 20); <n2> likewise is 21 or later
// (after JobEnded 20), depending on the still-open chat-slash-commands body.
message SetSessionOption {
  SessionOptionValue option = 1;
  string by = 2;         // display name of the board member, as in Interrupt
}

// AgentMessage body <n2>: what the agent offers, once per run after session setup.
message SessionOptions {
  repeated SessionOption options = 1;
}
message SessionOption {
  string id = 1;
  string name = 2;
  string category = 3;   // empty when the agent gives none
  repeated SessionOptionChoice choices = 4;
}
message SessionOptionChoice {
  string value = 1;
  string name = 2;
  string description = 3;
}
```

`SessionOptions` uses the sequence, outbox and replay like `RuntimeTiming` and `ContextUsage`; it carries the `select` options (grouped options flattened) of the **setup response, before any start value is set**, and no current values, because the picker shows the setting, not the live state (D8). `SetSessionOption` is best effort like `Interrupt` (D7). A control plane that does not know a body keeps the sequence and ignores it, so no version negotiation.

### D5: The offer is stored per project and persona

The offered choices depend on the persona's harness and model, and on the repository (Claude Code reads the repository's `.claude/settings.json`, which can narrow the lists), not on one run. The control plane stores the latest offer as `persona_session_options (project_id, persona_id, options jsonb, updated_at)`, primary key `(project_id, persona_id)`, the same key `chat-slash-commands` uses for its `harness_commands`. Consequences:

- The pickers appear on every task and chat of a persona that ran in the project before, including between runs and before a task's next run. A persona that never ran in the project shows none; its persona defaults still apply.
- A stale offer after a model change of the persona is replaced by the next run's report; a choice that is no longer offered is not sent and becomes a notice (D6).

The channel session applies `SessionOptions` in its batch transaction: it keeps the first option of each offered category, bounds it as agent-controlled input (at most 50 choices; id, value and category at most 64 characters, names 100, descriptions 300; control characters removed), and upserts with `IS DISTINCT FROM`. One bounding helper can serve this and `AvailableCommands`, whichever lands second. The web renders names and descriptions as text through `maud` escaping, attributes included.

### D6: A refused value is a warning notice, never a failed run

Each value fails on its own: no option of that category, a value that is not among the choices the setup response listed, a rejected value (`-32602`), or an adapter without the method (`-32601`, e.g. `fake-acp-agent`). **The runtime does not send a value the agent did not list**: it compares every start value and every live change with the choices of the setup response and emits the ignored notice instead. Mistral Vibe accepts an unlisted `thinking` value silently (Research), so without this rule a bad persona default or task choice would reach the provider unnoticed; with it, all three harnesses behave alike. The runtime emits one `harness.session_option_ignored` notice (level `WARNING`) naming the category, the value and the reason, and continues. Effort and mode are tuning; the persona's model and prompt are what the run is for.

### D7: Live changes apply when the session is idle, after the start values

The board member's change reaches the runtime as `SetSessionOption`. The runtime receives it from the moment the channel is up, not only during turns (unlike `Interrupt`), and keeps the latest value per category until the session is idle:

- received before the start values are applied (during setup): applied right after them, so a newer choice is not overwritten by the older start value from `Assign`;
- received during a turn: applied after the turn ends, before the next prompt;
- received while the run awaits input: applied at once.

On success the runtime emits a `harness.session_option_set` notice ("Effort set to high by Ada", level `INFO`), on failure the ignored notice (D6). ACP allows a change while the agent generates, but no harness's behavior there is verified, and an effort or mode change in the middle of a tool loop is hard to reason about.

Like `Interrupt`, the message is not stored or re-sent: if the runtime is reconnecting, the change does not reach this run. The task's row is stored anyway (D2), so the next run starts with it; the transcript then lacks the "set" notice for this run. Re-sending on reconnect needs a pending-change state and is not worth it for a rare case.

### D8: The pickers show the setting

The pickers go into the `pickers` place of the shared composer (`crates/df-web/src/components/composer.rs`, change `shared-composer`, built first) — the toolbar row between `start` and `action` — not into `composer_action`, which the stream replaces and which holds Send and Interrupt. One compact select per offered option of the task's persona in its project (D5), labelled with the option's name from the agent ("Effort", "Session Mode"). Its entries are "Default" first — labelled "Default (high)" when the persona has a value — and then the agent's choices by name. The selected entry is the task's choice, or "Default" without one. The picker shows the **setting** (what the next run starts with and what the board member last chose); what the agent actually does is in the transcript (`harness.session_option_set`, `harness.session_options_changed`). Without an offer no picker is shown.

The pickers shrink and cut their labels (shared-composer D3: `pickers` is `min-w-0 flex-1`, `start` and `action` never shrink), and they are hidden while a queued message is edited, because "Save" is wider than Send. Task 6.3 checks 390 px and a transcript column of 360 px.

The pickers are part of the page, not of a region the stream replaces: a newly reported offer (the first run of a persona in a project) and a choice made in another tab show **after a reload**. On a 409 the select goes back to the stored setting, because nothing was stored.

Choosing posts `POST /tasks/{key}/session-option` (and under `/chats/`) with category and value, without a reload. The handler, through `df_db::set_session_option`:

1. rejects a category outside the two and a value that is not among the offered choices (409, "Not offered by the agent");
2. upserts the task's row, or deletes it for "Default", and audits `task.session_option` with the board member, category and value (empty for "Default");
3. if the task's run is active, publishes the `run_session_option` notification, and the replica holding the stream sends `SetSessionOption` with the chosen value — for "Default", the persona's value, or nothing when the persona has none (the harness default is not known; the change applies from the next run).

Who may: whoever may send a message to the task. Interface details follow the composer's existing style and are reviewed with the interface-design skill in Task 6.3.

### D9: Changes the agent makes become notices

The runtime keeps the latest option list (from the setup response, every `set_config_option` result, and every update). On `current_mode_update` or `config_option_update` it compares with that list and emits one `harness.session_options_changed` notice naming only the options whose value changed. Claude sends both updates for one mode change; the second one no longer differs and adds nothing.

A change the runtime itself requested is not reported as the agent's: while a `set_config_option` for an option is in flight, an update that sets that option to the requested value is the runtime's own and only updates the list. This is needed because claude sends `current_mode_update` before the result of the call, and Mistral Vibe sends `config_option_update` before the result as well (Research). A fallback model (claude switches after a refusal) shows in this notice, even though the picker does not offer models.

### D10: Model switching is a follow-up, and what it needs

This change filters the `model` category out (D1). Live model switching was not rejected; it needs four things this change does not build:

1. a list of allowed models per persona, a subset of the catalogue, with the persona's model as default;
2. that list in the harness configuration: OpenCode's provider `models` map (one provider entry per wire API), Claude Code's `availableModels` — with claude's always-present `default` row (Claude Code's default model, not the persona's) hidden or mapped to the persona's model;
3. a gateway check that a request's model is in the run's list (TD-161);
4. dropping the filter of D1.

Without 2, OpenCode offers one model and claude-agent-acp offers Claude's built-in models, which are not the catalogue. Without 3, a picker would let a run call any model of the provider with no record of the choice beyond usage. The pickers, the task choices and `SetSessionOption` of this change need no change for it.

TD-161 exists today, independent of the picker: the agent can switch model through its own ACP option or configuration. This change does not widen it.

### D11: Plan mode is advisory, and the docs say so

- OpenCode's `plan` agent denies only its `edit` tool; every other permission is `allow`, including shell commands, so `sed -i`, `git commit` and a push still work.
- claude-agent-acp's modes are Claude Code permission modes (a new session starts in `auto`), and the runtime approves every permission request (`approve_permission` in `crates/factory-agent/src/harness.rs`). So `default`, `acceptEdits`, `auto` and `bypassPermissions` behave alike in a sandbox, and the agent's own "exit plan mode" request is approved without a human (D2: the task's setting stays `plan`). Mistral Vibe has no `plan` mode at all: its `ask`, `accept-edits` and `auto-approve` are permission modes, and a run starts in `auto-approve` (the generated configuration sets `default_approval_policy`). Whether `ask` behaves alike under the runtime's approval of every permission request is **not verified**; task 1.1 checks a Vibe prompt with a tool call in mode `ask`.

The picker offers what the agent reports, without filtering values; the docs explain that only `plan` changes behavior and that it is an instruction to the agent, not a guarantee. A guaranteed "propose only" run pairs the mode with a read-only workspace (`Workspace.read_only`, already used for chats and read-only subtasks): backlog.

### D12: Audit and transcript

A board member's choice is audited (`task.session_option`) whether or not a run is active; the transcript shows it only when a runtime applied it (`harness.session_option_set`), so the transcript records what the agent actually ran with. Notices are transcript items as they are today; no new transcript event.

### D13: Stable v1 only

No new `agent-client-protocol` feature (`unstable_session_options` stays off), no new protocol version, no `_meta` extension. `session/options` is not called: OpenCode and Mistral Vibe answer `-32601`, and the setup response already carries the list.

## Risks

- **Offered is not accepted.** claude-agent-acp offers `xhigh` and `max` also for a model Claude Code does not know (Research), and a provider may reject the resulting request. The agent accepts the option, so there is no ignored notice; the provider call fails, and because the choice is stored on the task it fails again in later runs until someone picks another value. Mitigation: the docs, the `harness.session_option_set` notice and the persona field's help name the effort as the first suspect when provider calls fail after a change, as `REASONING_EFFORT_HINT` does for the minion.
- Whether a `thinking` value Mistral Vibe accepts reaches the upstream request is unknown (Research); task 1.1 checks it with a prompt. The runtime does not send a value the agent did not list (D6), so a persona default or a stored task choice that is not offered — for example `xhigh` chosen under Claude Code, then the persona moves to Vibe — becomes an ignored notice instead of reaching the provider.
- A board member's choice during a reconnect does not reach the running run (D7); it applies from the next run.
- A stale offer (D5) can list a value the current model no longer offers; the runtime does not send it and emits the ignored notice (D6).
- `persona_session_options.options` is agent-controlled; it is bounded before storing (D5) and only rendered as text.
- The notice messages are English, as the existing notices are.

## Migration Plan

Additive: two nullable persona columns, two new tables; deploy the control plane first, then the runtime image. An old runtime ignores `config_options` and `SetSessionOption` and sends no report, so no pickers appear; an old control plane ignores `SessionOptions`. Rollback: revert; the columns and tables stay unused or are dropped by a revert migration.

## Follow-ups

- Live model switching (D10): a follow-up change, proposed for the backlog at archive, together with TD-161.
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

## Appendix B: the claude-agent-acp 0.118.1 exchange

Recorded by the first review DF-116 with 0.115.1 in the claude harness image (`/opt/harness/claude-code`), with a fresh `HOME`, driving `initialize`, `session/new` and a list of `session/set_config_option` calls over stdio, no prompt; repeated by the second review DF-165 with the pinned 0.118.1, same options, values, error codes and order of update and result. Trimmed to id, category, current value and values.

`ANTHROPIC_MODEL=claude-opus-5-5`:

```text
NEW configOptions [{"id":"model","cat":"model","cur":"opus","vals":["default","opus","fable","sonnet","haiku"]},
 {"id":"effort","cat":"thought_level","cur":"default","vals":["default","low","medium","high","xhigh","max"]},
 {"id":"fast","cat":"speed","cur":"off","vals":["off","on"]},
 {"id":"ultracode","cat":"model_config","cur":"off","vals":["on","off"]},
 {"id":"mode","cat":"mode","cur":"auto","vals":["default","acceptEdits","plan","auto","bypassPermissions"]}]
NOTIFY {"sessionUpdate":"current_mode_update","currentModeId":"plan"}      (before the result below)
SET mode plan -> [... {"id":"mode","cur":"plan"} ...]
SET effort high -> [... {"id":"effort","cur":"high"} ...]
SET effort bogus -> {"code":-32602,"message":"Invalid params: Invalid value for config option effort: bogus"}
SET nope x -> {"code":-32602,"message":"Invalid params: Unknown config option: nope"}
NOTIFY {"sessionUpdate":"config_option_update", ... effort currentValue "high" ...}   (after its result)
set_mode plan -> {}
```

`ANTHROPIC_MODEL=glm-5.3` (an id Claude Code does not know):

```text
NEW configOptions [{"id":"model","cur":"glm-5.3","vals":["default","opus","fable","sonnet","haiku","glm-5.3"]},
 {"id":"effort","cat":"thought_level","cur":"default","vals":["default","low","medium","high","xhigh","max"]},
 {"id":"ultracode","cat":"model_config",...},{"id":"mode","cat":"mode","cur":"auto",...}]
SET effort high -> ... "cur":"high"
```

## Appendix C: the Mistral Vibe 3.2.9 exchange

`vibe-acp` from `/opt/harness/mistral-vibe` (`VIBE_VERSION = "3.2.9"` in `MODULE.bazel`), driven over stdio by the authoring task with `initialize`, `session/new` and `session/set_config_option` (with `sessionId`), no prompt. The `HOME` carries the generated run configuration: `.vibe/config.toml` as `render_config` in `crates/df-core/src/harness/mistral_vibe.rs` produces it (provider `df` at a dummy gateway URL, the persona's model `df/m-one` as the only model, `default_approval_policy = "auto-approve"`, every network feature off) and `.vibe/trusted_folders.toml`. Trimmed to id, category, current value and values.

```text
NEW configOptions [{"id":"mode","cat":"mode","cur":"auto-approve","vals":["ask","accept-edits","auto-approve"]},
 {"id":"model","cat":"model","cur":"df/m-one","vals":["df/m-one"]}   (meta thinking_levels: off, low, medium, high, max),
 {"id":"thinking","cat":"thought_level","cur":"off","vals":["off","low","medium","high","max"]}]
SET mode plan -> {"code":-32602,"message":"Unsupported config option mode='plan'"}   (unlisted mode refused)
SET mode bogus -> {"code":-32602,"message":"Unsupported config option mode='bogus'"}
NOTIFY {"sessionUpdate":"config_option_update", ... thinking currentValue "bogus" ...}   (before the result below)
SET thinking bogus -> [... {"id":"thinking","cur":"bogus"} ...]   (accepted; "bogus" added to its list)
SET nope x -> {"code":-32602,"message":"Unsupported config option nope='x'"}
session/options -> {"code":-32601,"message":"Method not found"}
```

With a fresh `HOME` without the generated configuration the same binary reports the built-in `mistral-large-4-0` as the only model, `thinking` `low`/`medium`/`high` (current `high`) and mode current `accept-edits`: the current values and the thinking levels follow the configuration, not the binary.
