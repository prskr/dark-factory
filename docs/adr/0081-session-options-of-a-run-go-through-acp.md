# ADR-0081: Session options of a run go through ACP

- **Status:** Proposed (change `acp-session-options`)
- **Date:** 2026-12-17
- **Related:** [ADR-0007](0007-custom-protobuf-agent-protocol.md), [ADR-0010](0010-credentials-in-the-sandbox.md), [ADR-0017](0017-transcript-schema-and-versioning.md), [ADR-0064](0064-model-calls-of-the-control-plane-go-through-the-gateway.md)

## Context

A persona fixes its harness and model, and every model call of a run goes through the gateway's inference endpoint, whose route the control plane builds from the persona's model and wire API. Nothing sets a per-run or per-persona model parameter such as reasoning effort: the factory minion has an effort, a run does not. A harness could be given one through its own configuration — OpenCode's generated configuration document, Claude Code's `.claude/settings.json` — but each of those is per harness, would be a second place that configures the same thing, and an operator editing the settings document would silently fight it.

Both pinned harnesses report ACP session config options in `session/new` (model, reasoning effort, mode, and more), and the ACP specification makes config options the successor of session modes, which will be removed.

## Decision

- Dark Factory sets a run's **session options** through ACP: the control plane sends the values in `Assign.harness.acp.config_options` (an ordered list of id and value), and the runtime calls `session/set_config_option` for each after `session/new` or `session/load` and before the first prompt.
- Only the **stable v1** subset is used: no `unstable_*` feature of `agent-client-protocol`, no `session/options`, no boolean options, no `session/set_mode` (the modes list is superseded by the `mode` option).
- The **persona** owns the reasoning effort, next to the model, and it is shape-checked only; which values a model accepts is known to the harness, not to the control plane. A harness that does not know the option or rejects the value produces a `harness.session_option_ignored` warning notice, and the run continues with the harness default.
- A value the **agent** changes itself (`current_mode_update`, `config_option_update`) is reported as a notice naming only the values that differ from what Dark Factory set or read.
- The **model** option is not exposed: the gateway route of a run is built for the persona's model's provider and wire API, and the harnesses' model lists are not the Dark Factory catalogue.
- A run's option values are **not stored** on the run in this decision; the transcript notices are the record. Storing them belongs to the change that lets a board member change an option during a run.

## Consequences

- One harness-neutral channel for effort and, later, mode; adding an option needs a value source, not a protocol change (`Assign` carries a generic list).
- A mistyped effort is caught only at run time, as a notice or as a provider error. The docs point at the persona's effort when a provider rejects a request.
- Dark Factory depends on an agent-reported option id (`effort` in both pinned harnesses for now); another harness that names it differently falls back to the notice.
- An operator who set an effort in the Claude Code settings document loses that default for persona runs, because the persona's value is set afterwards.
- The harness still owns what an option means: `plan` mode is advisory (OpenCode's plan agent denies only its edit tool), so "propose, do not edit" needs more than an option when it is built.

## Alternatives considered

- **Harness-specific configuration** (generated OpenCode document, Claude `settingsJson`): rejected — two sources of truth, hidden from the persona form, and a mode is not expressible in either document.
- **A fixed effort list in the persona form**: rejected — the levels differ per harness and model (`default` exists only in OpenCode, Claude Code lists per-model levels), so the form would be wrong for one harness at any time.
- **`configOptions` in the setup request** (options before the session exists): rejected — part of the unstable options flow, not advertised by OpenCode 2.5.1, and no gain over `set_config_option` right after setup.
- **Exposing the model option**: rejected — the run's gateway route, usage attribution and the model catalogue are all built for the persona's model; see the change's design D8.
- **A dedicated transcript event for option changes**: rejected for now — notices already carry a code, and an event needs a transcript schema and UI change that only the mid-run controls would justify.
