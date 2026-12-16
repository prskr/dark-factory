# Spec Delta

## ADDED Requirements

### Requirement: No automatic pull request actions for a read-only subtask
The control plane SHALL NOT take any automatic pull request action for a task with a read-only workspace: no draft PR on a push report, no ready update, no completion summary comment and no back to draft on reopen, neither on a PR of its own nor on its base task's PR. Comments the agent posts itself with `comment_on_pull_request` on the base task's PR are not affected.

#### Scenario: Read-only subtask completed
- **WHEN** a run of read-only subtask `DF-21` (base task `DF-20` with draft PR #12) ends `completed` with summary "Two findings"
- **THEN** PR #12 stays a draft, gets no summary comment from the control plane, and no other PR exists for `DF-21`

#### Scenario: Push report
- **WHEN** a push report of a run of read-only subtask `DF-21` arrives
- **THEN** no PR is opened

#### Scenario: Reopened by a message
- **WHEN** read-only subtask `DF-21` is Done, PR #12 of its base task `DF-20` is ready for review, and its parent sends "please look again"
- **THEN** `DF-21` becomes `queued` and PR #12 stays ready for review

#### Scenario: Agent comments itself
- **WHEN** the agent of `DF-21` calls `comment_on_pull_request` with body "Two findings" and its run then ends `completed`
- **THEN** PR #12 has exactly one comment from this run: "Two findings"
