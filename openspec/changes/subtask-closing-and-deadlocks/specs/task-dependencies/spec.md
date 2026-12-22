# Spec Delta

## MODIFIED Requirements

### Requirement: Dependencies given at creation
A task SHALL be creatable with a list of dependencies, each naming a target task and a kind, `completion` or `done`. Targets SHALL be existing tasks of the same project, each named at most once, and not ones that "Dependencies that can never be satisfied" refuses. Dependencies SHALL NOT change after creation. Invalid dependencies SHALL reject the creation with an error naming the offending entry, and no task SHALL be created.

#### Scenario: Two dependencies
- **WHEN** a task is created in project `DF` with dependencies `DF-20` (`completion`) and `DF-22` (`done`)
- **THEN** the task stores both dependencies with their kinds

#### Scenario: Target in another project
- **WHEN** a task in project `DF` is created with a dependency on `OPS-3`
- **THEN** the creation is rejected with an error naming `OPS-3` and no task exists

#### Scenario: Unknown target
- **WHEN** a task is created with a dependency on `DF-999`, which doesn't exist
- **THEN** the creation is rejected with an error naming `DF-999`

#### Scenario: Same target twice
- **WHEN** a task is created with dependencies `DF-20` (`completion`) and `DF-20` (`done`)
- **THEN** the creation is rejected with an error naming `DF-20`

### Requirement: When a dependency is satisfied
A `completion` dependency SHALL be satisfied once its target has completed at least once (the agent called `complete_task` and the run ended with outcome `completed`) or has been Done. A `done` dependency SHALL be satisfied once its target has been Done, however it became Done. A satisfied dependency SHALL stay satisfied, whatever the target does afterwards. A run that ends `completed` on a target that is already `cancelled` SHALL NOT count as a completion.

#### Scenario: Completion on a cancelled target
- **WHEN** `DF-20` is cancelled and its running run then ends with outcome `completed`
- **THEN** no dependency on `DF-20` is satisfied

#### Scenario: Completion satisfies completion
- **WHEN** `DF-20` ends a run with outcome `completed` and becomes `in_review`
- **THEN** a `completion` dependency on `DF-20` is satisfied and a `done` dependency on it is not

#### Scenario: Completed, then reopened
- **WHEN** `DF-20` completed once and a message reopened it, so it is `running` again
- **THEN** a `completion` dependency on `DF-20` is still satisfied

#### Scenario: Done satisfies both kinds
- **WHEN** a board member marks `DF-20` done before it ever completed
- **THEN** both a `completion` and a `done` dependency on `DF-20` are satisfied

#### Scenario: Failed target
- **WHEN** `DF-20` fails or is cancelled without having completed
- **THEN** no dependency on `DF-20` is satisfied

#### Scenario: PR closed without merge
- **WHEN** the PR of `DF-20` is closed without merge
- **THEN** a `done` dependency on `DF-20` stays unsatisfied

#### Scenario: Target closed with its parent
- **WHEN** `DF-20` is `in_review` without a PR and becomes Done because its parent was marked done
- **THEN** a `done` dependency on `DF-20` is satisfied

## ADDED Requirements

### Requirement: Dependencies that can never be satisfied
Creating a task SHALL be rejected if one of its unsatisfied dependencies targets a chat, the new task's parent, a task above that parent, or a task that waits for the parent or for a task above it. A dependency that is already satisfied SHALL be accepted on any task.

#### Scenario: Dependency on the parent
- **WHEN** the agent of `DF-20`, which never completed, creates a task with a `completion` dependency on `DF-20`
- **THEN** the creation is rejected with an error naming `DF-20` and no task exists

#### Scenario: Dependency on a task above the parent
- **WHEN** `DF-20` is a subtask of `DF-19`, and the agent of `DF-20` creates a task with a `done` dependency on `DF-19`, which was never Done
- **THEN** the creation is rejected with an error naming `DF-19`

#### Scenario: Dependency on a sibling that waits for the parent
- **WHEN** `DF-22` is `awaiting_dependencies` on `DF-20` (`completion`), and the agent of `DF-20` creates a task with a `completion` dependency on `DF-22`
- **THEN** the creation is rejected with an error naming `DF-22`

#### Scenario: Dependency on a chat
- **WHEN** a task is created with a `completion` dependency on `DF-12-CHAT`
- **THEN** the creation is rejected with an error naming `DF-12-CHAT`

#### Scenario: Parent completed before
- **WHEN** `DF-20` completed once, was reopened by a message, and its agent creates a task with a `completion` dependency on `DF-20`
- **THEN** the task is created and is `queued`

#### Scenario: Independent sibling
- **WHEN** `DF-21` and `DF-20` are subtasks of `DF-19`, `DF-21` waits for no other task, and the agent of `DF-20` creates a task with a `completion` dependency on `DF-21`
- **THEN** the task is created and is `awaiting_dependencies`

### Requirement: Waiting for another task
For "Dependencies that can never be satisfied", a task in `awaiting_dependencies` SHALL count as waiting for the targets of its unsatisfied dependencies, and every task for its subtasks that are not `in_review`, `completed`, `failed` or `cancelled`, because they hold back its Completion. A task SHALL also count as waiting for whatever those tasks wait for.

#### Scenario: Through a dependency chain
- **WHEN** `DF-23` awaits `DF-22`, `DF-22` awaits `DF-20`, and the agent of `DF-20` creates a task with a dependency on `DF-23`
- **THEN** the creation is rejected with an error naming `DF-23`

#### Scenario: Through an unfinished subtask
- **WHEN** `DF-21` is `running`, its subtask `DF-24` is `awaiting_dependencies` on `DF-20`, and the agent of `DF-20` creates a task with a `completion` dependency on `DF-21`
- **THEN** the creation is rejected with an error naming `DF-21`

#### Scenario: Finished subtask
- **WHEN** `DF-21` is `running`, its subtask `DF-24` once awaited `DF-20` and is `cancelled`, and the agent of `DF-20` creates a task with a `completion` dependency on `DF-21`
- **THEN** the task is created
