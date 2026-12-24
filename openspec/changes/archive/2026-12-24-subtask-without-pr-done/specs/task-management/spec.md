## MODIFIED Requirements

### Requirement: Task status vocabulary
A task SHALL have exactly one status: `awaiting_dependencies` (unsatisfied dependencies, never started), `queued` (pending work, no active run), `running` (a turn runs or is about to start), `waiting` (last turn ended, waits for a human; the run may be kept alive), `blocked` (no answer or approval within the idle deadline), `in_review` (`complete_task` called; the PR waits for review), `completed` (Done), `cancelled`, `rate_limited`, `limit_reached` or `failed`.

#### Scenario: Status is always one of the defined values
- **WHEN** any component writes a task status outside this set
- **THEN** the database rejects the write

#### Scenario: Message on a blocked task
- **WHEN** a message is queued on a task in status `blocked`
- **THEN** the task status becomes `queued`

#### Scenario: New task with an unsatisfied dependency
- **WHEN** a task is created with a dependency that is not satisfied
- **THEN** its status is `awaiting_dependencies`

#### Scenario: Subtask without a pull request completes
- **WHEN** subtask `DF-77` of `DF-76` (same project), with a writable workspace, no PR, not on an existing branch, no push of `factory/task/DF-77`, and no message for `DF-77` undelivered, ends a run `completed`
- **THEN** its status is `completed`, not `in_review`
