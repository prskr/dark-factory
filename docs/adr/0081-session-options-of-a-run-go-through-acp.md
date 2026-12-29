# ADR-0081: Session options of a run go through ACP

- **Status:** Proposed (change `acp-session-options`)
- **Date:** 2026-12-19
- **Related:** [ADR-0007](0007-custom-protobuf-agent-protocol.md), [ADR-0010](0010-credentials-in-the-sandbox.md), [ADR-0017](0017-transcript-schema-and-versioning.md), [ADR-0064](0064-model-calls-of-the-control-plane-go-through-the-gateway.md)

## Context

A persona fixes its harness and model, and every model call of a run goes through the gateway's inference endpoint. Nothing sets a run's reasoning effort or mode: the factory minion has an effort, a run does not. A harness could be given one through its own configuration — OpenCode's generated configuration document, Claude Code's `.claude/settings.json` — but each of those is per harness, would be a second place that configures the same thing, and cannot change while a run is going.

All three pinned harnesses report ACP session config options in `session/new` (model, reasoning effort, mode, and more), each with a category and the values it allows, and accept changes while the session is idle. The ACP specification makes config options the successor of session modes, which will be removed. Editors such as Zed and JetBrains build their model, effort and mode pickers on them.

## Decision

- Dark Factory sets a run's **session options** through ACP `session/set_config_option`: start values after `session/new` or `session/load` and before the first prompt, and a board member's change during a run between turns.
- Values are addressed by **category** (`thought_level`, `mode`), not by the harness's option id; the runtime resolves the category against the list the agent reports.
- The **agent's own report** is the source of the allowed values: the runtime forwards the reported options once per run, the control plane keeps the effort and mode options as the latest offer of the persona in the project, and the pickers offer exactly those. The control plane checks a board member's choice against that offer, not against a list of its own.
- The **persona** owns the default values; a board member's choice is stored on the **task** and wins for the task's later runs. Both are shape-checked only.
- The **stored setting wins over the live state**: every run starts with the task's choice or the persona's value, and the pickers show that setting. A change the agent makes itself (leaving plan mode, a fallback model) is reported but not stored.
- A value the harness refuses or does not list is a warning notice (the runtime does not send an unlisted value); a value the agent changes itself and a board member's change are notices too. The run never fails because of an option.
- Only the **stable v1** subset is used: no `unstable_*` feature of `agent-client-protocol`, no `session/options`, no `session/set_mode`.
- The **model** option is not offered until the harnesses are configured with an allowed model list and the gateway checks a request's model against it (TD-161); that is a follow-up change.

## Consequences

- One harness-neutral channel for effort and mode; adding another category needs a value source and a constant, not a protocol change.
- Live changes take effect at the next turn, never in the middle of one.
- A mistyped persona default is caught only at run time, as a notice or as a provider error.
- An operator who set an effort or mode in a harness settings document loses it whenever a persona or task sets one, because Dark Factory's value is set afterwards.
- The harness owns what a value means: `plan` is advisory (OpenCode's plan agent denies only its edit tool, and the runtime approves Claude's exit from plan mode), so a guaranteed "propose only" run needs a read-only workspace in addition.

## Alternatives considered

- **Harness-specific configuration** (generated OpenCode document, Claude `settingsJson`): rejected — two sources of truth, hidden from the persona form, and fixed for the run's lifetime.
- **A fixed list of effort levels and modes in Dark Factory**: rejected — the values differ per harness and model (OpenCode and Claude Code both list a `default` effort, Claude Code lists per-model levels, Vibe calls its effort option `thinking`, the modes differ), so the list would be wrong for one harness at any time.
- **Addressing options by id** (`effort`, `mode`): rejected — ids are the harness's names; categories are the protocol's meaning.
- **`configOptions` in the setup request**: rejected — part of the unstable options flow and not advertised by OpenCode 2.5.1.
- **Changes while the agent generates**: rejected for now — the protocol allows them, but no harness's behavior mid-turn is verified.
- **Offering the model now**: rejected for this decision — the harnesses list one model (OpenCode) or Claude's built-in models (claude-agent-acp), and the gateway would forward any model of the provider.
