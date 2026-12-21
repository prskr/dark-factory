# ADR-0087: Personas can belong to one project

- **Status:** Proposed (change `project-personas`)
- **Date:** 2026-12-20
- **Related:** [ADR-0011](0011-authentication-authorization-personas.md), [ADR-0043](0043-delegation-chain-chats-as-tasks.md), ADR-0086 (sandbox profiles, change `sandbox-placement`)

## Context

Personas are global to the instance (ADR-0011): every project can use every persona, and an agent can create a task for any persona of the instance through `create_task`. Two kinds are used in practice: purpose personas (a researcher, a reviewer) that work in every project, and project-specific personas whose system prompt carries one project's guidelines. The second kind only makes sense in its project, and its settings are chosen for that project's work; with sandbox profiles (ADR-0086, proposed in change `sandbox-placement`) that includes where and how its sandboxes run. With global personas, every agent of every project can reach them and their settings.

## Decision

- A persona has an optional project. Without one it is available in every project, as today; with one it is a project persona, available only in that project.
- Every task, chat and routine has a persona available in its project. The database enforces it for every path that creates one (UI, routine firing, agent tools), and the persona pickers offer only available personas.
- `create_task` and `list_personas` see only the personas available in the run's project; a project persona of another project is reported like an unknown persona.
- A persona's project can be set only while no task, chat or routine of another project has the persona; setting it back to "all projects" is always possible. Existing personas stay available in every project.
- Handles stay unique in the instance.
- A project persona is a full persona of its own (system prompt, harness, model, skills and its other settings); it does not inherit from an instance-wide persona.

## Consequences

- An agent reaches the instance-wide personas and its own project's personas, never another project's personas, and with them only their settings. With sandbox profiles, a profile acceptable for one project only belongs on that project's personas; the profiles of instance-wide personas must stay acceptable for every project.
- Persona pickers and the delegation tools depend on the project; the persona list shows each project persona's project.
- Moving a persona into a project is refused once other projects used it; a new persona is created for the project instead.

## Alternatives considered

- **Personas available in several chosen projects (an allowlist):** more flexible, but every check becomes a membership test and the persona form a multi-select, for a case not needed yet.
- **Per-project settings of a global persona:** keeps one persona everywhere but does not limit who can hand work to it.
- **A project persona derived from an instance-wide persona** (inheriting its prompt and adding project guidelines): saves copying a prompt, but every change of the base persona then changes several projects' personas, and the effective prompt is spread over two places.
- **Instance-wide personas only, with per-persona permissions (DF-29):** the general solution, but far larger than limiting where a persona can be used.
