# Proposal

## Why

Projects need setup that the agent should not have to work out in every run: install tools on a fresh workspace, refresh dependencies, seed or migrate a sidecar database (change `sidecar-services`), check commit messages. Today there is no place for it. Commit checks for agents exist only as a Claude Code hook in the repository (`scope-prefixed-commits`, a stopgap "until Dark Factory's commit hooks exist"), and Git hooks that a setup step installs never run because the runtime points `core.hooksPath` at an empty directory. This change is Kaneo DF-33 ("Workspace lifecycle hooks") plus the project commit hooks of `design/agent-run.md` §7.1.

## What Changes

- **Lifecycle hooks per project** (UI only, every board member): an ordered list of hooks, each with phase, name, shell command, timeout and failure policy. One command field covers inline snippets and repository scripts (`./scripts/df-setup.sh`). Phases:
  - `workspace-init`: after prepare, until it succeeded once on the workspace. The runtime keeps a marker in `/data/runtime` on the task volume once at least one `workspace-init` hook ran and none with `fail` failed. A clone, "Reset workspace", a lost volume and an `emptyDir` workspace have no marker; a pod killed during init or a `fail` hook makes it run again in the next run.
  - `run-start`: every run, after `workspace-init`, before the harness starts. Sidecars are ready by then (their start probes gate the agent container).
  - `run-end`: after the harness stopped, before the push and the WIP snapshot, whenever finalize runs after the harness started (normal end, cancel, budget stop). Always `warn`. All `run-end` hooks of a run share one time cap (project setting, default 60 s, at most 120 s, and never more than half of `runs.cancelGraceSeconds`).
- **Failure policy** `fail` or `warn` (default `warn`). A `fail` hook that fails at `workspace-init` or `run-start` ends the run `FAILED` before the harness starts, with a reason naming the hook, phase and exit code (or timeout). No automatic retry; finalize still pushes and snapshots. A failing `warn` hook continues the run.
- **Where hooks run**: in every task run with a writable workspace. Never in chats. In read-only subtasks only when the project switch "Run hooks in read-only subtasks" is on (default off); nothing they change is pushed. A reconnect of the runtime doesn't run hooks again; a new pod for the next run does.
- **Sandbox**: each hook runs as `/bin/sh -c <command>` in the project image, as the harness user, with exactly the harness's Landlock domain, runtime socket and environment (proxy, `HOME`, `Assign` variables) plus the hook variables, cwd `/data/repo`, stdin empty. No secrets, no access to `/data/runtime` or the mTLS key; egress through the gateway like the agent's. Harness files and skills are written after the `run-start` hooks, so a hook can't change what the harness starts with. Every process a hook leaves behind is killed when it ends, also one that left its process group: long-running services belong in sidecars. A cancel during a setup hook kills it and ends the run `CANCELLED` after finalize.
- **Hook variables**: lifecycle hooks and commit hooks get `DF_PROJECT_KEY`, `DF_TASK_KEY`, `DF_TASK_TITLE`, `DF_RUN_ID`, `DF_BASE_BRANCH`, `DF_TASK_BRANCH` and `DF_HOOK_PHASE` as environment variables, so repository scripts can read them too. The "Hooks" tab lists them.
- **Output**: the runtime sends every hook run as one new transcript event `HookRun` (phase, name, exit code or timeout, duration, output): first and last 32 KiB of the combined output. The control plane stores it as a transcript item of the new kind `hook_run` (transcript items, archived change `transcript-items`), with secrets masked. The UI shows it as an activity row with the output folded. The model never sees it.
- **Agent sees failed setup**: failed `warn` hooks of `workspace-init` and `run-start` are added to the run's first prompt as a hidden block (name, phase, exit code, last 4 KiB of output). Successful hooks are not mentioned.
- **Commit hooks per project** (§7.1, same UI tab): commands per hook type `pre-commit`, `prepare-commit-msg`, `commit-msg`, each with a timeout. When a run has any, the runtime generates `/run/factory/git-hooks` (one script per type that calls the new runtime subcommand `factory-agent git-hook`) and sets the agent's `core.hooksPath` to it; otherwise the empty directory stays. Commands run in order; the first failure fails the Git hook with the command's output. Same rules for chats and read-only subtasks as lifecycle hooks. The runtime's own Git calls keep the empty hooks directory. Feedback, not enforcement: `--no-verify` still works; CI and push checks enforce.
- **Landlock**: the harness domain gets read and execute on `/run/factory/git-hooks`.
- **Project settings tab "Hooks"** for every board member: lifecycle hooks, commit hooks, the read-only subtask switch and the `run-end` time cap. Saving replaces the lists and writes one audit entry `project.hooks.update` with old and new values.
- **Protocol**: `Assign.workspace` gets `lifecycle_hooks = <n1>` and `run_end_hooks_limit = <n2>` (new messages `LifecycleHook`, enums `LifecycleHookPhase`, `HookFailurePolicy`); the existing, unused `git_hooks` field carries the commit hooks. The transcript event gets `hook_run = <n3>` and the transcript item (`Item`, from `transcript-items`) gets `hook_run = <n4>`. Final numbers are assigned at implementation.
- **Docs**: new how-to "Project hooks", sandbox security page, agent runs architecture page, `design/agent-run.md` §7.1 and §14 (implemented, project scope only), and how to move this repository's commit-message check from `.claude/settings.json` to a project `commit-msg` hook.

## Out of Scope

- **Instance-scope hooks** (decided: project only for now): Kaneo DF-227, a layer that runs before the project hooks, independent of the repository file (Kaneo DF-32).
- **Hooks in the repository configuration file** `.dark-factory/config.toml`: Kaneo DF-32. It adds a third layer after the project's hooks, failure policy default `warn` (ADR-0039).
- **Turn-based hooks for the built-in loop** (full-harness mode, change `full-harness-mode`): backlog (proposed at archive). Native harness hooks through the harness settings and the repository's harness config stay as they are.
- **Removing the Claude Code commit-message hook of this repository** (`.claude/settings.json`, `scope-prefixed-commits`): a follow-up once this change is deployed and the project `commit-msg` hook is configured; backlog (proposed at archive).
- **Templates (minijinja) in hook commands**: rejected (decided by Peter Kurfer, 2026-12-22): environment variables need no quoting rules and reach repository scripts (design D2).
- **Hooks in chats**: rejected (decided: no point in a chat).
- **Long-running helper processes started by hooks**: rejected; sidecars (`sidecar-services`) run services.
- **Running `workspace-init` again when its hook list changes**: rejected for now (decided by Peter Kurfer, 2026-12-18; revisit after real use); "Reset workspace" applies new init hooks to an existing workspace (design D3).
- **Admin-only editing**: rejected (decided: every board member; hooks gain no privilege, ADR-0082).
- **Secret masking in the hidden prompt block**: rejected; the agent can read the same environment and files itself.
- **Git config entries per project** (§7.1, `Workspace.git_config`): backlog (proposed at archive); not needed for hooks.

## Capabilities

### New Capabilities
- `lifecycle-hooks`: hook definition per project, phases and the `workspace-init` marker, where hooks run, sandbox and environment, timeouts and failure policy, run outcome, `run-end` cap, transcript event, hidden prompt block.
- `commit-hooks`: commit hook commands per project, the generated hook directory, the `git-hook` subcommand, ordering, timeouts and failure output.

### Modified Capabilities
- `git-hardening`: the agent's `core.hooksPath` points at the generated commit hook directory when the run has commit hooks.
- `sandbox-filesystem-isolation`: read and execute on the generated commit hook directory.
- `configuration-management`: the "Hooks" tab of the project settings page, validation and audit.
- `run-orchestration`: `Assign` carries the hooks that apply to the run.

## Impact

- **Code**: `crates/factory-agent/src/runner.rs` (hook runner between prepare, harness start, stop and finalize; hidden block in the first prompt), `crates/factory-agent/src/workspace.rs` (the `workspace-init` marker), `crates/factory-agent/src/cli.rs` (`git-hook` subcommand), `crates/factory-agent/src/git.rs` (hooks path), `crates/factory-agent/src/sandbox/ruleset.rs` (Landlock rule), `crates/df-sandbox-contract/src/paths.rs` (hook directory), `crates/df-agent-channel/src/assign.rs` (hooks into `Assign`), `crates/df-agent-channel/src/session.rs` and the item builder of `transcript-items` in `crates/df-db/src/transcript.rs` (masked `hook_run` item), `crates/df-db/src/projects.rs` (tables, columns, queries), `crates/df-web/src/config_pages.rs` (Hooks tab), `crates/df-web/src/transcript/` (activity row), `crates/df-core` (hook types and validation).
- **Tech debt** (all stay, out of scope):
  - TD-142 (a teardown aborted at shutdown leaves the sandbox, `crates/df-agent-channel/src/session.rs`): this change only masks one event kind in the batch handling and doesn't touch teardown.
  - TD-92 (the continuation summary reads every earlier transcript event, `crates/df-agent-channel/src/summary.rs`): this change only skips `HookRun`; the fix belongs to `better-continuation-summary`.
  - TD-150 and TD-151 (continuation summary tool lines, `crates/df-db/src/transcript.rs`): this change only adds the `hook_run` kind to the item builder and doesn't touch tool lines or the recent window.
  - TD-153 (hand-written TOML escaper for Mistral Vibe, `crates/df-core/src/harness/mistral_vibe.rs`): matches by directory only; this change adds hook types to `crates/df-core` and doesn't touch harness configuration.
  - TD-122 and TD-148 (`crates/df-e2e/`): match by directory only; the new e2e tests don't touch the Artifacts tab or code themes.
- **Spec overlap**: `sidecar-services` also modifies `sandbox-filesystem-isolation` "Harness filesystem access" (`/var/factory/shared`); the change archived second merges both texts (task 5.3).
- **Protocol**: `contract/proto/darkfactory/agent/v1/agent.proto` (new fields and messages), `contract/proto/darkfactory/transcript/v1/transcript.proto` (new event kind). Additive.
- **Database**: `hook_run` added to the `kind` check of `transcript_items`; new tables `project_lifecycle_hooks`, `project_commit_hooks`; columns `projects.hooks_in_read_only_subtasks`, `projects.run_end_hooks_limit_seconds`.
- **Open changes**: `transcript-items` is implemented and archived: this change builds on its item table and builder and adds the item kind `hook_run` (complete at insert, never a draft) to `Item` and to the `kind` check of `transcript_items`; no edit of `transcript-items` needed. `sidecar-services`: its out-of-scope item "Seed data through lifecycle hooks" points here; seeding and migrations are `run-start` hooks because sidecars keep no state. `full-harness-mode`: its loop starts after `run-start` and stops before `run-end` like an ACP harness.
- **Kaneo**: DF-33 is built in part (instance scope moves to DF-227, the repository file stays with DF-32). DF-32 gets the lifecycle and commit hook layer of the repository file on top of this change. DF-34 (sidecars) uses `run-start` hooks for seeding.
- **Domain model**: new glossary terms **Lifecycle hook** and **Commit hook**. New ADR-0082 "Project hooks run as the harness and are board settings".
