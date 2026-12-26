# task-delegation Specification

## Purpose
Defines who a task reports to and how work flows back up the delegation chain: the parent and creator of a task, the parent's wake-up whenever a child ends, and messages from a parent to its children.

## Requirements

### Requirement: Creator and parent
Every task SHALL record its creator as a principal: a human, or the agent of the task that created it. A task created by an agent SHALL have that task as its parent; a task created by a board member SHALL have no parent. The parent SHALL NOT change after creation.

#### Scenario: Created by an agent
- **WHEN** the agent of `DF-20` creates a task
- **THEN** the new task's creator is the agent of `DF-20` and its parent is `DF-20`

#### Scenario: Created by a board member
- **WHEN** a board member creates a task in the UI
- **THEN** the task's creator is that board member and it has no parent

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

### Requirement: Completed runs on finished children
A run that ends `completed` on a child that is already Done or `cancelled` SHALL NOT wake its parent.

#### Scenario: Run completes on a cancelled child
- **WHEN** child `DF-21` was cancelled and its run then ends with outcome `completed`
- **THEN** its parent receives no further message

#### Scenario: Run completes on a done child
- **WHEN** child `DF-21` is Done and a later run of it ends with outcome `completed`
- **THEN** its parent receives no message for it

### Requirement: Final parents are not woken
No child-ended message SHALL be queued on a parent that is Done (`completed`), `cancelled` or `failed`.

#### Scenario: Parent already done
- **WHEN** child `DF-21` completes after its parent `DF-20` was marked done
- **THEN** no message is queued on `DF-20` and it stays `completed`

### Requirement: Content of the child-ended message
The child-ended message SHALL contain the child's key and title, how it ended (completed, done, failed or cancelled), its completion summary or failure reason when one exists, its PR link when one exists, and the keys of tasks that are still `awaiting_dependencies` on the child. Text from the child SHALL be marked as coming from the child's agent.

#### Scenario: Failed child with waiting dependents
- **WHEN** child `DF-20` fails and `DF-21` still awaits its Completion
- **THEN** the parent's message names `DF-20`, says it failed with its failure reason and lists `DF-21` as still waiting on it

#### Scenario: Completed child with a PR
- **WHEN** child `DF-21` completes with summary "Review done, two findings" and has PR #12
- **THEN** the parent's message contains the summary and the link to PR #12

### Requirement: Messages from a parent to its children
The agent of a task SHALL be able to queue a message on any of its own children, and on no other task. Such a message SHALL be authored by that agent and SHALL have the same effects as a board member's message on the child: delivery between turns, status change, and reopening of an `in_review`, Done or `cancelled` child. A child on the agent's own branch gets it only after the agent's turn (`run-orchestration`, "Subtasks on the parent's branch wait for the parent's turn").

#### Scenario: Relay to the implementer
- **WHEN** the agent of `DF-19` sends "address the review findings on PR #12" to its child `DF-20`, which is `in_review`
- **THEN** the message is queued on `DF-20` with the agent of `DF-19` as author and `DF-20` becomes `queued`

#### Scenario: Not a child
- **WHEN** the agent of `DF-20` sends a message to its sibling `DF-21`
- **THEN** the message is refused and nothing is queued

### Requirement: Delegated task with a linked issue
A task created by an agent with an `issue` SHALL have that issue as its linked issue, with the same effects as an issue number entered in the web UI: the child SHALL be able to use `comment_on_issue`, and forge events of that issue SHALL route to it under the rules and filters of `forge-webhooks` (routing to non-final linked tasks, mention of the bot account, the project's `webhook_wake` setting). Linking SHALL NOT add a filter or bypass one. The link SHALL NOT change after creation.

#### Scenario: Child can comment
- **WHEN** the agent of `DF-20` creates `DF-21` with `issue: 7`
- **THEN** `DF-21` has issue #7 linked and its `comment_on_issue` posts on #7

#### Scenario: Mention wakes the child
- **WHEN** a member mentions the bot on #7, the project's `webhook_wake` is `members` or `anyone`, and `DF-21` is a non-final task linked to #7
- **THEN** `DF-21` is woken

#### Scenario: Outsider with members policy
- **WHEN** a user without write access mentions the bot on #7 and the project's `webhook_wake` is `members`
- **THEN** `DF-21` is not woken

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
