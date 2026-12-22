## ADDED Requirements

### Requirement: Commit hooks per project
Board members SHALL configure commit hook commands per project for the hook types `pre-commit`, `prepare-commit-msg` and `commit-msg`: an ordered list of at most 10 commands per type, each a shell command (at most 16 KiB) with a timeout (1 s to 10 min, default 60 s). Commit hooks SHALL apply to the same runs as lifecycle hooks.

#### Scenario: Commit message check
- **WHEN** a board member adds the `commit-msg` command `cargo xtask check-commit-msg "$1"` to project `DF`
- **THEN** it is stored with timeout 60 s

#### Scenario: Chat
- **WHEN** a run of `DF-12-CHAT` starts in a project with commit hooks
- **THEN** the agent's `core.hooksPath` is the empty hooks directory

### Requirement: Commit hooks run for the agent's commits
When a run has commit hooks, the agent's `core.hooksPath` SHALL point at a hook directory the runtime generates for the run, outside the workspace and not writable by the harness. Without commit hooks it SHALL stay the empty hooks directory. The runtime's own Git commands SHALL never run them.

#### Scenario: Agent commits
- **WHEN** the project has the `pre-commit` command `cargo fmt --check` and the agent runs `git commit` with badly formatted code
- **THEN** the commit fails and the agent sees the output of `cargo fmt --check`

#### Scenario: Agent edits the hook directory
- **WHEN** the agent tries to write a file into the generated hook directory
- **THEN** the write fails with `Permission denied`

#### Scenario: Runtime push
- **WHEN** the runtime pushes the task branch or writes the WIP snapshot
- **THEN** no commit hook command runs

#### Scenario: Commit by a lifecycle hook
- **WHEN** a `workspace-init` hook runs `git commit` in a project with a `pre-commit` command
- **THEN** the `pre-commit` command runs

### Requirement: Variables of commit hooks
Each commit hook command SHALL get the same variables as a lifecycle hook (`lifecycle-hooks`, "Hook variables"), with `DF_HOOK_PHASE` holding the Git hook type. The values SHALL be those of the run, also when the calling environment sets variables of the same name.

#### Scenario: Task trailer
- **WHEN** the `prepare-commit-msg` command `git interpret-trailers --in-place --trailer "Task: $DF_TASK_KEY" "$1"` is configured and the agent of `DF-42` commits
- **THEN** the commit message ends with the trailer `Task: DF-42`

#### Scenario: Agent sets the variable itself
- **WHEN** the agent of `DF-42` runs `DF_TASK_KEY=DF-1 git commit` with the same command configured
- **THEN** the trailer is `Task: DF-42`

#### Scenario: Commit inside a lifecycle hook
- **WHEN** a `run-start` hook commits and the `pre-commit` command prints `$DF_HOOK_PHASE`
- **THEN** it prints `pre-commit`

### Requirement: Commit hook commands in order
The commands of a hook type SHALL run in the configured order in the workspace root, with Git's hook arguments as `$1`, `$2`, …. The first command that fails or exceeds its timeout SHALL end the Git hook with a non-zero exit and its output; the remaining commands SHALL NOT run. A command exceeding its timeout SHALL be killed with its processes.

#### Scenario: Message file argument
- **WHEN** the `commit-msg` command `grep -q '^Type: ' "$1"` runs for a message without a `Type:` line
- **THEN** the commit fails

#### Scenario: First failure stops
- **WHEN** `pre-commit` has `false` and then `touch ran`
- **THEN** the commit fails and `ran` doesn't exist

#### Scenario: Timeout
- **WHEN** a `pre-commit` command with timeout 5 s runs `sleep 60`
- **THEN** the commit fails after about 5 s with a message naming the timeout
