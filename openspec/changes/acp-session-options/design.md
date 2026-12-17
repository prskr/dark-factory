# Design: ACP session options (reasoning effort, modes)

## Context

**The model is the persona's, and one run has one gateway route.** A persona stores `harness`, `model` and `model_provider_id` (`crates/df-db/src/catalog.rs`, `PersonaInput`). `build_assign` turns that into the harness environment or configuration document (`crates/df-agent-channel/src/assign.rs`, `inference_env`; profile table in `crates/df-core/src/harness.rs`; the OpenCode document in `crates/df-core/src/harness/opencode.rs`). The gateway builds the run's route from the persona's model's provider and wire API (`crates/df-gateway-control/src/inference_routes.rs`, `route`), then forwards request bodies unchanged (`crates/df-gateway/src/inference/forward.rs`).

**Reasoning effort exists for the minion only.** `minion_settings.reasoning_effort` (`crates/df-db/src/minion.rs`) is sent by the gateway's control-plane `Complete` call (`crates/df-gateway/src/inference/complete/wire.rs`). A run's route has no effort field, so a run cannot be given an effort through the gateway at all: the harness must do it.

**The runtime ignores the ACP side of it.** `setup_session` (`crates/factory-agent/src/harness.rs`) keeps only `session_id`, `is_resumed` and notices from `NewSessionResponse`/`LoadSessionResponse`, dropping `config_options` and `modes`. `forward_session_update` (`crates/factory-agent/src/runner.rs`) translates text, thoughts, tool calls and plans and returns on everything else, so `CurrentModeUpdate` and `ConfigOptionUpdate` are dropped. Nothing in the workspace calls `session/set_config_option` or `session/set_mode`; `AcpHarness.model` (`contract/proto/darkfactory/agent/v1/agent.proto`) is not read by the runtime.

**What the pinned ACP crate offers.** The workspace uses `agent-client-protocol` 5.7.0 (schema 1.23.1). `SessionConfigOption`, `SessionModeState`, `SetSessionConfigOptionRequest`, `CurrentModeUpdate` and `ConfigOptionUpdate` are stable `v1` types with no feature gate; only the options-before-setup flow (`session/options`, `InitialSessionConfigOption`) is behind `unstable_session_options`, and v2 is behind `unstable_protocol_v2` (DF-220).

## Research: what the two harnesses report

Sources: **(run)** is the binary of `deploy/images/opencode-harness` (`OPENCODE_VERSION = "2.5.1"` in `MODULE.bazel`), driven here over stdio with `initialize` and `session/new`; **(source)** is the published adapter `@agentclientprotocol/claude-agent-acp` 0.115.1, the version pinned in `deploy/images/claude-harness/package.json`, read from its `dist/`.

| | OpenCode 2.5.1 (run) | claude-agent-acp 0.115.1 (source) |
|---|---|---|
| `session/new` `configOptions`, in order | `model` (category `model`), `effort` (`thought_level`), `mode` (`mode`) | `model`, `effort` (`thought_level`), `fast` (`speed`), `ultracode`, `mode` (`mode`), `agent` |
| `modes` in the response | absent | `default` (Manual), `acceptEdits`, `plan`, plus `auto` and `bypassPermissions` when allowed |
| `model` values | every model of the enabled provider's `models` map (`df/m-one`, `df/m-two` with a two-model document) | Claude Code's models, narrowed by `availableModels` settings and, for a gateway set through `providers/set`, by the gateway's `GET /v1/models` |
| `effort` values | `low`, `medium`, `high`, `default` | the model's `supportedEffortLevels` when the model reports `supportsEffort`, else absent |
| What `effort` changes | the provider request options of the AI SDK package (`reasoning_effort` in the body for `@ai-sdk/openai-compatible`; the thinking/effort settings for `@ai-sdk/anthropic`) | Claude Code's own flag settings (`effortLevel`); the adapter shapes the request |
| `session/set_config_option` before the first prompt | works; the result carries the complete option list; values stick | works (the option is set on the session, as any later call) |
| Unknown option / rejected value | `-32602 "unknown config option: nope"`, `-32602 "effort not found: bogus"` | `-32602` with a reason |
| `session/options` | `-32601`; not advertised in `initialize` | implemented and advertised (`sessionCapabilities.options`) |
| `session/set_mode` | accepted (empty result, no update notification) | accepted |

Verified by running: OpenCode's three options, the model list coming from the generated document, both `set_config_option` errors, that a mode/effort change before the first prompt is accepted, and the `plan` agent's permissions (`opencode debug agents`: `*` allow, `edit` deny outside its own plan directory, so shell commands stay allowed).

**Before the first prompt and between turns.** Both harnesses accept `session/set_config_option` while the session is idle — the state after setup and the state between two turns — and return the complete option list. The protocol also allows the call while the agent generates; this change does not use that. Setting values before the first prompt was verified by running; a change between turns is the same call in the same idle state and was not exercised against a model.

**(unverified)** Everything above about claude-agent-acp was read from the pinned source, not observed: the adapter needs Node.js and the Claude Code binary, and neither exists in this sandbox. In particular, under Dark Factory's environment (`ANTHROPIC_BASE_URL`, `ANTHROPIC_MODEL=<the persona's model>`) it is unknown whether `effort` appears at all for a model id Claude Code does not know, and which names the `model` option lists. Task 1.1 of this change verifies both in the claude-harness image before the runtime code lands.

Appendix A holds the raw exchange of the OpenCode run.

## Goals / Non-Goals

**Goals:**

- A persona's reasoning effort reaches the run through ACP, for both pinned harnesses, with no harness-specific configuration.
- One protocol field for run-level session option values, so a mode or another option needs no protocol change.
- A run whose harness ignores an option says so in the transcript instead of silently using something else.
- A mode change the agent makes itself (plan to build) is visible in the transcript.

**Non-Goals:**

- Changing options during a run (backlog, proposed at archive).
- Starting a run in plan mode (backlog, proposed at archive; D9).
- Model selection through ACP (rejected; D8).
- `session/options`, boolean options, `session/set_mode` (D2, D10).
- ACP v2 (DF-220).

## Decisions

Decisions are taken while writing this design and can be corrected in review.

### D1: This change sets the effort; the option channel is generic

The runtime applies whatever values `Assign` carries; the control plane fills them from the persona's reasoning effort only. A mode, an option per run, or a project default then needs a value source, not a protocol change.

Alternative cut: runtime and protocol only, with no persona field. Rejected because nothing would set a value and the feature could not be reviewed for its effect.

### D2: `session/set_config_option` after setup, not setup parameters

The runtime creates or loads the session and then sends one `session/set_config_option` per requested value, in order, before the first prompt (D5). It does not send `configOptions` in `session/new`/`session/load`, although claude-agent-acp accepts them: that path is part of the options-before-setup flow, is gated by `sessionCapabilities.options` in the spec, and OpenCode 2.5.1 does not advertise it. One path works for both pinned harnesses and for a harness that reports no options at all.

`session/set_mode` is not used: OpenCode accepts it, but session modes are superseded by the `mode` config option and will be removed from the protocol, so a mode would travel as a `mode` entry of the same list.

### D3: One ordered list in `Assign`, strings only

```
message SessionConfigValue {   // new message: field numbers may be assigned
  string id = 1;               // the option id the agent reports, e.g. "effort"
  string value = 2;            // a select value; booleans are not used in this change
}

message AcpHarness {
  // ... existing fields ...
  // Session option values the runtime sets after setup and before the first prompt, in this
  // order. Empty: the harness defaults apply.
  repeated SessionConfigValue config_options = <n1>;
}
```

An ordered `repeated` list, not a map: the agent applies values in order and an earlier value can change which values a later one allows (the model changes the allowed efforts). A string value covers both harnesses' `effort`; boolean options are left out because they need a client capability that nothing here needs.

### D4: The reasoning effort is a persona attribute, shape-checked only

`personas.reasoning_effort TEXT` is nullable, with the check the minion setting uses (`^[a-z][a-z0-9_-]{0,31}$`); empty means the harness default. The shape check is `df_db::minion::is_valid_reasoning_effort` reused, because the control plane cannot know which values a model accepts through a particular harness: the levels differ per harness and model (`default` only in OpenCode, per-model lists in Claude Code), and only the agent knows them.

Consequence: a value the harness rejects is not caught at save time. The run says so instead (`harness.session_option_ignored`), and the effort the model sees stays the harness default. The alternative — a fixed list of levels in the form — would be wrong for one harness of the two at any time.

Where it is stored: on the persona, next to the model, not in the harness settings documents. `harness.claudeCode.settingsJson` (instance configuration) could carry `effortLevel` today, and the OpenCode document could carry per-model options; both are per harness, and an operator who set one there would be surprised when a persona overrides it. The persona's value wins; the docs say so.

### D5: Applied after `session/new` and after `session/load`

A resumed session may carry the previous run's value (claude restores the last mode; OpenCode keeps session state on the volume or in the session state archive), so the runtime sets the requested values again after a load, before the first prompt. The persona is the source of truth for every run.

The values are set while the session is idle. The protocol allows a change while the agent generates, but nothing in this change does that (see the non-goal).

### D6: A rejected or unknown option is a warning notice, never a failed run

Each entry fails on its own: unknown option id, rejected value, or an adapter without the method (`-32601`, e.g. `fake-acp-agent`). The runtime emits one `harness.session_option_ignored` notice (level `WARNING`) naming the option id and value and the agent's message, and continues with the remaining entries. A run must not fail because a harness cannot take an option: the persona's model and system prompt are what the run is for, and an effort is a tuning knob.

### D7: Option changes of the agent become notices, with a diff

The runtime keeps the last known value of every option it learned from the setup response (`NewSessionResponse.config_options`, `LoadSessionResponse.config_options`) or set itself, in one shared map next to the transcript translator (the notification handler is registered before the turns exist). A notice names only values that differ:

- `current_mode_update` → `harness.session_mode_changed` with the new mode id, and the tracked `mode` value is updated.
- `config_option_update` → `harness.session_options_changed` naming each option whose value differs from the tracked one.

Agents that send both updates for one change (claude-agent-acp does) report it once, because the second update no longer differs. Notices are already transcript items, need no protocol or web change, and carry a code a later UI can filter on (a dedicated transcript event is the alternative and is not worth it for this).

### D8: The model option is not exposed (rejected)

The `model` option is reported by both harnesses, but Dark Factory must not let it change:

- The gateway route of a run is built for the persona's model's provider and wire API, once per sandbox. Another model of the same provider may use another wire API, which the route does not serve.
- Usage and cost accounting attribute calls to the response's model (`crates/df-gateway/src/inference/usage.rs`), and the run row records no model, so which model a run actually used would only be visible in the usage records.
- The lists are not the catalogue: OpenCode lists the models of the generated document (which Dark Factory controls, so a picker there would only offer what the persona already is), and claude-agent-acp lists Claude Code's models, which are not the models a Dark Factory provider serves.
- A second source of truth beside `personas.model` and its form.

### D9: Plan mode is not in this change, and it is weaker than it sounds

The board's third use — start a run that proposes and does not edit — is backlog (proposed at archive), because it needs a run-start parameter and a UI. Two findings shape it:

- OpenCode's `plan` agent denies only its `edit` tool; every other permission is `allow`, including shell commands, so `sed -i`, `git commit` and a push still work. claude-agent-acp's `plan` mode is a permission mode of Claude Code, and the runtime auto-approves every permission request (`approve_permission` in `crates/factory-agent/src/harness.rs`), so the agent's own "exit plan mode" request is approved without a human.
- What actually prevents changes is a workspace nothing can push: `Workspace.read_only` already exists for chats and read-only subtasks, and a run with it pushes nothing.

So a future change should pair the mode option with a read-only workspace, and say in the docs that the mode alone is advisory. This change only makes the mode settable through the generic list once a value source exists.

### D10: Stable v1 only, no feature flag, no version change

No new `agent-client-protocol` feature (`unstable_session_options` stays off), no new protocol version, no `_meta` extension. `session/options` is not called: OpenCode answers `-32601`, and the setup response already carries what the runtime needs.

### D11: Notices are the report channel; no new transcript event

A run's effective options are not stored on the run. What a human needs to see is "the effort I configured was ignored" and "the agent switched to plan"; both are notices. Storing the effective option state on the run is part of the mid-run change, which needs it for its controls.

## Risks

- A value the provider rejects (e.g. `output_config.effort` for a model that does not take it) fails the provider call, not the option call. The run shows the provider error; the docs point at the persona's effort as the first suspect, like `REASONING_EFFORT_HINT` does for the minion.
- claude-agent-acp may not offer `effort` for a model id it does not know (unverified, Task 1). If so, a `claude-code` persona on a non-Anthropic model gets the warning notice on every run — noisy but correct. If that turns out to be the common case, a follow-up can make the control plane skip the effort for such personas; this change does not guess.
- The messages of the notices are English text in the transcript, as the existing notices are.

## Follow-ups

- Mid-run option changes (control-plane message, web controls, audit record): backlog (proposed at archive).
- Plan-mode runs with a read-only workspace: backlog (proposed at archive).
- Verifying the claude-harness option list in the image is Task 1.1 here, not a follow-up.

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

