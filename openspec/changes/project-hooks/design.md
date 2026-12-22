# Design

## Context

See proposal.md, "Why". Current state that the design builds on:

- **Run sequence** (`crates/factory-agent/src/runner.rs`, `run_session`): `check_confinement` (Landlock probe) → `prepare_phase` (`workspace::prepare_workspace`) → `start_harness` (session state restore, harness files, spawn) → `drive_session` (turns, push after each turn) → `stop_harness` (5 s grace, then kill) → `finalize_run` (config rewrite, task branch push, WIP snapshot, session state pack, `RunReport`).
- **Fresh vs. existing workspace** is decided only by `/data/repo/.git` existing (`crates/factory-agent/src/workspace.rs`). A read-only workspace runs on an `emptyDir` and clones on every run.
- **Harness spawn**: `<runtime> sandbox -- <cmd>` applies the Landlock domain and removes every `DF_*` variable except `DF_RUNTIME_SOCK`, `DF_RUN_DIR`, `DF_LOG_FORMAT` and `DF_HARNESS_CA_FILE` (`crates/factory-agent/src/sandbox.rs`). The environment is cleared and rebuilt from the runtime's start environment, the proxy variables, `HOME` and `AcpHarness.env`. All processes run as the pod user (1000); there is no second UID (ADR-0054).
- **Reconnect**: the runtime drops a duplicate `Assign` after a reconnect and never repeats prepare or harness start within one process. A new pod is a new run.
- **Commit hooks**: `Workspace.git_hooks` (`GitHookCommand`, `GitHookType`) exists in `agent.proto` and is always sent empty (`crates/df-agent-channel/src/assign.rs`). The agent's `.git/config` sets `core.hooksPath=/opt/factory/hooks-empty`; the runtime's own Git calls pass the same with `-c`.
- **Transcript**: `transcript-items` is implemented and archived: the control plane stores transcript items in `transcript_items` (`Item` payload, kinds in a `CHECK`), built from the runtime's transcript events. The runtime emits `TurnStarted`, `UserMessage`, chunks, tool calls, `Plan`, `TurnEnded`, `Notice`. `ForgeActivity` and `FactoryActivity` are control-plane only. `ContentBlock.hidden` exists for prompt blocks the UI hides.
- **Secret masking** (`df-core/src/secrets.rs`, `mask_text`) is control-plane code; `factory-agent` may not depend on `df-core` (`docs/architecture.md`, rule 5).
- **Sidecars** (change `sidecar-services`): native sidecars whose start probes gate the agent container, task runs only, no state between runs.

## Goals / Non-Goals

**Goals:** one hook runner in the runtime for the three phases; commit hooks through a runtime subcommand like `git-sign`; hooks never get more than the harness has.

**Non-Goals:**
- Instance-scope hooks, repository-file hooks: see proposal, "Out of Scope".
- A hook process that outlives its hook (helper daemons): rejected, sidecars instead.
- Parallel hooks within a phase: rejected; ordered and sequential is easier to reason about.
- Git config entries per project (`Workspace.git_config`): backlog (proposed at archive).

## Decisions

Decisions marked **(Peter)** were taken by Peter Kurfer during the exploration (2026-12-16/17); the others are the author's and can be revised in review.

### D1. Project scope only, UI only (Peter)
Hooks are project settings in the database. Instance scope and the repository file come later as extra layers: instance → project → repository file, list entries added in that order (ADR-0039 layering). Instance-wide hooks are their own backlog item, Kaneo DF-227, independent of the repository file (Kaneo DF-32) (Peter, 2026-12-18). The data model keeps a `phase` and `position` per hook so later layers append without migration of existing rows.
*Alternatives:* project + instance in the Helm config; all three layers now. Rejected by Peter to keep the change small.

### D2. One command field (author)
A hook is `/bin/sh -c <command>`. A repository script is just a command (`./scripts/df-setup.sh`). No separate "script reference" type: it would add a form field and a validation path and gain nothing. A script on the task branch can be changed by the agent and affects later runs of that task; acceptable because a hook can do nothing the agent can't (ADR-0082).

Values of the run reach a hook only as environment variables (D5), never by text substitution in the command.
*Alternative:* render the command as a minijinja template, as `crates/df-core/src/header_template.rs` does for provider headers. Rejected by Peter (2026-12-22):
- A template pastes the value into shell code. A branch name may contain `$( )`, backticks, `;` and quotes, and a task title is free text, so every use would need a shell-quote filter. `"$DF_BASE_BRANCH"` is always data.
- The syntaxes clash: `${#var}` is normal shell and `{#` starts a Jinja comment; Go templates (`kubectl -o go-template=…`) use `{{ }}` too.
- A template reaches only the command field, not a repository script the command calls.

What this gives up: a misspelled variable is not an error on save, it is empty at run time. The how-to recommends `set -u`.

### D3. `workspace-init` runs until it succeeded once (Peter)
The runtime writes the marker `/data/runtime/workspace-init.done` after every `workspace-init` hook of the run passed (a failed `warn` hook counts as passed; a failed `fail` hook does not). Before the clone of a fresh workspace the runtime deletes a leftover marker, so a lost `.git` with a kept runtime directory runs init again. The marker is in the runtime directory, which the harness can't write (Landlock), so the agent can't fake or delete it.

| Situation | `.git` | Marker | `workspace-init` |
|---|---|---|---|
| First run | missing | missing | runs |
| "Reset workspace", lost PVC | missing | missing | runs |
| Pod lost during init | present | missing | runs again |
| `fail` hook failed at init | present | missing | runs again in the next run |
| Normal later run | present | present | skipped |
| Read-only subtask (switch on) | `emptyDir` | missing | runs every run |

The marker lives in the outbox directory on the task volume (`Layout::outbox_dir()`, `/data/runtime`, `crates/factory-agent/src/config.rs`), not in `RunContext.runtime_dir` (`/run/factory`, tmpfs), which a new pod starts empty.

The marker is written only when at least one `workspace-init` hook ran (review m4): a project that adds its first init hook later gets it on existing workspaces. Beyond that, the marker records nothing about the hook list (Peter, 2026-12-18): a further hook added later doesn't run on workspaces that already have the marker; "Reset workspace" applies it. A list hash would re-run *all* init hooks after any edit, which surprises more than it helps. Revisit after real use.

A cancel during `workspace-init` leaves no marker (D7).
*Alternative:* run only in the run that cloned (`.git` missing). Rejected by Peter: a pod lost during init left a half-set-up workspace.

### D4. Where hooks run (Peter)
Lifecycle hooks and commit hooks follow the same rule, decided by the control plane when it builds `Assign`:

| Run of | Hooks |
|---|---|
| Task with a writable workspace | yes |
| Read-only subtask | only with the project switch `hooks_in_read_only_subtasks` (default off) |
| Chat | never |

The runtime simply runs what `Assign` carries, so it needs no notion of task kinds.

### D5. Sandbox and environment of a hook (author, per Kaneo DF-33)
- Started like the harness: `<runtime> sandbox -- /bin/sh -c <command>`, the same Landlock domain rules, cwd `/data/repo`, stdin `/dev/null`, its own process group.
- Environment: exactly the harness's (runtime start environment, proxy variables, `HOME`, `AcpHarness.env`, `DF_RUNTIME_SOCK`, `DF_RUN_DIR`) plus the hook variables below. The `sandbox` subcommand gets their names added to the variables it keeps.
- Hook variables (Peter, 2026-12-22), all from `Assign`, the same for lifecycle hooks and commit hooks (D9). A variable without a value is set and empty, so `set -u` works:

  | Variable | Value |
  |---|---|
  | `DF_PROJECT_KEY` | `Assign.task.project_key`, e.g. `DF` |
  | `DF_TASK_KEY` | `Assign.task.task_key`, e.g. `DF-1` |
  | `DF_TASK_TITLE` | `Assign.task.title`, as it was when the run started |
  | `DF_RUN_ID` | `Assign.run_id` |
  | `DF_BASE_BRANCH` | `Assign.workspace.base_branch` |
  | `DF_TASK_BRANCH` | `Assign.workspace.task_branch`; empty in a read-only subtask, which has no task branch |
  | `DF_HOOK_PHASE` | the phase of a lifecycle hook, or the Git hook type of a commit hook (`pre-commit`, …) |
- The runtime socket stays reachable (review M2): it has a fixed path that Landlock's filesystem rules don't cover for `connect()`, the harness's factory tools rely on that, and commits made by hooks need it for signing (`df-git-sign` falls back to the default path). A hook can call factory tools before the harness exists; that is no more than the agent can do. Refusing tool calls while no harness runs would add state for no security gain.
- Building the environment is split from writing the harness files (review M4): `prepare_harness_environment` (`crates/factory-agent/src/harness.rs`) today also delivers the skills and writes `AcpHarness.files` into `HOME`. Hooks get the environment only; the files are written after the `run-start` hooks, right before the harness is spawned. Otherwise a `run-start` hook calling a script the agent changed could rewrite the harness settings the control plane sent.
- When the shell exits, or at the timeout or a cancel, the runtime kills every process it didn't start itself, not only the hook's process group (review M3): `setsid` or a double fork leaves the group, and each hook has its own Landlock domain, so the later harness couldn't signal such a process. The runtime is PID 1 of the agent container (no shared process namespace, `crates/df-k8s/src/render.rs`), so every orphan is reparented to it. No other process runs while a hook phase runs (before the harness starts, after it stopped), so the runtime sends `SIGTERM`, then after 5 s `SIGKILL`, to every PID in `/proc` other than its own (`rustix::process::kill_process`). That the runtime is PID 1 under Kata as well is (unverified); task 4.0 checks it first, and the fallback is `PR_SET_CHILD_SUBREAPER` (`rustix::process::set_child_subreaper`, unverified).
- The runtime waits for the shell's exit, not for the end of the output pipe, so a leftover background process holding the pipe can't block the run. The runtime is outside the domain, so Landlock's signal scoping doesn't stop its kills.
- No new privilege: the harness's Landlock domain, socket and environment, the pod's egress policy. On instances with `sandbox.landlock: disabled` hooks run unrestricted, as the harness does.

### D6. Timeouts and limits (author)
- Per lifecycle hook: default 5 min, 1 s to 60 min.
- `run-end` hooks together: `projects.run_end_hooks_limit_seconds`, default 60, 10 to 120 (the project setting Peter accepted with decision 6; review n5 suggested a fixed value). The budget stop cancels at budget + `runs.cancelGraceSeconds` (default 300 s) and the scheduler kills the pod at budget + 2 × grace. The control plane sends min(project cap, grace / 2) as `run_end_hooks_limit` (review m1), so a smaller configured grace still leaves time for stop, push and WIP snapshot. A hook still running at the cap is killed and recorded as timed out; later `run-end` hooks are skipped and recorded as skipped.
- Per commit hook command: default 60 s, 1 s to 10 min.
- At most 20 lifecycle hooks per phase and 10 commands per commit hook type; command at most 16 KiB; hook name 1–64 characters `[a-z0-9-]`, unique per project.
- Hook time counts against the run's wall-clock budget like any other run time.

### D7. Failure policy (Peter)
- `fail` at `workspace-init` or `run-start`: the remaining hooks of the phase are skipped, the harness is not started, the run ends `FAILED` with detail `lifecycle hook <name> (<phase>) failed: exit <code>` (or `timed out after <d>`). The runtime still finalizes: push of commits from earlier runs, WIP snapshot, `RunReport`. `run-end` hooks don't run (the harness never started). The task becomes `failed` as for other runtime failures; `FAILED` is not resumed automatically (`run-orchestration`, "Automatic resume after infrastructure failures"). A human fixes the hook or the script and sends a message.
- `warn`: the failure is recorded and the run goes on.
- `run-end` is always `warn`; the form shows no policy for it and the database stores `warn`.
- Cancel during a `workspace-init` or `run-start` hook (review M1; author): today the runtime checks for `Cancel` only before prepare and inside `drive_session` (`runner.rs`). The hook runner watches the same cancel signal; on a cancel it kills the running hook (D5), records it `cancelled` and the rest `skipped`, writes no marker, doesn't start the harness and finalizes with outcome `CANCELLED`. Without this, a budget cancel during a long hook would go unanswered until the hard stop kills the pod without finalize.
- The early-failure path of today (`Collected::fail` → `end_run_early`, `workspace: None`, no finalize) is not used for hook failures: they go through `finalize_run` with an outcome built for "harness not started" (review m3).
*Alternative:* start the harness anyway and let the agent fix the script. Rejected by Peter: `fail` would lose its meaning as a gate.

### D8. Recording and agent view (Peter)
- New transcript event `HookRun`, sent by the runtime after each hook: phase, name, outcome (`passed`, `failed`, `timed_out`, `cancelled`, `skipped`), exit code (only for `passed` and `failed`), duration, output (stdout and stderr interleaved in arrival order), `output_truncated`. Output keeps the first and the last 32 KiB with a marker between.
- The control plane's item builder turns each `HookRun` event into one transcript item of kind `hook_run`, `complete` at insert (no draft, no later update), with `output` masked by the built-in rules (`mask_text`); the runtime can't mask (no `df-core`). The item has no search text.
- The web UI shows the `hook_run` item as an activity row (phase, name, outcome, duration; output folded). The continuation summary and history search leave it out. Both already list the kinds they include (`history-search` "Indexed text", `run-orchestration` "Continuation summary entries"), so `hook_run` stays out without a spec delta (review m5).
- Failed `warn` hooks of `workspace-init` and `run-start` are added to the first prompt of the run as one hidden content block: per hook name, phase, exit code or timeout, the last 4 KiB of output. Not masked (the agent can read the same environment and files).
*Alternatives:* a system prompt section listing all hooks; nothing for the agent. Peter chose the hidden block.

### D9. Commit hooks through a runtime subcommand (author; building them now: Peter)
- At run start the runtime writes `/run/factory/git-hooks/` (tmpfs, regenerated every run) with `hooks.json` (the commands) and one script per configured type: `#!/bin/sh` + `exec /opt/factory/factory-agent git-hook <type> "$@"`. The runtime then renders `core.hooksPath=/run/factory/git-hooks` into the agent's `.git/config`; without commit hooks it stays `/opt/factory/hooks-empty`.
- `factory-agent git-hook <type> <args>` reads `hooks.json`, runs each command of that type as `/bin/sh -c '<command>' git-hook <args>` (so `$1` is Git's argument, e.g. the message file), in order, with its timeout and process-group kill. The first failure stops and exits non-zero; Git then shows the command's output to the agent. It runs inside the harness's domain because Git runs there.
- `git-hook` sets the hook variables (D5) for each command. The harness itself doesn't have them (the `sandbox` subcommand removes unknown `DF_*` variables), so the runtime writes their values into `hooks.json` and `git-hook` reads them from there. It overwrites variables of the same name, so neither the agent's environment nor the `DF_HOOK_PHASE` of a lifecycle hook that commits changes them.
- Landlock: read and execute on `/run/factory/git-hooks` (the rest of `/run/factory` stays hidden, like the CA copy that is readable only).
- Same pattern as `git-sign`: the logic (ordering, timeouts, process kills, output) is Rust in the runtime image and tested there, not generated shell. The scripts need `/bin/sh`, which lifecycle hooks need anyway.
*Alternatives:* lift `core.hooksPath` so `.git/hooks` works (the agent installs Git hooks itself in a `workspace-init` hook); keep Git hooks out of scope. Peter chose building the §7.1 commit hooks.

### D10. Permissions and audit (Peter)
Every board member edits hooks; agents can't. One audit entry `project.hooks.update` per save with old and new lists, switch and cap; secrets in commands are masked with `mask_text` in the audit values, and the tab says that commands must not contain secrets (review m6; commands reach the sandbox in plain text). Hooks are code that runs in every run, but they run with the harness's rights only (ADR-0082).
*Alternative:* `admin` only like Sidecars. Rejected by Peter.

### D11. Turn-based hooks (Peter)
Out of this change. Native harness hooks (harness settings, repository `.claude/settings.json`) stay. Built-in loop hooks: backlog (proposed at archive). The docs show how to move this repository's commit-message check to a project `commit-msg` hook.

### D12. Hooks in `Assign`, taken when `Assign` is built (author)
`Assign.workspace.lifecycle_hooks` and `git_hooks` carry the hooks that apply (D4), in order; `run_end_hooks_limit` the effective cap (D6). A change of the hooks during a run applies from the next run. A reconnect re-sends `Assign`, which the runtime drops (no hook runs twice).

```proto
message Workspace {
  // … existing fields …
  // Final field numbers are assigned when the change is implemented.
  repeated LifecycleHook lifecycle_hooks = <n1>;
  google.protobuf.Duration run_end_hooks_limit = <n2>;
}

message LifecycleHook {
  string name = 1;
  LifecycleHookPhase phase = 2;
  string command = 3;
  google.protobuf.Duration timeout = 4;
  HookFailurePolicy on_failure = 5;
}

enum LifecycleHookPhase {
  LIFECYCLE_HOOK_PHASE_UNSPECIFIED = 0;
  LIFECYCLE_HOOK_PHASE_WORKSPACE_INIT = 1;
  LIFECYCLE_HOOK_PHASE_RUN_START = 2;
  LIFECYCLE_HOOK_PHASE_RUN_END = 3;
}

enum HookFailurePolicy {
  HOOK_FAILURE_POLICY_UNSPECIFIED = 0; // treated as WARN
  HOOK_FAILURE_POLICY_WARN = 1;
  HOOK_FAILURE_POLICY_FAIL = 2;
}
```

Transcript (`transcript.proto`):

```proto
message Event {
  oneof kind {
    // … existing kinds …
    // Final field number is assigned when the change is implemented.
    HookRun hook_run = <n3>;
  }
}

// Item from transcript-items: the stored form carries the same message.
message Item {
  oneof kind {
    // … kinds of transcript-items …
    // Final field number is assigned when the change is implemented.
    HookRun hook_run = <n4>;
  }
}

message HookRun {
  string name = 1;
  // "workspace-init" | "run-start" | "run-end": a string, because the transcript package
  // doesn't import agent.v1 (LifecycleHookPhase).
  string phase = 2;
  HookOutcome outcome = 3;
  optional int32 exit_code = 4;  // set only for passed and failed
  google.protobuf.Duration duration = 5;
  string output = 6;
  // The hook's output was cut to its first and last 32 KiB. Not the same as Item.truncated,
  // which marks text cut at the item limit of transcript-items.
  bool output_truncated = 7;
}

enum HookOutcome {
  HOOK_OUTCOME_UNSPECIFIED = 0;
  HOOK_OUTCOME_PASSED = 1;
  HOOK_OUTCOME_FAILED = 2;
  HOOK_OUTCOME_TIMED_OUT = 3;
  HOOK_OUTCOME_CANCELLED = 4;
  HOOK_OUTCOME_SKIPPED = 5;
}
```

`<n4>` is the next free number of the `Item.kind` oneof (11 on `main` today; `Item.truncated = 20` is outside the oneof).

### D13. Data model (author)
- `project_lifecycle_hooks (id, project_id → projects ON DELETE CASCADE, phase, position, name, command, timeout_seconds, on_failure)`, unique `(project_id, name)` and `(project_id, phase, position)`.
- `project_commit_hooks (id, project_id → projects ON DELETE CASCADE, hook_type, position, command, timeout_seconds)`, unique `(project_id, hook_type, position)`.
- `projects.hooks_in_read_only_subtasks boolean NOT NULL DEFAULT false`, `projects.run_end_hooks_limit_seconds integer NOT NULL DEFAULT 60`.
- Saving the tab replaces both lists and the two columns in one transaction with the audit entry.

### D14. Run sequence with hooks

```mermaid
sequenceDiagram
    participant R as Runtime
    participant H as Hook (sandbox)
    participant A as Harness
    R->>R: write /run/factory/git-hooks
    R->>R: prepare workspace (clone or sync, core.hooksPath rendered)
    opt no marker
        R->>H: workspace-init hooks, in order (kill leftovers after each)
        R->>R: write marker if at least one ran and no fail hook failed
    end
    R->>H: run-start hooks, in order (kill leftovers after each)
    alt a fail hook failed, or cancel during a hook
        R->>R: finalize (push, WIP), RunReport FAILED or CANCELLED
    else
        R->>R: deliver skills, write harness files
        R->>A: start harness, first prompt (+ hidden block for failed warn hooks)
        A-->>R: turns, pushes
        R->>A: stop
        R->>H: run-end hooks, within the cap
        R->>R: finalize (push, WIP), RunReport
    end
```

The commit hook directory is written before prepare, so the first rendering of `.git/config` already points at it and commits made by lifecycle hooks run the commit hooks too.

## Risks / Trade-offs

- [A slow `workspace-init` delays the first run of every task] → per-hook timeout; hook time is visible in the transcript; sidecar data and caches on the task volume keep later runs fast.
- [A `fail` hook calling a script that only exists on newer branches fails old tasks] → `warn` is the default; the failure reason names the hook; DF-32's per-task `repo_config` later covers testing.
- [Hooks leave the workspace dirty (generated files) and the WIP snapshot carries them] → documented: hooks should write to ignored paths or caches; `.gitignore` applies to the snapshot.
- [Output can contain secrets of the project image or tools] → masked at the control plane before storing; the hidden block to the agent is not masked, the agent can read the same data.
- [Agent bypasses commit hooks with `--no-verify` or `git -c core.hooksPath=`] → feedback, not enforcement; CI and push checks enforce (§7.1).
- [Board members without `admin` can add code that runs in every run] → no privilege beyond the agent's; audited (ADR-0082).

## Migration Plan

Additive: two tables, two columns with defaults, `hook_run` added to the `kind` check of `transcript_items`, new proto fields. Without configured hooks a run behaves as before (empty hooks directory, no `HookRun`). Rollback: drop the tables and columns; older runtimes ignore the unknown fields.

## Open Questions

None. Both questions left after the review were decided by Peter on 2026-12-18: init hooks added later (D3) and instance-wide hooks (D1).
