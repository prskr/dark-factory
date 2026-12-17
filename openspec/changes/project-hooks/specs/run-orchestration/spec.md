## ADDED Requirements

### Requirement: Hooks in Assign
`Assign.workspace` SHALL carry the project's lifecycle hooks (`lifecycle_hooks = <n1>`, in order, with phase, name, command, timeout and failure policy), the commit hook commands (`git_hooks`, in order) and the `run-end` time cap (`run_end_hooks_limit = <n2>`: the project's cap, at most half of `runs.cancelGraceSeconds`), as configured when `Assign` is built. Runs that get no hooks (`lifecycle-hooks`, "Runs that get hooks") SHALL get both lists empty.

#### Scenario: Task run
- **WHEN** run 1 of `DF-1` connects and project `DF` has the `run-start` hook `deps` and the `commit-msg` command `cargo xtask check-commit-msg "$1"`
- **THEN** `Assign.workspace.lifecycle_hooks` holds `deps` and `Assign.workspace.git_hooks` holds the `commit-msg` command

#### Scenario: Chat run
- **WHEN** a run of `DF-12-CHAT` connects in the same project
- **THEN** both lists in `Assign.workspace` are empty

#### Scenario: Reconnect
- **WHEN** the runtime of run 1 reconnects after a control plane restart and the hooks were changed meanwhile
- **THEN** the run keeps the hooks it started with
