## MODIFIED Requirements

### Requirement: Read-only child completes once
When a run of a child that is a subtask without a pull request ends `completed` and the child becomes Done in the same transition, its parent SHALL receive one `task.child_ended` message saying it completed, with its completion summary and without a PR link, and no separate message for Done. A later, separate Done event SHALL send its message as for any child. The exclusions of "Completed runs on finished children" and "Final parents are not woken" SHALL apply unchanged.

#### Scenario: Read-only child done
- **WHEN** read-only child `DF-21` of `DF-19` ends a run `completed` with summary "Two findings, see PR #12"
- **THEN** `DF-19` receives exactly one `task.child_ended` message for it, containing the summary

#### Scenario: Writable child without a push done
- **WHEN** child `DF-77` of `DF-76`, with a writable workspace, no PR and no push, ends a run `completed` with summary "Looks good"
- **THEN** `DF-76` receives exactly one `task.child_ended` message for it, saying it completed and containing the summary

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
