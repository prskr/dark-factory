# Spec Delta

## MODIFIED Requirements

### Requirement: Parent wakes when a child ends
When a child completes (its run ends with outcome `completed`), becomes Done, fails or is cancelled, the control plane SHALL queue one message on its parent in the same transaction, authored by the system principal with reason `task.child_ended`. Each event SHALL produce its own message; a completion and Done in the same transition (a read-only subtask) count as one event. A child waiting for a human (`waiting`, `blocked`, `limit_reached`) or for time (`rate_limited`) SHALL NOT wake its parent.

#### Scenario: Child completes
- **WHEN** child `DF-21` of `DF-20` ends a run with outcome `completed` while `DF-20` is `in_review`
- **THEN** a message with reason `task.child_ended` is queued on `DF-20` and `DF-20` becomes `queued`

#### Scenario: Completion, then merge
- **WHEN** child `DF-21` completes and later its PR is merged
- **THEN** its parent receives two messages, one for the Completion and one for Done

#### Scenario: Child fails
- **WHEN** child `DF-21` ends a run with outcome `failed`
- **THEN** its parent receives a `task.child_ended` message saying it failed and why

#### Scenario: Child cancelled
- **WHEN** a board member cancels child `DF-21`
- **THEN** its parent receives a `task.child_ended` message saying it was cancelled

#### Scenario: Child waits for a human
- **WHEN** child `DF-21` ends a turn without calling `complete_task` and becomes `waiting`
- **THEN** its parent receives no message

## ADDED Requirements

### Requirement: Read-only child completes once
When a run of a child with a read-only workspace ends `completed` and the child becomes Done in the same transition, its parent SHALL receive one `task.child_ended` message saying it completed, with its completion summary and without a PR link, and no separate message for Done. A later, separate Done event SHALL send its message as for any child. The exclusions of "Completed runs on finished children" and "Final parents are not woken" SHALL apply unchanged.

#### Scenario: Read-only child done
- **WHEN** read-only child `DF-21` of `DF-19` ends a run `completed` with summary "Two findings, see PR #12"
- **THEN** `DF-19` receives exactly one `task.child_ended` message for it, containing the summary

#### Scenario: Look again
- **WHEN** the agent of `DF-19` sends "please look again" to Done `DF-21`, and the new run of `DF-21` ends `completed`
- **THEN** `DF-21` is `queued` after the message, and `DF-19` receives a second `task.child_ended` message after the new run

#### Scenario: Marked Done later
- **WHEN** a run of read-only child `DF-21` ends `end_turn`, and a board member then marks `DF-21` Done
- **THEN** `DF-19` receives one `task.child_ended` message saying `DF-21` is done

#### Scenario: Parent already Done
- **WHEN** `DF-19` is Done and a run of its read-only child `DF-21` ends `completed`
- **THEN** no message is queued on `DF-19` and it stays `completed`

#### Scenario: Child cancelled before its run ended
- **WHEN** a board member cancels `DF-21` and its stopped run then ends `completed`
- **THEN** `DF-19` receives no completion message for that run
