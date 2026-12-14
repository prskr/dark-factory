# Spec Delta

## MODIFIED Requirements

### Requirement: Messages from a parent to its children
The agent of a task SHALL be able to queue a message on any of its own children, delegated tasks in other projects included, and on no other task. Such a message SHALL be authored by that agent and SHALL have the same effects as a board member's message on the child: delivery between turns, status change, and reopening of an `in_review`, Done or `cancelled` child.

#### Scenario: Relay to the implementer
- **WHEN** the agent of `DF-19` sends "address the review findings on PR #12" to its child `DF-20`, which is `in_review`
- **THEN** the message is queued on `DF-20` with the agent of `DF-19` as author and `DF-20` becomes `queued`

#### Scenario: Not a child
- **WHEN** the agent of `DF-20` sends a message to its sibling `DF-21`
- **THEN** the message is refused and nothing is queued

#### Scenario: Delegated task in another project
- **WHEN** the agent of `HOME-12` sends "the API path changed to /v2" to its delegated task `WEB-7`, which is Done
- **THEN** the message is queued on `WEB-7` with the agent of `HOME-12` as author and `WEB-7` is reopened

#### Scenario: Task of a linked project that is not a child
- **WHEN** the agent of `HOME-12` sends a message to `WEB-3`, a task of the linked project `WEB` that is not its child
- **THEN** the message is refused and nothing is queued

## ADDED Requirements

### Requirement: Delegated task wakes its parent across projects
A delegated task SHALL wake its parent and escalate questions to it under the same rules as a subtask: "Parent wakes when a child ends", "Content of the child-ended message" and the parent's question routing apply whatever project the parent belongs to.

#### Scenario: Delegated task completes
- **WHEN** delegated task `WEB-7` of `HOME-12` ends a run with outcome `completed` and has PR #3 in the `WEB` repository
- **THEN** a `task.child_ended` message naming `WEB-7` and linking PR #3 is queued on `HOME-12`

#### Scenario: Question to the home task
- **WHEN** the agent of `WEB-7` asks a question without naming a human
- **THEN** the question is addressed to the agent of `HOME-12`

## RENAMED Requirements

- FROM: `### Requirement: Delegated task with a linked issue`
- TO: `### Requirement: Agent-created task with a linked issue`
