# ADR-0082: Project hooks run as the harness and are board settings

- **Status:** Proposed (change `project-hooks`)
- **Date:** 2026-12-17
- **Related:** [ADR-0009](0009-agent-managed-workspaces-git-durable.md), [ADR-0011](0011-authentication-authorization-personas.md), [ADR-0023](0023-kata-isolation-no-nested-containers.md), [ADR-0039](0039-repository-configuration-activated-by-approval.md), [ADR-0054](0054-filesystem-isolation-in-the-sandbox.md)

## Context

Projects need commands that run in every run without the model deciding: lifecycle hooks (`workspace-init`, `run-start`, `run-end`) and commit hooks (`pre-commit`, `prepare-commit-msg`, `commit-msg`). The runtime and the harness run as the same UID; Landlock keeps the harness away from the runtime's key, outbox and process (ADR-0054). A hook could run inside the runtime's rights (before the harness exists) or inside the harness's. `design/agent-run.md` §7.1 planned admin-level rights for commit hooks.

## Decision

1. Every hook runs with exactly the harness's rights: the harness's Landlock domain, its environment without the runtime socket, the pod's egress policy. Processes a hook leaves behind are killed when it ends.
2. Commit hooks run through a runtime subcommand (`factory-agent git-hook`) called from a generated, read-only hook directory, like the signing shim. The runtime's own Git commands never run hooks.
3. Because a hook gains nothing the agent doesn't have, every board member may edit a project's hooks, not only `admin`. Changes are audited. Agents can't edit hooks.
4. Hooks give feedback and prepare the workspace; they don't enforce. CI and the Git proxy's push checks stay the gate.

## Consequences

- Hooks can't fetch secrets, write the outbox or change the runtime's state; setup that needs more (credentials, services) goes into credentials, sidecars or the project image.
- Long-running helpers started by a hook don't survive it. Services belong in sidecars.
- A `run-start` hook can call a repository script the agent changed on its task branch; that is no escalation, only a later run doing what the agent could do.
- The agent can bypass commit hooks (`--no-verify`, `git -c core.hooksPath=`).

## Alternatives considered

- **Hooks with the runtime's rights** (for example to install system packages before the harness): they would run agent-changeable scripts outside Landlock. Rejected.
- **`admin` only**, as for sidecars and §7.1: no privilege to protect, and project setup is a board member's job. Rejected by the board.
- **Keeping helper processes alive** between `run-start` and `run-end`: they would sit outside the harness's domain, so the agent couldn't stop them, and they duplicate sidecars. Rejected.
- **Generated shell scripts with `timeout(1)`** for commit hooks: distroless and some Alpine images lack it. Rejected for the runtime subcommand.
