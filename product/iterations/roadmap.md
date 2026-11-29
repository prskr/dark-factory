# Roadmap — Iterations

> Grouping of the planned features into iterations, agreed on 2026-10-21, iteration 4 split on 2026-10-30. Each iteration is broken into OpenSpec changes when it starts. Architecture and decisions: [`product/context.md`](../context.md); first iteration: [`iteration-1.md`](iteration-1.md).
>
> This file is the single list of work that is thought of but not implemented: an item is either in an iteration or in the [backlog](#backlog-unscheduled). A non-goal of an OpenSpec change or ADR that is a real follow-up gets an entry here; otherwise its source says "rejected".

## Overview

```mermaid
flowchart LR
  I1[1 · Thin slice] --> I11[1.1 · Operability]
  I11 --> I2[2 · Git boundary + human in the loop]
  I2 --> I3[3 · Team workflow]
  I3 --> I4[4 · Harnesses, tools and skills]
  I4 --> I5[5 · Configurable projects]
  I5 --> I6[6 · Visibility and memory]
  I6 -.-> B[Backlog]
```

| Iteration | Theme | Main references |
|---|---|---|
| 1 | Thin vertical slice | [`iteration-1.md`](iteration-1.md) |
| 1.1 | Operability | `openspec/changes/archive/2026-10-24-agent-session-logging`, `openspec/changes/archive/2026-10-24-otel-metrics-and-tracing`, [`docs/tech_debt.md`](../../docs/tech_debt.md) |
| 2 | Closed Git boundary + human in the loop | [`iteration-2.md`](iteration-2.md), F1, ADR-0038 |
| 3 | Team workflow | [`iteration-3.md`](iteration-3.md) (draft), ADR-0043, ADR-0044, ADR-0026, ADR-0034, ADR-0041, ADR-0033, ADR-0015, ADR-0016 |
| 4 | Harnesses, tools and skills | [`iteration-4.md`](iteration-4.md) (draft), F12, F13, ADR-0011, ADR-0021, ADR-0032 |
| 5 | Configurable projects | F9, F10, F11, ADR-0010, ADR-0039 |
| 6 | Visibility and memory | F8, ADR-0035, ADR-0038, ADR-0040 |

## 1 — Thin vertical slice

Remaining OpenSpec changes: `iter1-control-plane-web`, `iter1-egress-gateway`, `iter1-integration-plugins`, `iter1-sandbox-provisioning`, `iter1-demo-e2e`, `transcript-view-polish`, `iter1-keep-alive-and-review`, `egress-log-viewport`, `hide-system-prompt-blocks`. Scope and definition of done: [`iteration-1.md`](iteration-1.md).

## 1.1 — Operability

- Session logging, log format and per-component levels (`agent-session-logging`).
- OpenTelemetry metrics and optional tracing (`otel-metrics-and-tracing`).
- Medium tech debt: TD-1 (git timeouts), TD-8 (teardown in the scheduler loop), TD-17 (tool-call timeouts and drain budgets). TD-2 (shutdown flush window) and TD-18 (interrupted provisioning) moved to `iter2-run-resilience`.

## 2 — Closed Git boundary + human in the loop

- **Git smart-HTTP proxy in the gateway (F1, [`design/agent-run.md`](../../design/agent-run.md) §11):** credential injection (removes the credential helper and the forge egress rule from sandboxes), ref enforcement (task branch and `factory/wip/<key>` only), secret scanning of every pushed pack, built-in push checks (commit identity, protected paths incl. `.dark-factory/**`, size/file-type limits, linear history), push audit log, cached bare mirror per repository.
- **Questions and approval requests (ADR-0038):** `ask_question` and `request_approval` factory tools, `AwaitingInput`, pending-requests inbox (phone and desktop), audit entries. Initial approval types: `push-check-exception` and `network-access`.
- **Egress rule editing (`egress-rule-editing`):** edit an existing rule (host, port, scope) from the egress rules page instead of delete and add; update route, validation, audit action and policy announcement. The project settings page gets an Egress tab with the project's own and task rules, the read-only instance rules, the hints "Also allowed for project …" with "Make global" and "Already allowed everywhere".
- **Egress from approvals ([`design/egress.md`](../../design/egress.md) §8):** task-scoped allowlist entries; allow a denied host from the live log; denied hosts raise a `network-access` request automatically.
- **Egress deny rules (`iter2-egress-deny-rules`):** instance-wide deny rules for hosts that must never be allowed (for example harness telemetry): no `network-access` request is raised or accepted for them, "Deny always" in the inbox and the traffic page, Allow/Deny dialog, Effect column, search and pages on the egress rules page.
- **Cancel button** for tasks and runs.
- **Unattended runs (`iter2-run-resilience`):** rate-limited tasks resume at the retry time, bounded automatic resume after lost sandboxes and provisioning failures, concurrency limit per instance, final report flush across control plane restarts (TD-2, TD-18).
- **Continuation summary (`iter2-continuation-summary`):** the fallback summary of a follow-up run includes tool calls (successful streaks collapsed), is rebuilt from the whole transcript per `Assign` with a 64 KiB cap; the stored summary with a cursor comes with F3, iteration 3 chats reuse this summary.
- **Task volume lifecycle (`iter2-task-volume-lifecycle`, [`design/agent-run.md`](../../design/agent-run.md) §5.5):** retention for closed and idle tasks, "reset workspace".
- **Lifecycle events (`lifecycle-events`, ADR-0049):** signed outgoing notifications for task volume and sandbox lifecycle (sandbox provisioning, provisioned, provisioning failed, destroyed; volume provisioned, destroyed), at least once via a PostgreSQL outbox, receivers per instance (Helm) and per project (UI, `admin` role). After `iter2-task-volume-lifecycle`. Receiver guide: [`docs/content/integrations/lifecycle-events.md`](../../docs/content/integrations/lifecycle-events.md).
- **Plugin distribution (`iter2-plugin-distribution`, ADR-0018):** plugins as OCI images mounted into the control plane via image volumes; the control plane image no longer bundles plugins.
- **Several forges side by side (`iter2-multi-forge`):** each project goes to the forge plugin that claims the host of its repository URL (no plugin per project); per-plugin API URL and `Authorization` scheme; a broken plugin no longer stops the control plane; the UI shows the forge per project.
- **GitHub plugin (`iter2-github-plugin`):** pull requests and issues on github.com and GitHub Enterprise Server, GitHub's native draft pull requests (default), drafts through a title prefix, or native drafts with the title prefix as fallback; enabled for `github.com` in the default release.
- **Gateway readiness and Git retries:** gateway pods are ready only after the first policy snapshot; the runtime retries transient Git failures (folded into `iter1-egress-gateway` and `iter2-git-proxy`).

Dependency: approval-gated push checks need the `push-check-exception` approval, so both ship together.

## 3 — Team workflow

- **Agent-created tasks and delegation (ADR-0043, ADR-0026):** the creator of a task becomes a principal (human or task), agents create tasks for other personas (`create_task`, `list_personas`, personas get a description), `depends_on` dependencies gating the first start, a parent wakes on every child that ends and relays later rounds (ADR-0052). The task's parent is also the escalation target.
- **Markdown rendering (`iter3-markdown-rendering`, ADR-0047):** syntect code highlighting with operator-chosen light and dark themes, Mermaid diagrams in a sandboxed iframe; the renderer for transcript and artifacts.
- **Task artifacts (`iter3-artifacts`, ADR-0044, ADR-0048):** text and image artifacts per task (screenshots), chats included; `write_artifact` (own task), `list_artifacts` and `read_artifact` (own, ancestors, descendants, `depends_on`, `base_task`); research results travel between tasks without a commit. Artifact cards in an Artifacts tab, a resizable split view next to the transcript and a collapsible task list on the task page (shared with the chat UI), a bookmarkable page per artifact.
- **Chats as tasks (ADR-0043, ADR-0026, ADR-0053):** a chat is a task of kind `chat`, several per (persona, project), each with a topic set by the agent, archived instead of completed; the root of the delegation chain, with a read-only checkout of the default branch, a `-CHAT` key suffix, its own chat UI (not in the task list, Markdown artifacts in a split view), its own concurrency limit. The project context document is rejected (#146, ADR-0026 amended 2026-11-26): chats get planning knowledge from project skills (iteration 4, `iter4-skills`). Chats start with the summary of `iter2-continuation-summary`; plugin-based compaction (F3) stays in the backlog.
- **Tasks based on another task's branch (ADR-0041):** `base_task` at task creation, prepare fast-forwards task branches without own commits to their base.
- **Task tree, subtask branches and merging (ADR-0034, no group tasks)**, incl. `pull-requests.merge` and branch creation in the integrations package. UI: the details column becomes tabs (Overview, Subtasks with a progress bar and the subtasks with their status), and task rows with subtasks get a done/total chip (design canvas, "Later" row).
- **Questions to the parent task's agent (`iter3-parent-questions`, ADR-0043):** `ask_question` addressed to the parent, `answer_question`; escalation along the parent chain.
- **Branch workflows (`iter3-branch-workflows`, ADR-0033, ADR-0025, both amended 2026-11-03):** branch rewrite policy `never` / `with-lease`, tasks starting from existing branches, PRs found instead of created are attached and left untouched, the task branch stored per task.
- **CI reads (`iter3-ci-tools`, ADR-0033):** `list_pull_requests`, `read_ci_status` and `read_ci_log` through a `ci` plugin capability (Forgejo v16 for logs).
- **Inbound events (`iter3-webhooks`, ADR-0015, ADR-0051):** webhook endpoint, `handle-webhook` in the forge plugins (Forgejo, GitHub), filtering and routing of CI, review and mention events; a merged PR completes its task.
- **Routines:** scheduled tasks with a fixed prompt and a fixed persona.
- **Monitors:** a task-scoped wake-up set by the agent (factory tool) or a human, for example to poll a third-party system without webhooks. A due monitor queues a system prompt (reason `monitor.wake`) through the same path as messages and routines. A wake-up due within `runs.keepAliveSeconds` extends the control plane's idle deadline (`iter1-keep-alive-and-review`), so the sandbox stays up; a later one lets the run end and starts a new run when due.
- **Inference endpoint in the gateway (`iter3-inference-gateway`, F5, [`design/egress.md`](../../design/egress.md) §9):** provider kinds `anthropic` (subscription token or API key) and `openai-compatible`; removes model credentials from sandboxes (ADR-0010 accepted risk) and measures usage per request (ADR-0021). Same shape as the Git proxy: pod-IP identity, credential swap, streaming. The iteration-1 spike passed (placeholder token, bearer swapped by a proxy, [`docs/demo.md`](../../docs/demo.md)); still to check with the gateway: a long interactive session (OAuth refresh, account and update calls bypassing the base URL) and the Claude Code version of the project image.

- **Filesystem isolation in the sandbox (ADR-0054):**
  - `iter3-hidden-paths`: per-project hidden paths, left out of the workspace by sparse checkout and rejected in every push.
  - `iter3-sandbox-landlock`: the harness runs under Landlock. It has no access to the runtime's mTLS key or the outbox, and the system directories are read-only for it.

Dependency: "PR merged" dependencies and review routing need the webhooks of ADR-0015.

## 4 — Harnesses, tools and skills

What agents can use, configured in the factory and delivered without credentials in the sandbox.

- **Harness registry and Generic ACP (F12):** operators register harness images (ACP registry agents as presets, adapter command, credential mapping, default egress hosts); users pick a registered harness without further setup, or "Generic ACP" with an adapter command from the project image. Model credentials only through the inference endpoint (iteration 3).
- **Third-party MCP servers through the gateway (ADR-0032)** with tool catalogs, credential injection and the `tool-access` / `repository-mcp-server` approvals. HTTP servers with static credentials only; stdio servers run behind a stdio → HTTP bridge or project-scoped in the sandbox from `.mcp.json` ([`iteration-4.md`](iteration-4.md), decision 8). First the end-to-end slice (gateway endpoint forwarding all tools, enablement per project, stdio relay in the runtime; archived: `openspec/changes/archive/2026-11-28-iter4-mcp-gateway`), then review, filters and grants in `iter4-mcp-catalog`.
- **Skill management (F13):** built-in skills from [`agent-playbook.md`](../agent-playbook.md) (`dark-factory-basics`), instance skills, assignment per persona and project, delivery into the harness's skill directory on every run. Proposed: `openspec/changes/iter4-skills`.
- **Full permission model (ADR-0011):** admin and controller roles, instance-management operations for agents (personas, skills, tool grants, routines, projects), `instance-operation` and `harness-permission` approvals.
- **Audit log view:** filterable list of `audit_log` entries including push records (`iter2-git-proxy`) and decided requests; desktop only (ADR-0035).
- **Cost and "what if" views (ADR-0021):** pricing tables in the instance configuration, versioned by date; cost per run, task, persona and project from harness and gateway usage.

Dependency: API-key harnesses need the inference endpoint of iteration 3, otherwise their keys would enter the sandbox (ADR-0010).

## 5 — Configurable projects

- **Repository configuration file (F11, ADR-0039)** with the `project-config` approval. Needs the proxy's protection of `.dark-factory/**` (iteration 2).
- **Workspace lifecycle hooks (F9)** and **sidecar services (F10).**
- **Build and test secrets** (private registries, test databases; ADR-0010 "out of scope for now"): injected by the gateway like Git, inference and MCP credentials, never stored in the sandbox. Needs an ADR.
- **Per-project image pull secrets:** set in the UI and merged after the instance-wide `sandbox.imagePullSecrets` (instance first, then project, deduplicated; never replacing the instance list). Builds on `sandbox-image-pull-secrets`.
- **Egress:** persona allowlist scope, CIDR targets (task scope moved to iteration 2).
- **Settings entry in the profile menu** (`release-versioning`, Out of scope): instance and user settings pages land with the configuration UI.

## 6 — Visibility and memory

- Dashboard-wide live status.
- Full-text search across tasks and transcripts.
- **Workspace changes view (F8)**, reading from the Git proxy's mirror.
- **Agent memory (ADR-0040)**, explicit memories with full-text search first (phases 1 and 2): `openspec/changes/iter6-agent-memory` (proposed).
- Installable web app with push notifications (ADR-0035).
- **Agents deciding approvals** (e.g. a CEO persona), bounded by the no-escalation rule (ADR-0038, ADR-0011). Needs the permission model of iteration 4.

## Backlog (unscheduled)

Status: *idea* (direction only), *decided* (decision recorded, no design), *designed* (design written).

| Item | Status | Reference |
|---|---|---|
| Further question kinds (number, date, ranking, file) | idea | `openspec/changes/question-kinds` (Non-Goals) |
| Toasts for axum extractor rejections (plain-text 400/422 from `Form`/`Path`/`Query` parsing) on htmx requests | idea | `openspec/changes/web-htmx-robustness` (Out of Scope) |
| Full-harness mode as a separate ACP binary (`df-native`); uses the inference endpoint of iteration 3 | decided | ADR-0045, context §4.1, `openspec/changes/full-harness-mode` |
| Factory minion: optional model call in the control plane, no tools, single text output, sanitized, through the gateway (ADR-0064). `factory-minion`: generated task titles, generated persona descriptions, the `continuation-summary` job. Remaining: the continuation strategy that uses the summary job (change `better-continuation-summary`); for a task a human marked done, a summary posted to the PR in place of the agent's completion summary (`iter2-cancel` D5, needs its own output rules for the forge); a minion model per project | designed | `openspec/changes/factory-minion`, ADR-0064, `openspec/changes/archive/2026-10-23-ui-redesign/design.md` (D7), [`design/egress.md`](../../design/egress.md) §9 |
| OAuth-based upstream MCP servers (token storage and refresh per server) | idea | [`iteration-4.md`](iteration-4.md) decision 7 |
| MCP meta-tools `search_tools` / `load_server` for large tool sets in the gateway endpoint | decided | ADR-0032, `openspec/changes/archive/2026-11-28-iter4-mcp-gateway` (out of scope) |
| MCP server credentials per project or persona (today one credential per server per instance) | idea | `openspec/changes/archive/2026-11-28-iter4-mcp-gateway` (design, Security) |
| MCP call rate limits per run, so one run cannot use up a shared upstream quota | idea | `openspec/changes/archive/2026-11-28-iter4-mcp-gateway` (design, Security) |
| MCP resources and prompts through the gateway endpoint, and in the UI | idea | ADR-0032, [`iteration-4.md`](iteration-4.md) §6, `openspec/changes/archive/2026-11-28-iter4-mcp-gateway` (out of scope) |
| Scheduled import of published model price lists into the pricing tables (as AgentGateway does) | idea | [`iteration-4.md`](iteration-4.md) decision 14, ADR-0021 |
| Token and cost budgets: per persona, per task subtree, enforced per request by the gateway | idea | ADR-0011, ADR-0034, [`design/egress.md`](../../design/egress.md) §9 |
| Provider adapters as WASI plugins (protocol translation, custom auth) | idea | F5, `openspec/changes/archive/2026-11-04-iter3-inference-gateway` (out of scope) |
| Allowed models per model provider, enforced in the gateway | idea | `openspec/changes/archive/2026-11-04-iter3-inference-gateway` (out of scope) |
| Subscription pools and fallback | idea | F6 |
| Drop `tasks.completion_summary` (contract step of the per-run summary; unused since `pr-forge-outbox`) | decided | `openspec/changes/pr-forge-outbox` (design D4) |
| Priorities between due tasks in the scheduler (today: oldest resume time first); per-credential limits plug into the same query (F6) | idea | `openspec/changes/archive/2026-11-02-iter2-run-resilience` (Non-Goals, D6) |
| Dependencies set by humans: `depends_on` in the new-task composer | idea | `openspec/changes/archive/2026-11-06-iter3-task-dependencies` |
| "Start now" for a task in `awaiting_dependencies`, overriding its dependencies | idea | `openspec/changes/archive/2026-11-06-iter3-task-dependencies` |
| Dependencies set by humans also covers `base_task` in the new-task composer | idea | `openspec/changes/archive/2026-11-18-iter3-task-tree` |
| Base-branch notices: tell open tasks with own commits that their base branch moved (subtask merged, rebase), without waking them | idea | ADR-0034, `openspec/changes/archive/2026-11-18-iter3-task-tree` |
| Container-backed tests on RBE workers (today they run on the client, tag `no-remote-exec`) | idea | TD-27, ADR-0058, `openspec/changes/archive/2026-11-15-hermetic-cc-toolchain` (Non-Goals) |
| Rust 1.100/1.101 upgrade; with rustc ≥ 1.101 drop `-Wl,--fix-cortex-a53-843419` from the zig patch (`build/patches/hermetic_cc_toolchain-rustc-linker-args.patch`) | idea | ADR-0058 decision 2 |
| Pi harness: a profile plus its files (`AcpHarness.files` prepared in iter3) | idea | `openspec/changes/archive/2026-11-05-iter3-opencode-harness` (out of scope) |
| Import a provider's model list from its `/v1/models` | idea | `openspec/changes/archive/2026-11-05-iter3-opencode-harness` (out of scope) |
| OpenCode Go preset check with a real key: Chat Completions and Anthropic Messages models with scheme `bearer`, reasoning output without the catalog's `reasoning_field` | idea | `openspec/changes/archive/2026-11-05-iter3-opencode-harness` (task 9.3, postponed) |
| Real Claude Code run with a project's own adapter command (no harness mount, no `CLAUDE_CODE_EXECUTABLE`) | idea | `openspec/changes/archive/2026-11-05-iter3-opencode-harness` (manual check postponed) |
| Check whether a repository's `.claude/settings.json` (`env`, for example `ANTHROPIC_BASE_URL`) can redirect Claude Code away from the inference endpoint, as checked for OpenCode | idea | `openspec/changes/archive/2026-11-05-iter3-opencode-harness` (task 9.2 results) |
| Re-parenting tasks: a parent picker in the composer and moving a task to another parent | idea | ADR-0034, ADR-0043, `openspec/changes/archive/2026-11-18-iter3-task-tree` |
| `subtask_merge` override per task or subtree | idea | ADR-0034, `openspec/changes/archive/2026-11-18-iter3-task-tree` |
| Project overrides of the delegation limits (`tasks.maxDepth`, `tasks.maxOpenSubtasks`) | idea | ADR-0034, `openspec/changes/archive/2026-11-18-iter3-task-tree` |
| Merge method for subtask merges per project (`merge` / `squash` / `rebase`), instead of the forge's default (Forgejo `default_merge_style`, GitHub first allowed of merge, squash, rebase) | idea | ADR-0034, `openspec/changes/archive/2026-11-18-iter3-task-tree` (design D8, Risks) |
| Squashing merged subtask commits on a parent's branch before the final merge. Strategy: (1) prefer a squash merge of the parent's PR into the default branch by the forge, with no rewrite; (2) if the parent agent is told to squash: only with rewrite policy `with-lease`, only when no open subtask is based on it, as the last step before `complete_task`, with `--force-with-lease`; the playbook gets this as an exception to "never rewrite commits you didn't make"; (3) candidate enforcement: the Git proxy refuses a non-fast-forward push of a task branch while open subtasks are based on it; (4) findings approved for a subtask need a new approval on the parent (existing exception flow), say so in the playbook | idea | ADR-0033, ADR-0034, ADR-0041, `product/agent-playbook.md` ("Tasks and branches", feature pattern) |
| One integration test binary per crate (`df-plugins` has 10, `df-gateway` 6): the 36 integration test binaries take 34 % of the CPU time of a clean `cargo test --no-run` (662 of 1930 s); every Bazel `rust_test` target and `cargo xtask check-crates` change with it | idea | `openspec/changes/faster-test-loop` (design.md, "Compile-time numbers") |
| `sqlx-cli` in `bazel_env`, so a sandbox can regenerate `.sqlx/` with `cargo sqlx prepare` | idea | retro `question-kinds` finding 6, `openspec/changes/df-db-checked-queries` (out of scope) |
| Forgejo author role lookup without repository admin: `GET .../collaborators/{login}` needs only read access but answers 404 for the owner and members of the owning organisation, so it needs a Forgejo API change | idea | `openspec/changes/forge-feedback-fixes` (out of scope) |
| MCP tools as WASI components | idea | F2 |
| Context compaction plugins (model-generated summaries, mid-run compaction) | idea | F3, `openspec/changes/archive/2026-11-03-iter2-continuation-summary` |
| `push-check` WASI plugins, Git LFS through the proxy, file-type limits | idea | F1, [`design/agent-run.md`](../../design/agent-run.md) §11, `openspec/changes/archive/2026-11-01-iter2-git-proxy` |
| Push-check exceptions for a whole project instead of one task | idea | `openspec/changes/archive/2026-11-02-iter2-push-checks` (non-goal) |
| Declarative configuration import | idea | F4 |
| Docs site: preview of the docs for every pull request (today the PR job only builds) | idea | `openspec/changes/archive/2026-11-04-docs-site` (non-goal) |
| Read-only workspaces (today: chats) on an `emptyDir` instead of a PVC; harness session state restored from a per-task snapshot in PostgreSQL; separate chat keep-alive. Next user: read-only review subtasks (`create_task` with `read_only: true` and `base_task`), a follow-up change. Deleting snapshots with their tasks and chats comes with the planned task retention and deletion change | designed | `openspec/changes/read-only-workspace-emptydir` |
| Sandbox profiles: named profiles that override the base `sandbox.resources` (later also `nodeSelector`, `tolerations` and `affinity`, for example a GPU pool), selectable per project and run kind (task or chat); the chart's quota check runs per profile | idea | `openspec/changes/archive/2026-11-23-sandbox-scheduling-resources` (design D5), `openspec/changes/iter3-chats` (review log) |
| Scheduling values for the control plane, gateway and migrate pods beyond `affinity` (`nodeSelector`, `tolerations`) | idea | `openspec/changes/archive/2026-11-23-sandbox-scheduling-resources` (Non-Goals) |
| Early `FailedScheduling` detection: end a run whose sandbox pod cannot be scheduled before `runs.connectTimeoutSeconds` (600 s) runs out | idea | `openspec/changes/archive/2026-11-23-sandbox-scheduling-resources` (Non-Goals, Risks) |
| Checks on real clusters: how Kata reports a guest OOM (`OOMKilled` or a plain error exit), and that a `hard` anti-affinity does not block a rollout with 2 replicas on 2 nodes | idea | `openspec/changes/archive/2026-11-23-sandbox-scheduling-resources` (task 1.1, design D4, D8) |
| Docs site: check external links (dead URLs) in CI | idea | `openspec/changes/archive/2026-11-04-docs-site` (D7: only links within the site are checked) |
| Docs served by the control plane (air-gapped instances; the Docs entry of the profile menu needs the internet today) | idea | `openspec/changes/archive/2026-11-04-docs-site` (Risks) |
| Real screenshots of the task views for the landing page cards, from the demo profile (`just seed-demo`, delivered by `e2e-suite-and-seed`) | idea | [`docs/design-workflow.md`](../../docs/design-workflow.md) "Build order", `docs/landing/_index.md` |
| Automated screenshot capture: a Playwright script over the demo data (`just serve-local` + `just seed-demo`) for docs and landing page | idea | `openspec/changes/e2e-suite-and-seed` (out of scope) |
| Configuration view: read-only page listing the effective instance options (`InstanceConfig`, secrets redacted), the first option being `web.showHiddenBlocks` | decided | `openspec/changes/archive/2026-10-28-hide-system-prompt-blocks` |
| Commit signing without keys in the sandbox, signature verification in the Git proxy; per-persona keys bound to the persona identity | implemented | F7, [`design/agent-run.md`](../../design/agent-run.md) §12, ADR-0063, `openspec/changes/persona-commit-signing` (builds on `persona-identity`) |
| Register persona keys and emails on the forge's bot account through the forge plugin, instead of by hand | idea | `openspec/changes/persona-commit-signing` (out of scope), ADR-0063 |
| External signers for persona keys (Vault Transit, a KMS) behind the `Signer` trait of `df-agent-channel` | idea | `openspec/changes/persona-commit-signing` (design D3, out of scope), ADR-0063 |
| Route `@handle` mentions in forge comments and chats to the persona with that handle | idea | `openspec/changes/persona-identity` (out of scope), ADR-0062 |
| Persona avatars in the chat UI (chat list, persona strip, transcript author), reusing the `persona_avatar` component | idea | `openspec/changes/persona-identity` (out of scope; `iter3-chats` archived without it) |
| Cilium mode, DNS server in the gateway | designed | [`design/egress.md`](../../design/egress.md) §5.3, §12 |
| Persisted per-run egress aggregates (host, verdict, connections, bytes) | designed | [`design/egress.md`](../../design/egress.md) §8, §13 |
| Deny rules at project scope | idea | `openspec/changes/archive/2026-11-03-iter2-egress-deny-rules` (non-goal) |
| Hide or filter denied rows on the traffic page | idea | `openspec/changes/archive/2026-11-03-iter2-egress-deny-rules` (non-goal), together with the traffic filter work |
| Live refresh of deny rules (and project hosts) on an open traffic page, without a reconnect | idea | `openspec/changes/archive/2026-11-03-iter2-egress-deny-rules` (non-goal) |
| Editing egress rules (see the roadmap line `egress-rule-editing`) | implemented | `openspec/changes/archive/2026-11-20-egress-rule-editing` (originally a non-goal of `iter2-egress-deny-rules`) |
| Make-global hint for cluster-service rules (the hint and "Make global" exist for `http-host` rules only) | idea | `openspec/changes/archive/2026-11-20-egress-rule-editing` (Out of Scope) |
| SQL paging of the egress rules (today all rules are loaded and sliced in memory), when lists exceed a few hundred rules | idea | `openspec/changes/archive/2026-11-03-iter2-egress-deny-rules` (non-goal) |
| Convert the remaining runtime-checked queries of `df-db` to `query!`/`query_as!` (`egress`, `task_events`, `model_providers`, `tasks`, `requests`, `artifacts`, `projects`, `model_usage`, `notify`, `webhooks`, `outbox`; `migrate`/`pool` stay runtime-built) | idea | `openspec/changes/archive/2026-11-17-db-write-ownership` (Out of Scope) |
| Drop the `RUSTSEC-2026-0543` ignore in `deny.toml` (and the `chrono` wrapper ban) once `rmcp`, `openidconnect`, `oauth2` and `pbjson-types` no longer require `chrono`; our crates already use `jiff` (`openspec/changes/archive/2026-11-23-replace-chrono-with-jiff`) | idea | [#243](https://github.com/prskr/dark-factory/issues/243), [RUSTSEC-2026-0543](https://rustsec.org/advisories/RUSTSEC-2026-0543) |
| `dark-factory egress tail` CLI | idea | [`design/egress.md`](../../design/egress.md) §8 |
| Org chart between personas (`reports_to`, delegation allowlists, who may hire whom), per-project persona rosters | idea | ADR-0043 |
| Read-only task mode that rejects a reviewer's pushes, only if reviewers commit in practice | idea | ADR-0041 |
| Heartbeats (periodic wake-ups), only if events, routines and monitors turn out to be insufficient | idea | ADR-0016 |
| Automatic downscaling of image artifacts (e.g. to 2k or 4k on the long side) instead of rejecting images above the size and pixel limits | idea | ADR-0048 (amended 2026-11-03) |
| Agent memory phases 3 and 4: curator routine, embedding or model-based selection, entity memory | decided | ADR-0040 |
| SSH repository URLs, issue-only trackers | idea | `openspec/changes/archive/2026-10-30-iter2-multi-forge` |
| Issue tracker separate from the forge, e.g. GitHub as forge with Jira for issues: a per-project issue provider (world `issue-provider`) that `list_issues`, `create_issue` and the `create_task` issue check use instead of the forge | idea | `openspec/changes/chat-issue-tools` (design, "`create_task` with `issue`") |
| Link an issue to an existing task, or change it: by an agent tool and by a human in the task UI (today the issue is set when the task is created and does not change) | idea | `openspec/changes/chat-issue-tools` (non-goals) |
| Agents manage issues: close and reopen, edit title and body, labels, assignees | idea | `openspec/changes/chat-issue-tools` (non-goals) |
| GitHub App authentication for the GitHub plugin: installation tokens minted and cached by the host (JWT signed with the app key); needs an ADR | idea | `openspec/changes/archive/2026-11-01-iter2-github-plugin` |
| Shared crate for forge plugins (HTTP transport, draft prefixes), once a third forge plugin exists | idea | `openspec/changes/archive/2026-11-01-iter2-github-plugin` (D4) |
| Transcript archival of finished runs to the blob store (zstd JSONL) | idea | ADR-0012 |
| Forge activity outside runs: PR merged or closed, review submitted, CI failed after the run ended; needs transcript rows without a run | idea | ADR-0046, `openspec/changes/archive/2026-11-04-forge-activity-transcript` |
| Further factory activity in the transcript: an agent woken by another task; and factory activity outside runs (needs transcript rows without a run; webhook events of a task without a run show only when the next run delivers them) | idea | ADR-0057, `openspec/changes/artifact-written-transcript-events`, `openspec/changes/archive/2026-11-20-transcript-readability` |
| Held egress connections pending a `network-access` decision: hold a `not-allowlisted` CONNECT (or port-80 request) up to ~60 s while the user decides, re-check on each policy snapshot, so the agent's call succeeds without a retry; needs a deny signal to the gateway (deny decisions change no snapshot today) and per-client timeout handling | designed | `openspec/changes/egress-held-connections`, [`design/egress.md`](../../design/egress.md) §8 |
| Sandbox client timeouts that fit the egress hold (for example `PIP_DEFAULT_TIMEOUT` in the sandbox environment), so tools with short timeouts benefit from a held connection | idea | `openspec/changes/egress-held-connections` (Out of Scope) |
| Push notification when the gateway holds a connection for a `network-access` decision, with a notification permission flow | idea | `openspec/changes/egress-held-connections` (Out of Scope) |
| Commit links in forge activity: commit or compare URL from the forge integration (WIT) for push rows | idea | ADR-0046, `openspec/changes/archive/2026-11-04-forge-activity-transcript` |
| WASI 0.3 guests for plugins | idea | ADR-0002 |
| Hide hidden-path content from the repository history: the Git proxy refuses blob fetches for hidden paths (blobless clones fetch them lazily today) | idea | ADR-0054, `openspec/changes/iter3-hidden-paths` (out of scope) |
| Seccomp profile for the harness beyond `RuntimeDefault` | idea | ADR-0054 |
| Claude Code managed settings (`/etc/claude-code/`, mounted by `df-k8s`, read-only under Landlock) so repository `.claude/settings.json` can't override hooks or permissions; verify the mechanism in the current Claude Code docs first | idea | ADR-0054, issue #61 |
| Separate UIDs for runtime and harness | idea | [`design/agent-run.md`](../../design/agent-run.md) §17 |
| LSP support | idea | context §4.2 |
| Cloud VM sandboxes (conflicts with current non-goals) | idea | [`design/cloud-vm-sandboxes.md`](../../design/cloud-vm-sandboxes.md) |
| Live cluster tests in CI: run the ignored `df-k8s` live tests (`DF_LIVE_*`) against a kind cluster | idea | `openspec/changes/archive/2026-11-07-sandbox-lifecycle-resilience` |
| Valkey session store for the web UI as an alternative to PostgreSQL (performance: no database round trip per request); needs its own per-session lock for token refresh | idea | `crates/df-web/src/auth/store.rs` |
| Credential form autocomplete: Secret name from the Secrets in the factory namespace, key from the chosen Secret's keys; free text stays allowed with a soft "not found" hint, plain inputs when listing fails. The control plane gets `list`/`get` on Secrets in its namespace (values readable is accepted for a developer tool; no separate secrets namespace); only key names reach the UI | decided | design canvas, "Later" row |
| Phone layout of the network traffic page: at 390 px the page scrolls horizontally, because the Connections graph keeps its 398 px minimum width and the panels stay side by side instead of stacking | idea | `openspec/changes/archive/2026-10-30-ui-design-alignment/review-log.md` (browser check) |
| Interrupt the current turn without ending the run: the agent stops the turn and waits in the same run (sandbox kept) for the next message; today "Stop" ends the run | implemented | `openspec/changes/archive/2026-11-09-interrupt-turn` |
| "Send and interrupt" on a held-back message: one action that interrupts the current turn and starts the next one with that message | idea | `openspec/changes/archive/2026-11-09-interrupt-turn` (proposal, out of scope) |
| Highlighting of tool-call content: diff colouring (+/− lines), file reads highlighted by extension | idea | ADR-0047, `openspec/changes/archive/2026-11-05-iter3-markdown-rendering` |
| Operator-supplied `.tmTheme` code themes from a mounted path | idea | ADR-0047 |
| Code themes that follow the inverted agent bubble (dark code theme in light-mode agent bubbles) | idea | ADR-0047 |
| Content-Security-Policy for the web UI (needs Alpine's CSP build or a nonce strategy) | idea | `openspec/changes/archive/2026-11-05-iter3-markdown-rendering` (design) |
| Remaining low-severity tech debt | — | [`docs/tech_debt.md`](../../docs/tech_debt.md) |
| Lifecycle event extensions: a "started" event for volumes (`volume.provisioning`), run and task state events, two signatures during key rotation, delivery history and manual redelivery, hot reload of key and instance subscriptions, per-subscription concurrency or rate limits, the `can()` permission check instead of the `admin` role check | idea | ADR-0049, `openspec/changes/archive/2026-11-04-lifecycle-events` |
| New task from an issue mention on an issue without an active task (persona choice, prompt, guard against outsiders spending compute) | decided | ADR-0015, ADR-0051, `openspec/changes/archive/2026-11-05-iter3-webhooks` |
| Webhook secret override per project: optional project credential reference, route `POST /webhooks/{plugin}/projects/{key}` verified with the project's secret (else the plugin's) and routed only to that project; additive, no WIT change | idea | ADR-0051, `openspec/changes/archive/2026-11-05-iter3-webhooks` |
| Wake on CI failures that an external CI reports only as a Forgejo commit status (Forgejo 15 sends no webhook for commit statuses; for example polling statuses, or a Forgejo version that adds the event) | idea | `openspec/changes/archive/2026-11-05-iter3-webhooks` (design D9) |
| Edit own PR comments: agents edit or delete PR comments and review comments they posted | idea | `openspec/changes/archive/2026-11-05-iter3-review-tools` |
| Agents review in the forge: agents submit reviews (verdict, line comments) and read other tasks' pull requests, as the reviewer of [`iteration-3.md`](iteration-3.md) demo step 2 | idea | ADR-0036, `openspec/changes/archive/2026-11-05-iter3-review-tools` |
| Branch suggestions in the composer's "Existing branch" field from the head branches of open PRs (`pull-requests.list-open`, native `<datalist>`) | idea | `openspec/changes/iter3-branch-workflows` |
| Rebase third-party commits on existing branches: accept rebased copies of commits already on the branch in `df:identity` (same author, author date and patch) | idea | `openspec/changes/iter3-branch-workflows` (non-goal) |
| Waking a task on CI success or recovery | idea | `openspec/changes/iter3-ci-tools` |
| Re-running or cancelling CI jobs from a factory tool | idea | `openspec/changes/iter3-ci-tools` |
| CI and PR read tools (`list_pull_requests`, `read_ci_status`, `read_ci_log`) in chats | idea | `openspec/changes/iter3-ci-tools` |
| Signing of images and the Helm chart (cosign), SBOMs and provenance attestations for releases | idea | `openspec/changes/archive/2026-11-04-release-versioning` |
| Pruning old images and chart versions from GHCR | idea | `openspec/changes/archive/2026-11-04-release-versioning` |
| Chat autocomplete of repository file and skill names; repository paths directory by directory at a commit resolved when the composer opens (task branch, else its base; chats: base branch), listings cached in the browser | decided | `openspec/changes/archive/2026-11-06-web-assets-typescript`, `openspec/changes/forge-repo-contents` |
| Fuzzy repository path search (recursive listing or a scheduled repository index) | idea | `openspec/changes/forge-repo-contents` |
| Image builds from `.dark-factory/Containerfile` (UI only, human-triggered, current commit of the base branch, no `project-config` approval): builder without credentials and a separate pusher in an operator-managed build namespace, image referenced by digest, failed builds block runs; plus an instance default image and optional `projects.image` | designed | ADR-0059, ADR-0060, `openspec/changes/project-image-builds` |
| Approving an agent's push to a protected path (e.g. a Containerfile under `.dark-factory/` suggested by an agent), then the onboarding guide: project on the default image → agent suggests a Containerfile → approved push → switch to image build | decided | `openspec/changes/protected-path-approval` (to be proposed) |
| Image builds triggered by a push to the base branch (forge webhook), with a "context changed since the last build" hint | idea | `openspec/changes/project-image-builds` |
| Retention of image build logs (e.g. weekly, or once the image was replaced) | idea | `openspec/changes/project-image-builds` |
| Registry-backed layer cache for image builds (needs credentials in the builder) | idea | ADR-0060, `openspec/changes/project-image-builds` |
| BuildKit or Buildah as alternative image builder behind the same context-in, tarball-out interface | idea | ADR-0060, `openspec/changes/project-image-builds` |
| Repository file read tools for agents without a workspace (chats) or for other repositories | idea | ADR-0059, `openspec/changes/forge-repo-contents` |
| JS unit test runner for web UI component logic | idea | `openspec/changes/archive/2026-11-06-web-assets-typescript` |
| Type check with the native TypeScript compiler as a pinned standalone binary instead of `npx` | idea | `openspec/changes/archive/2026-11-06-web-assets-typescript` |
| Project list task counts in status tones (plain numbers: Queued grey, Running blue, Waiting orange, Done ink; no underline), as on the board "Settings · projects, two-line rows (1350)" | idea | `openspec/changes/archive/2026-11-14-ui-settings-list-rows`, `docs/design-workflow.md` (Known deviations) |
| Remove `RUN_PHASE_PREPARING` and `RUN_PHASE_FINALIZING` from `agent.proto` (wire change; the runtime sends neither, the control plane ignores both since `run-state-machine`) | idea | `openspec/changes/archive/2026-11-17-run-state-machine` (Out of Scope), ADR-0061 |
| Move the remaining hand-written `pg_stat_activity` lock-wait loops in tests (`df-agent-channel` session, `df-db` runs/git_pushes/tasks/dependency/transcript tests, `df-web` reset_workspace) onto `df_test_postgres::wait_for_lock_wait`, which has a timeout | idea | `openspec/changes/archive/2026-11-17-run-state-machine` (review-log.md, S12) |
| Follow-ups of `markdown-editor`: replace `swc` with `esbuild` for the component scripts (one file each, no bundling); highlighting for non-Markdown text (skill supporting files); a warning before leaving a page or closing a dialog with unsaved changes | idea | `openspec/changes/markdown-editor` (Out of Scope, design D5a) |
| Align the shared UI with the persona page boards: `.md-body` heading sizes and a `border-line` border on fenced code (boards "Persona page · system prompt"), a `danger` border on controls with `aria-invalid` (board "Persona page · general, model error"), pill tabs and a sticky save button on phone settings pages (board "Phone · persona page, general"); today the UI keeps its existing styles everywhere | idea | `openspec/changes/markdown-editor` (review-log.md, visual check) |
| Notice new secret rules: a Renovate custom regex manager on the `kingfisher-rules` version in the header of `crates/df-gateway/rules/secrets.yml` (moves to `df-core` with `iter6-agent-memory`) and in `NOTICE` (datasource `crate`); its PR is the trigger to diff the new `betterleaks.yml` against the curated subset, adopt rules by hand and measure the scan time again. Today nothing tracks the vendored rules (the pinned Kingfisher CLI of the pre-commit hook is separate) | idea | `crates/df-gateway/README.md` ("Updating the rules"), `openspec/changes/iter6-agent-memory` (design D4) |
| Single responsive markup for list rows: today task, project and provider lists render a desktop row and a phone card for each item, so text and CSS locators match twice and the e2e suite needs scoping or role locators | idea | `openspec/changes/e2e-locator-lint` (Out of Scope) |
| Shared accept loop with backoff: `df-tls/src/reload.rs`, `df-gateway/src/proxy.rs`, `df-gateway/src/git/server.rs` and `factory-agent/src/runtime_socket.rs` each copy the loop that logs a transient accept error (EMFILE, ECONNABORTED) and sleeps a fixed 100 ms | idea | `openspec/changes/test-waits-on-conditions` (Out of Scope) |
| Tech-debt rule as OpenSpec update guidance: once the OpenSpec CLI supports `operations` guidance beyond `apply` and `archive` (2.1.1), move the `cargo xtask tech-debt for --change` rule from `context` into the guidance for updating a change | idea | `openspec/changes/tech-debt-register` (Out of Scope) |
| "Needs you" group or filter in the task list; revisit if the needs-you dots prove insufficient | idea | `openspec/changes/archive/2026-11-27-task-list-tree` (proposal, Out of Scope) |
| Reveal the current task in the task list tree when a subtask's page is opened by a direct link (open its ancestors automatically) | idea | `openspec/changes/archive/2026-11-27-task-list-tree` (proposal, Out of Scope) |
| A parent task's agent marks its subtasks done (e.g. a research subtask in review without PR), so the parent can complete once nothing is open | idea | `openspec/changes/archive/2026-11-27-task-list-tree` (proposal, Out of Scope) |
| Secret storage plan, change 2: secret stores as WASM plugins (out-of-tree stores such as OpenBao or Azure Key Vault), routed by the scheme of the secret reference; includes a static check of a reference by its store, so forms can reject references their store would refuse | idea | ADR-0065, `openspec/changes/secret-store-opaque-ref` (Non-Goals) |
| Secret storage plan, change 3: OAuth grants encrypted in PostgreSQL, with the data key in the secret store (`create_if_absent`); grants Kubernetes `delete` on Secrets for grant cleanup | idea | ADR-0065, `openspec/changes/secret-store-opaque-ref` (Non-Goals) |
| Secret storage plan, change 4: auth modes in the plugin host and the GitHub App (private key in the secret store) | idea | ADR-0065, `openspec/changes/secret-store-opaque-ref` (Non-Goals) |
| Secret storage plan, changes 5 and 6: Forgejo OAuth app, OAuth for MCP servers | idea | ADR-0065, [`iteration-4.md`](iteration-4.md) decision 7 |
| Configurable secret store for secrets Dark Factory generates without an operator-given reference (persona signing keys); today always the built-in Kubernetes store | idea | ADR-0065, `openspec/changes/secret-store-opaque-ref` (Non-Goals) |
