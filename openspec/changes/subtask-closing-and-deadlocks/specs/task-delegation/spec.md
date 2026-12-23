# Spec Delta

## MODIFIED Requirements

### Requirement: Messages from a parent to its children
The agent of a task SHALL be able to queue a message on any of its own children, and on no other task. Such a message SHALL be authored by that agent and SHALL have the same effects as a board member's message on the child: delivery between turns, status change, and reopening of an `in_review`, Done or `cancelled` child. A child on the agent's own branch gets it only after the agent's turn (`run-orchestration`, "Subtasks on the parent's branch wait for the parent's turn").

#### Scenario: Relay to the implementer
- **WHEN** the agent of `DF-19` sends "address the review findings on PR #12" to its child `DF-20`, which is `in_review`
- **THEN** the message is queued on `DF-20` with the agent of `DF-19` as author and `DF-20` becomes `queued`

#### Scenario: Not a child
- **WHEN** the agent of `DF-20` sends a message to its sibling `DF-21`
- **THEN** the message is refused and nothing is queued
