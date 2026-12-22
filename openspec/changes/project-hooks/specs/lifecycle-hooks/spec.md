## ADDED Requirements

### Requirement: Lifecycle hooks per project
Board members SHALL configure an ordered list of lifecycle hooks per project, each with a phase (`workspace-init`, `run-start`, `run-end`), a name (1–64 characters `[a-z0-9-]`, unique in the project), a shell command (at most 16 KiB), a timeout (1 s to 60 min, default 5 min) and a failure policy (`fail` or `warn`, default `warn`). A `run-end` hook SHALL always have the policy `warn`. A phase SHALL hold at most 20 hooks.

#### Scenario: Inline snippet
- **WHEN** a board member adds the `run-start` hook `deps` with command `cargo fetch` to project `DF`
- **THEN** it is stored with timeout 5 min and policy `warn`

#### Scenario: Repository script
- **WHEN** a board member adds the `workspace-init` hook `setup` with command `./scripts/df-setup.sh` and policy `fail`
- **THEN** it is stored and runs that script from the workspace root

#### Scenario: Duplicate name
- **WHEN** a board member saves two hooks named `deps`
- **THEN** the form shows a validation error at the second one and nothing is saved

#### Scenario: run-end with fail
- **WHEN** a request saves a `run-end` hook with policy `fail`
- **THEN** it is rejected with a validation error naming the hook

### Requirement: Runs that get hooks
The project's lifecycle hooks SHALL apply to every run of a task with a writable workspace, to runs of a read-only subtask only when the project setting "Run hooks in read-only subtasks" is on (default off), and never to chat runs.

#### Scenario: Chat
- **WHEN** a run of `DF-12-CHAT` starts in a project with a `run-start` hook
- **THEN** no hook runs and the transcript has no `hook_run` item

#### Scenario: Read-only subtask with the switch off
- **WHEN** a read-only subtask of `DF-20` starts a run and the switch is off
- **THEN** no hook runs

#### Scenario: Read-only subtask with the switch on
- **WHEN** a read-only subtask of `DF-20` starts a run and the switch is on
- **THEN** its `workspace-init` and `run-start` hooks run and nothing they change is pushed

### Requirement: workspace-init until it succeeded once
After prepare, the runtime SHALL run the `workspace-init` hooks when the workspace has no init marker, and SHALL write the marker when at least one ran and none failed with policy `fail`. A fresh clone SHALL remove an existing marker first. The marker SHALL be on the task volume, out of the harness's and the hooks' reach.

#### Scenario: First run
- **WHEN** run 1 of `DF-1` clones the workspace and its `workspace-init` hook passes
- **THEN** the hook ran once and run 2 of `DF-1` doesn't run it

#### Scenario: Pod lost during init
- **WHEN** the pod of run 1 is lost while the `workspace-init` hook runs, and run 2 starts on the same volume
- **THEN** run 2 runs the `workspace-init` hook again

#### Scenario: After Reset workspace
- **WHEN** a board member resets the workspace of `DF-1` and run 3 starts
- **THEN** run 3 runs the `workspace-init` hooks

#### Scenario: Failed warn hook
- **WHEN** a `workspace-init` hook with policy `warn` fails in run 1
- **THEN** the marker is written and run 2 doesn't run `workspace-init`

#### Scenario: Agent removes the marker
- **WHEN** the agent tries to delete or create the marker
- **THEN** the attempt fails with `Permission denied`

#### Scenario: First init hook added later
- **WHEN** runs 1 and 2 of `DF-1` ran without `workspace-init` hooks, then a board member adds one, and run 3 starts
- **THEN** run 3 runs the new hook

### Requirement: run-start on every run
The runtime SHALL run the `run-start` hooks on every run after `workspace-init` and before the harness starts. A reconnect of the runtime within a run SHALL NOT run any hook again.

#### Scenario: Sidecar seeding
- **WHEN** the project has a sidecar `postgres` and the `run-start` hook `seed` runs `./scripts/seed.sh`
- **THEN** the hook runs after the sidecar's start probe passed and before the harness starts

#### Scenario: Reconnect
- **WHEN** the control plane restarts during run 2 and the runtime reconnects
- **THEN** no hook runs again and the run continues

### Requirement: Harness files written after the setup hooks
The runtime SHALL write the harness files and skills of `Assign` after the `run-start` hooks and right before the harness starts, so a hook can't change what the harness starts with.

#### Scenario: Hook changes harness settings
- **WHEN** a `run-start` hook overwrites the harness's settings file below `/data/home`
- **THEN** the harness starts with the settings from `Assign`

### Requirement: Cancel during setup hooks
When the run is cancelled while a `workspace-init` or `run-start` hook runs, the runtime SHALL kill the hook and its processes and record it `cancelled`, record the remaining hooks of both phases `skipped`, SHALL NOT write the init marker or start the harness, and SHALL finalize with outcome `CANCELLED`.

#### Scenario: Cancel during run-start
- **WHEN** the run of `DF-1` is cancelled for its budget while its `run-start` hook `deps` runs `sleep 600`
- **THEN** `deps` is killed and recorded `cancelled`, the harness doesn't start, the WIP snapshot is written and the run ends `CANCELLED`

#### Scenario: Cancel during workspace-init
- **WHEN** the run is cancelled while a `workspace-init` hook runs
- **THEN** no marker is written and the next run runs `workspace-init` again

### Requirement: run-end after the harness stopped
When finalize runs after the harness started (normal end, cancel, budget stop), the runtime SHALL run the `run-end` hooks after the harness stopped and before the push and the WIP snapshot, within one time cap for all of them together: the project's `run-end` cap (10 to 120 s, default 60 s), but at most half the instance's cancel grace. A hook running at the cap SHALL be killed and recorded as timed out; later ones SHALL be recorded as skipped.

#### Scenario: Cleanup in the snapshot
- **WHEN** a `run-end` hook deletes the untracked file `tmp/out.log` and the run ends
- **THEN** the WIP snapshot doesn't contain `tmp/out.log`

#### Scenario: Cancelled run
- **WHEN** a run is cancelled for its budget
- **THEN** the `run-end` hooks run before the push

#### Scenario: Cap reached
- **WHEN** the cap is 60 s, the first `run-end` hook runs for 70 s and a second follows
- **THEN** the first is killed at 60 s and recorded `timed_out`, the second is recorded `skipped`, and the push and WIP snapshot follow

#### Scenario: Short cancel grace
- **WHEN** the project's cap is 120 s and `runs.cancelGraceSeconds` is 60
- **THEN** the run's `run-end` cap is 30 s

#### Scenario: Harness never started
- **WHEN** a `run-start` hook with policy `fail` failed
- **THEN** no `run-end` hook runs

### Requirement: Hook sandbox
Each hook SHALL run as `/bin/sh -c <command>` in the workspace root, as the harness user, with exactly the harness's filesystem rules, runtime socket and environment plus the hook variables, and empty stdin. When a hook ends, every process it started SHALL be killed, also processes that left its process group.

#### Scenario: Runtime files out of reach
- **WHEN** a hook runs `cat /run/factory/tls/tls.key` or writes below `/data/runtime`
- **THEN** both fail with `Permission denied`

#### Scenario: Environment
- **WHEN** a `run-start` hook of run `r-7` of `DF-1` runs `env`
- **THEN** the output contains `DF_TASK_KEY=DF-1`, `DF_RUN_ID=r-7`, `DF_HOOK_PHASE=run-start`, `HTTPS_PROXY` and `HOME=/data/home`, and no `DF_CONTROL_PLANE_ADDR` or `DF_TLS_DIR`

#### Scenario: Egress through the gateway
- **WHEN** a hook fetches from a host outside the project's egress allowlist
- **THEN** the request is refused by the gateway and shows in the egress log like the agent's

#### Scenario: Background process
- **WHEN** a hook runs `sleep 600 &` and exits
- **THEN** the hook counts as ended and the `sleep` process is killed

#### Scenario: Detached process
- **WHEN** a hook runs `setsid sleep 600 &` and exits
- **THEN** the `sleep` process is killed before the next hook or the harness starts

### Requirement: Hook variables
Each hook SHALL get the environment variables `DF_PROJECT_KEY`, `DF_TASK_KEY`, `DF_TASK_TITLE`, `DF_RUN_ID`, `DF_BASE_BRANCH`, `DF_TASK_BRANCH` and `DF_HOOK_PHASE` (the hook's phase), with the values the run started with. A variable without a value SHALL be set and empty. The command SHALL reach the shell unchanged: values are never substituted into its text.

#### Scenario: Variables of a task run
- **WHEN** a `run-start` hook of `DF-1` "Fix login" on base `main` prints the variables
- **THEN** they are `DF_PROJECT_KEY=DF`, `DF_TASK_KEY=DF-1`, `DF_TASK_TITLE=Fix login`, `DF_BASE_BRANCH=main`, `DF_TASK_BRANCH=factory/task/DF-1` and `DF_HOOK_PHASE=run-start`

#### Scenario: Shell characters in a value
- **WHEN** the task title is `Fix $(touch /tmp/x); "login"` and a hook runs `printf '%s' "$DF_TASK_TITLE"`
- **THEN** the output is exactly the title and `/tmp/x` doesn't exist

#### Scenario: Read-only subtask without a task branch
- **WHEN** the switch for read-only subtasks is on and a `run-start` hook of a read-only subtask runs `set -u; echo "[$DF_TASK_BRANCH]"`
- **THEN** the output is `[]` and the hook passes

#### Scenario: Template syntax in a command
- **WHEN** a hook's command is `v=abc; echo "${#v} {{ task_key }}"`
- **THEN** the output is `3 {{ task_key }}`

### Requirement: Hooks run in order
The hooks of a phase SHALL run one after another in the configured order. A hook that fails or times out with policy `fail` SHALL skip the remaining hooks of its phase; with `warn` the next hook SHALL run.

#### Scenario: Warn continues
- **WHEN** `run-start` has `a` (`warn`, fails) and `b`
- **THEN** `b` runs after `a`

#### Scenario: Fail stops the phase
- **WHEN** `run-start` has `a` (`fail`, fails) and `b`
- **THEN** `b` is recorded `skipped`

### Requirement: Timeout of a hook
A hook that runs longer than its timeout SHALL be killed together with its processes and count as failed with outcome `timed_out`.

#### Scenario: Hanging hook
- **WHEN** a hook with timeout 10 s runs `sleep 60`
- **THEN** it is killed after 10 s and its `hook_run` item has outcome `timed_out`

### Requirement: Failed setup ends the run
When a hook with policy `fail` fails or times out at `workspace-init` or `run-start`, the runtime SHALL NOT start the harness and SHALL end the run `FAILED` with a detail naming the hook, its phase and its exit code or timeout. Finalize SHALL still push and snapshot. The run SHALL NOT be resumed automatically.

#### Scenario: Migration fails
- **WHEN** the `run-start` hook `migrate` (`fail`) exits with 3
- **THEN** the run ends `FAILED` with detail `lifecycle hook migrate (run-start) failed: exit 3`, the task is `failed` and no new run starts by itself

#### Scenario: Snapshot after a failed setup
- **WHEN** the `run-start` hook `gen` (`warn`) writes the untracked file `gen/out.txt` and the next hook `migrate` (`fail`) fails
- **THEN** the WIP snapshot of the run contains `gen/out.txt` and a `RunReport` with outcome `FAILED` is sent

### Requirement: Hook run recorded in the transcript
The runtime SHALL send one `HookRun` transcript event per hook with name, phase, outcome (`passed`, `failed`, `timed_out`, `cancelled`, `skipped`), exit code, duration and output (stdout and stderr), keeping the first and last 32 KiB of a longer output and marking it truncated. The control plane SHALL store it as one complete transcript item of kind `hook_run`, with secrets in the output masked.

#### Scenario: Passing hook
- **WHEN** the `run-start` hook `deps` prints `fetched 120 crates` and exits 0
- **THEN** the transcript has a `hook_run` item with outcome `passed`, exit code 0 and that output

#### Scenario: Token in the output
- **WHEN** a hook prints a GitHub token
- **THEN** the stored output contains the masked token, not the token

#### Scenario: Long output
- **WHEN** a hook prints 1 MiB
- **THEN** the stored output has the first and the last 32 KiB and is marked truncated

### Requirement: Hook runs in the task page
The transcript SHALL show each `hook_run` item as an activity row with phase, name, outcome and duration, and its output folded. The continuation summary and history search SHALL leave hook runs out.

#### Scenario: Activity row
- **WHEN** a board member opens the transcript of a run whose `run-start` hook `deps` passed in 12 s
- **THEN** an activity row shows `run-start`, `deps`, passed and 12 s, and the output opens on demand

### Requirement: Agent told about failed setup
Failed `warn` hooks of `workspace-init` and `run-start` SHALL be added to the run's first prompt as one hidden block with each hook's name, phase, exit code or timeout and the last 4 KiB of its output. Without such failures the prompt SHALL be unchanged.

#### Scenario: Failed warn hook
- **WHEN** the `run-start` hook `seed` (`warn`) exits with 1 and prints `relation "users" does not exist`
- **THEN** the first prompt of the run has a hidden block naming `seed`, `run-start`, exit 1 and that line

#### Scenario: All hooks passed
- **WHEN** every hook passed
- **THEN** the first prompt has no hook block
