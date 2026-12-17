# Tasks

Write each test first and watch it fail (TDD). Scenario names refer to the change's specs (`lifecycle-hooks`, `commit-hooks`, …).

## 1. Contract and domain types

- [ ] 1.1 `contract/proto/darkfactory/agent/v1/agent.proto`: messages `LifecycleHook`, enums `LifecycleHookPhase`, `HookFailurePolicy` (design D12), fields `Workspace.lifecycle_hooks = <n1>` and `Workspace.run_end_hooks_limit = <n2>`. `contract/proto/darkfactory/transcript/v1/transcript.proto`: message `HookRun`, enum `HookOutcome`, `Event.hook_run = <n3>` and `Item.hook_run = <n4>` (`Item` from `transcript-items`). Assign the final numbers (next free in `Workspace`, in the `Event.kind` oneof and in the `Item.kind` oneof at implementation time, checked against `reserved` entries) and replace `<n1>`–`<n4>` in proposal, design and specs. Update the comment of `Workspace.git_hooks` (project scope only, empty for chats). Verify: `cargo build -p df-proto`.
- [ ] 1.2 `crates/df-sandbox-contract/src/paths.rs`: `SANDBOX_GIT_HOOKS_DIR = "/run/factory/git-hooks"` and the marker path `/data/runtime/workspace-init.done`, with a test that both lie in the run and runtime directories.
- [ ] 1.3 `crates/df-core`: types `LifecycleHook`, `CommitHook`, `ProjectHooks` (lists, switch, cap) with `validate` (design D6 limits; name pattern and uniqueness; `run-end` always `warn`). Unit tests first: "Inline snippet", "Repository script", "Duplicate name", "run-end with fail", "Commit message check", "Cap out of range".

## 2. Storage

- [ ] 2.1 Migration: tables `project_lifecycle_hooks`, `project_commit_hooks` and columns `projects.hooks_in_read_only_subtasks`, `projects.run_end_hooks_limit_seconds` (design D13). Verify with the `database-migrations` tests (container-backed; CI if no socket).
- [ ] 2.2 `crates/df-db/src/projects.rs`: read the hooks of a project in order; `replace_project_hooks` replacing lists, switch and cap in one transaction with the audit entry `project.hooks.update` (old and new values). Regenerate `.sqlx/`. DB tests: order kept, cascade with the project, "Audit entry".

## 3. Control plane

- [ ] 3.1 `crates/df-agent-channel/src/assign.rs`: fill `lifecycle_hooks`, `git_hooks` and `run_end_hooks_limit` per design D4 (writable task: yes; read-only subtask: per switch; chat: empty). Tests: `run-orchestration` "Task run", "Chat run"; `lifecycle-hooks` "Chat", "Read-only subtask with the switch off", "Read-only subtask with the switch on" (Assign side); `commit-hooks` "Chat".
- [ ] 3.2 Item builder of `transcript-items` (`crates/df-db/src/transcript.rs` and its submodules, called from `crates/df-agent-channel/src/session.rs`): a `HookRun` event becomes one `hook_run` item, `complete` at insert, no search text, `output` masked with `df_core::secrets::builtin_rules().mask_text`. Migration: add `hook_run` to the `kind` check of `transcript_items`. Tests: "Token in the output", "Passing hook" (stored item). Prerequisite: `transcript-items` implemented.
- [ ] 3.3 Continuation summary (`crates/df-agent-channel/src/summary.rs`) and history search leave `HookRun` out. Tests: a summary and a search over a transcript with a hook run contain no hook output ("Hook runs in the task page", second sentence).
- [ ] 3.4 Run outcome: a `RunReport` `FAILED` with a lifecycle hook detail is not resumed automatically. Router/channel test: "Migration fails" (control-plane side: task `failed`, no new run).

## 4. Runtime: lifecycle hooks

- [ ] 4.1 `crates/factory-agent/src/hooks.rs` (new module): run one hook as `<runtime> sandbox -- /bin/sh -c <command>` with the harness environment (reuse the spawn setup of `runner.rs` `spawn_harness`), the four `DF_*` variables, cwd `/data/repo`, stdin null, own process group; wait for the shell, then kill the process group (TERM, 5 s, KILL); timeout; capture stdout and stderr interleaved, first and last 32 KiB. Extend the kept variables of `crates/factory-agent/src/sandbox.rs` with the four names. Tests (with Landlock where the test host supports ABI 6, else as in the existing sandbox tests): "Runtime files out of reach", "Environment", "Background process", "Hanging hook", "Long output".
- [ ] 4.2 Phase runner: hooks of a phase in order; `fail` stops the phase and marks the rest `skipped`; emit one `HookRun` per hook. Tests: "Warn continues", "Fail stops the phase", "Passing hook".
- [ ] 4.3 `crates/factory-agent/src/workspace.rs` and `runner.rs`: `workspace-init` after prepare when the marker is missing; marker written when no `fail` hook failed; marker removed before a fresh clone. Tests: "First run", "Pod lost during init" (marker missing, `.git` present), "After Reset workspace" (empty volume), "Failed warn hook" (marker written), "Agent removes the marker" (harness under Landlock can't touch it).
- [ ] 4.4 `runner.rs`: `run-start` after `workspace-init`, before `start_harness`; on a `fail` failure skip the harness, finalize and report `FAILED` with detail `lifecycle hook <name> (<phase>) failed: exit <code>` / `timed out after <d>`. Tests: "Migration fails" (runtime side), "Unpushed commits from an earlier run", "Reconnect" (`lifecycle-hooks` and `run-orchestration`: a duplicate `Assign` after reconnect runs no hook; hooks stay those of the first `Assign`).
- [ ] 4.5 `runner.rs`: `run-end` after `stop_harness`, before `finalize_run`, only when the harness started, within `run_end_hooks_limit`; a hook at the cap is killed and recorded `timed_out`, later ones `skipped`. Tests: "Cleanup in the snapshot", "Cancelled run", "Cap reached", "Harness never started".
- [ ] 4.6 First prompt: one hidden content block for failed `warn` hooks of `workspace-init` and `run-start` (name, phase, exit code or timeout, last 4 KiB). Tests: "Failed warn hook" (`Agent told about failed setup`), "All hooks passed".

## 5. Runtime: commit hooks

- [ ] 5.1 `crates/factory-agent/src/cli.rs`: subcommand `git-hook <type> <args…>` reading `/run/factory/git-hooks/hooks.json`, running the commands of the type in order as `/bin/sh -c '<command>' git-hook <args>`, with timeout and process-group kill, first failure exits non-zero with the command's output. Tests: "Message file argument", "First failure stops", "Timeout".
- [ ] 5.2 Before prepare, write `/run/factory/git-hooks/` (`hooks.json` and one `#!/bin/sh` script per configured type calling `/opt/factory/factory-agent git-hook`), or nothing without commit hooks. `crates/factory-agent/src/git.rs`: render `core.hooksPath` to that directory when it exists, else `/opt/factory/hooks-empty`; runtime Git calls keep `-c core.hooksPath=/opt/factory/hooks-empty`. Tests: "Agent commits", "Runtime push", "Commit by a lifecycle hook", `git-hardening` "Hooks path changed by the agent" and "Planted configuration" (still passing).
- [ ] 5.3 `crates/factory-agent/src/sandbox/ruleset.rs`: read and execute on `/run/factory/git-hooks` when it exists. Tests: `sandbox-filesystem-isolation` "Commit hook directory", `commit-hooks` "Agent edits the hook directory", "Toolchain under a top-level directory" (still passing). Rebase the MODIFIED requirement text on `sidecar-services` (`/var/factory/shared`) if that change is archived first.

## 6. Web UI

- [ ] 6.1 Draw the Hooks tab (lifecycle hooks by phase with reorder, commit hooks by type, switch, cap; desktop and 390 px) in PenPot (skill `penpot`) and get it approved before 6.2.
- [ ] 6.2 `crates/df-web/src/config_pages.rs`: tab "Hooks" (`tab=hooks`) for every board member, own save button, validation errors at the field, `run-end` without policy choice. Router tests: "Open the tab", "Cap out of range", "run-end has no policy choice"; e2e test (one behavior): "Reorder hooks".
- [ ] 6.3 `crates/df-web/src/transcript/`: `HookRun` as an activity row (phase, name, outcome, duration, folded output). Router test "Activity row"; e2e test that the output opens on demand.
- [ ] 6.4 Change during a run: the run keeps its `Assign` hooks. Test: `configuration-management` "Change during a run" (channel test: save between `Assign` and a reconnect).

## 7. End-to-end

- [ ] 7.1 `crates/df-e2e`: a task run with a `run-start` hook that writes a file and a `commit-msg` command that rejects a message; check the `HookRun` row and the refused commit in the transcript (one test per behavior).
- [ ] 7.2 e2e "Egress through the gateway": a hook fetching a host outside the allowlist is refused and shows in the egress log.
- [ ] 7.3 e2e "Sidecar seeding" (only once `sidecar-services` is implemented; else leave a test that the hook runs before the harness's first turn): the hook reaches the sidecar at `localhost`.

## 8. Docs

- [ ] 8.1 New how-to `docs/content/using/project-hooks.md`: lifecycle hooks (phases, marker, policies, where they run, environment, limits, re-runnable hooks, writing to ignored paths), commit hooks, examples (dependency fetch, sidecar seeding, `commit-msg` check). Include how to move this repository's commit-message check from `.claude/settings.json` to a project `commit-msg` hook.
- [ ] 8.2 Update `docs/content/security/sandbox.md` (hooks run in the harness's domain, commit hook directory, feedback not enforcement), `docs/content/architecture/agent-runs.md` (run sequence with hooks, `FAILED` by a hook), `design/agent-run.md` §7.1 and §14 (status implemented, project scope only, board members, `/run/factory/git-hooks` via `git-hook`), `docs/content/using/tasks.md` (hook rows in the transcript). Verify with `just docs-build`.

## 9. Finish

- [ ] 9.1 `cargo clippy --all-targets --all-features -- -D warnings`, `cargo machete`, `cargo xtask tech-debt for --change openspec/changes/project-hooks` (name new entries in the proposal), `openspec validate project-hooks --strict`.
