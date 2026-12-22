## ADDED Requirements

### Requirement: Hooks tab
The project settings page SHALL have a tab "Hooks" (`tab=hooks`) for every board member with the lifecycle hooks grouped by phase, the commit hook commands grouped by type, the switch "Run hooks in read-only subtasks" (default off) and the `run-end` time cap in seconds (10–120, default 60). The tab SHALL have its own save button, which replaces all four together; a validation error SHALL save nothing.

#### Scenario: Open the tab
- **WHEN** a board member without `admin` opens `/projects/DF?tab=hooks`
- **THEN** the Hooks tab opens and can be edited

#### Scenario: Reorder hooks
- **WHEN** a board member moves the `run-start` hook `seed` above `deps` and saves
- **THEN** the next run runs `seed` before `deps`

#### Scenario: Cap out of range
- **WHEN** a board member saves a `run-end` time cap of 300
- **THEN** the form shows a validation error at the cap and nothing is saved

#### Scenario: run-end has no policy choice
- **WHEN** a board member adds a `run-end` hook
- **THEN** the form shows the policy `warn` without a choice

### Requirement: Hook variables in the Hooks tab
The Hooks tab SHALL list the variables a hook command can use (`lifecycle-hooks`, "Hook variables"), each with a short description, for lifecycle hooks and commit hooks.

#### Scenario: Look up a variable
- **WHEN** a board member opens the Hooks tab of `DF`
- **THEN** the tab lists every hook variable, for example `DF_TASK_KEY`, with its description

### Requirement: Hook changes audited
Saving the Hooks tab SHALL write one audit entry `project.hooks.update` with the old and new lifecycle hooks, commit hooks, switch and cap, with secrets in commands masked. The tab SHALL say that commands must not contain secrets. Agents SHALL have no tool that changes hooks.

#### Scenario: Audit entry
- **WHEN** a board member adds the `run-start` hook `deps` to `DF`
- **THEN** an audit entry `project.hooks.update` names the board member and lists `deps` in the new value only

#### Scenario: Token pasted into a command
- **WHEN** a board member saves a command containing a GitHub token
- **THEN** the audit entry shows the token masked

#### Scenario: Change during a run
- **WHEN** a board member changes the hooks of `DF` while run 2 of `DF-1` is running
- **THEN** run 2 keeps the hooks it started with and run 3 gets the new ones
