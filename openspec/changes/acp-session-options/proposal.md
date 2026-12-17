# Proposal: ACP session options (reasoning effort, modes)

## Why

A persona fixes its harness and model, but nothing sets how hard the model thinks: reasoning effort exists only for the factory minion, never for a run. Both harnesses can do it, but only through their own configuration — OpenCode's generated configuration document, Claude Code's `settings.json` — and the runtime ignores the ACP session config options (`model`, `effort`, `mode`) that both report in `session/new`. The board wants to choose effort per persona and, later, to start a run in plan mode or change such a setting during a chat, without a third place that configures the same thing per harness.

## What Changes

- A persona gets an optional **reasoning effort**, shape-checked like the minion's and not checked against the model, offered in the persona form and passed to every run of the persona.
- A new `Assign.harness.acp.config_options` field (field number `<n1>`) carries ordered session option values per run. The control plane fills it from the persona; the list is generic, so a mode or another option follows without a protocol change.
- After `session/new` or `session/load` and before the first prompt, the runtime sends `session/set_config_option` for each entry in order. An option the agent does not know, a value it rejects, or an adapter without that method emits one `harness.session_option_ignored` notice (WARNING) and does not fail the run.
- The runtime stops dropping `current_mode_update` and `config_option_update`. It tracks the option values it has seen and reports a change the agent makes itself as `harness.session_mode_changed` or `harness.session_options_changed`, so a plan-to-build switch or a fallback model shows in the transcript.
- The published docs describe the persona's reasoning effort and what each harness does with it.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `acp-harness`: applying the requested session options at setup, reporting ignored ones, and reporting options the agent changes itself.
- `configuration-management`: the persona's optional reasoning effort in the persona form.
- `run-orchestration`: `Assign` carries the session option values of the run.

## Out of Scope

- **Changing an option during a run** (a board member switches model, effort or mode between turns, as Zed and JetBrains allow): backlog (proposed at archive). It needs a message from the control plane to the runtime, a web control fed by the options the agent reports, and an audit record; the protocol field of this change already carries the values.
- **Starting a run in plan mode**: backlog (proposed at archive). The research (design D9) shows that a harness's plan mode is advisory — OpenCode's plan agent denies only its `edit` tool and still allows shell commands — so "propose, do not change anything" needs a run whose workspace cannot be pushed, which is a run-start parameter and a UI of its own.
- **Selecting the model through ACP**: rejected (design D8). The model is the persona's, the gateway route of a run is built for that model's provider and wire API, and the harnesses list models from their own configuration or built-in catalogue, so an ACP model picker would be a second source of truth with unknown models.
- **`session/options` and boolean config options**: rejected for now. `session/options` is behind `unstable_session_options` in `agent-client-protocol` 5.7.0 and OpenCode 2.5.1 answers `-32601`; the runtime needs neither to apply values.
- **ACP v2**: DF-220. This change uses only the stable v1 subset, which v2 keeps.
- **A harness registry that discovers options per harness**: DF-27. This change reads the options from the setup response and needs no registry.
- **TD-27** (container-backed tests do not run in agent sandboxes or on remote workers): stays. The change reads the OpenCode version in `MODULE.bazel` and adds no Bazel or platform change; the new e2e test runs in CI like the others.
- **TD-122** (the live appearance of the Artifacts tab has no browser test) and **TD-148** (syntax colours of the default code themes miss the minimum contrast): stay. The change names `crates/df-e2e/` only for a new persona-form test and touches neither `artifactSplit.ts` nor the code themes.

## Impact

- **Proto:** `contract/proto/darkfactory/agent/v1/agent.proto` — `AcpHarness.config_options` (placeholder `<n1>`) and a new message for one option value.
- **Code:** `factory-agent` (`src/harness.rs` applies and reports, `src/runner.rs` forwards updates), `df-agent-channel/src/assign.rs` (fills the field), `df-orchestrator/src/run_context.rs` (persona data), `df-db/src/catalog.rs` and a migration (`personas.reasoning_effort`), `df-web/src/config_pages/personas.rs` (form field).
- **Database:** one nullable column on `personas` with the same shape check as `minion_settings.reasoning_effort`; `sqlx` offline metadata changes.
- **Operators:** no new configuration key; an operator who set an effort in `harness.claudeCode.settingsJson` should remove it, because the persona's value now overrides it.
- **Domain model:** new glossary terms **Session option** and **Reasoning effort**; new ADR-0081 "Session options of a run go through ACP, not harness configuration". No breaking change.
