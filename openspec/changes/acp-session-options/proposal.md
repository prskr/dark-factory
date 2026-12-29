# Proposal: ACP session options (reasoning effort, mode, live switching)

## Why

A persona fixes its harness and model, but nothing sets how hard the model thinks or whether the agent plans before it edits: reasoning effort exists only for the factory minion, and no run has a mode. The pinned harnesses offer these as ACP session config options (the categories `thought_level` and `mode`; the option ids differ — Vibe calls its effort option `thinking`) in `session/new`, as Zed and JetBrains use them for their pickers, but the runtime ignores them, and their only other route is per-harness configuration (OpenCode's generated document, Claude Code's `settings.json`) — a third place that configures the same thing. The board wants a persona default, and wants to change effort and mode while watching a chat or task, without a restart.

## What Changes

- A persona gets an optional **reasoning effort** and an optional **session mode**, both shape-checked only (letters, digits, `_`, `.`, `-`, so Claude's `acceptEdits` fits) and not checked against the model, offered in the persona form and applied to every run of the persona.
- A new `Assign.harness.acp.config_options` list (field 13) carries the run's start values by **option category** (`thought_level`, `mode`): the persona's defaults, replaced by the task's own choices. After `session/new` or `session/load` and before the first prompt, the runtime sends `session/set_config_option` for each. An option the agent does not offer or a value it rejects emits one `harness.session_option_ignored` notice (WARNING) and does not fail the run.
- The runtime reports the options the agent offers (id, name, category, choices) once per run in a new agent message `SessionOptions` (body 21 or later, after `JobEnded` 20; the still-open `chat-slash-commands` body may take 21 first). The control plane keeps the effort and mode options as the latest **offer of the persona in the project**, the same key `chat-slash-commands` uses for its command list.
- **Live switching:** the message box of a task and of a chat shows an **Effort** and a **Mode** picker with "Default" and exactly the values of that offer, also between runs. The pickers go into the `pickers` place of the shared composer (`crates/df-web/src/components/composer.rs`), built first by the change `shared-composer` (base of this change); a newly reported offer or a choice made in another tab shows after a reload. The picker shows the task's **setting**: a choice is stored on the task (it applies to later runs, too), audited, and sent to a running runtime in a new control message `SetSessionOption` (body 21). The runtime applies it when the session is idle — after the start values, after the running turn, or at once — and writes `harness.session_option_set` ("Effort set to high by Ada") into the transcript. A value the agent did not list is not sent; it becomes an ignored notice.
- A change the agent makes itself (`current_mode_update`, `config_option_update`, for example leaving plan mode) becomes a `harness.session_options_changed` notice; it does not change the task's setting, so the next run starts with the setting again.
- The `model` option is filtered out on purpose (see Out of Scope). A new tech-debt entry, TD-161, records that the gateway does not check which model a run's requests name.
- The published docs describe the persona fields, the pickers, and what each harness does with effort and mode, including that plan mode is advisory.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `acp-harness`: applying start values at setup, applying a live change between turns, reporting the offered options, and reporting ignored options and changes the agent makes itself.
- `agent-channel`: the `SessionOptions` report stored as the persona's offer in the project, and the `SetSessionOption` command.
- `configuration-management`: the persona's reasoning effort and session mode.
- `run-orchestration`: `Assign` carries the start values; a board member's choice checked against the offer, stored on the task, audited and forwarded to the runtime.
- `task-ui`: the Effort and Mode pickers in the message box of tasks and chats.

## Out of Scope

- **Live model switching**: a follow-up change (proposed for the backlog at archive). A harness only offers models it was configured with, so it needs a list of allowed models per persona (a subset of the catalogue, the persona's model as default), rendered into OpenCode's provider `models` map and Claude Code's `availableModels`, and a gateway check that a request's model is in the run's list; then the picker drops its filter. Without that check, claude-agent-acp would offer Claude's built-in models and the gateway would forward any of them (design D10).
- **A read-only plan run** ("propose, do not change anything"): backlog (proposed at archive). Plan mode is advisory — OpenCode's plan agent denies only its `edit` tool and still runs shell commands, the runtime approves Claude Code's "exit plan mode" request, and Mistral Vibe has no plan mode at all — so a guarantee needs a run whose workspace cannot be pushed.
- **A change while the agent generates**: the protocol allows it, but no harness's behavior mid-turn is verified. A change during a turn waits for the turn's end.
- **Pickers for a persona that never ran in the project**: the values come from the agent, so they appear once a run of the persona in the project has reported its offer. The persona's defaults cover that first run.
- **`session/options` and `session/set_mode`**: rejected for now. `session/options` is behind `unstable_session_options` in `agent-client-protocol` 5.7.0 and OpenCode 2.5.1 and Mistral Vibe 3.2.9 answer `-32601`; modes are superseded by the `mode` option. **Boolean options** are stable but no pinned harness uses one for effort or mode.
- **ACP v2**: DF-220. This change uses only the stable v1 subset.
- **A harness registry that discovers options per harness**: DF-27. Options are read from the agent's own report.

## Tech debt

- **TD-161** (new, this change): the gateway forwards a run's inference requests without checking the request's model, so a run can call any model the provider's credential allows. Pre-existing; recorded here because live model switching depends on fixing it. This change does not make it worse: the picker never offers a model.
- **TD-142** (a teardown aborted at shutdown leaves the sandbox; `crates/df-agent-channel/src/session.rs`): stays. The change adds message handling to the channel session and does not touch its teardown.
- **TD-27** (container-backed tests cannot run on remote workers or in agent sandboxes; `MODULE.bazel` is one of its paths): stays. The change reads the OpenCode version in `MODULE.bazel` and adds no Bazel or platform change; the new e2e tests run in CI like the others.
- **TD-122** (the live appearance of the Artifacts tab has no browser test): stays. The change names `crates/df-e2e/` for new tests and touches neither `artifactSplit.ts` nor the code highlighting. TD-148 (the contrast of the code themes) was fixed on `main` by `arborium-highlighting` and no longer exists.
- **TD-159** (job tool names, the `job.ended` reason and the tail limits are copied across crates; `crates/df-agent-channel/src/assign.rs` is one of its paths): stays. The change adds the `config_options` list to `build_assign` in the same file and copies no job tool name, reason or limit.

## Impact

- **Proto:** `contract/proto/darkfactory/agent/v1/agent.proto` — `AcpHarness.config_options` (13), `AgentMessage.session_options` (21 or later, after `JobEnded` 20 of `run-job-tool`), `ControlMessage.set_session_option` (21) and their messages. `ContextUsage` (body 19, merged) is the precedent; the open change `chat-slash-commands` also adds an `AgentMessage` body, so `session_options` takes 21 only if it lands first.
- **Code:** `factory-agent` (`src/harness.rs` applies and reports, `src/runner.rs` forwards updates and applies live changes when idle), `df-agent-channel` (`src/assign.rs` fills the list, `src/session.rs` stores the offer and forwards changes), `df-orchestrator/src/run_context.rs` (persona and task values), `df-db` (persona columns, offers, task choices, notification), `df-web` (persona form, pickers in `components/composer.rs` (built by `shared-composer`), endpoint).
- **Database:** two nullable columns on `personas`, two new tables `persona_session_options` and `task_session_options`; `sqlx` offline metadata changes.
- **Operators:** no new configuration key; an operator who set an effort in `harness.claudeCode.settingsJson` should remove it, because the persona's or the task's value is set after it.
- **Domain model:** glossary terms **Session option**, **Session mode** (new) and **Reasoning effort** (one entry for runs and the minion); ADR-0081 "Session options of a run go through ACP" updated for live changes and categories. No breaking change.
