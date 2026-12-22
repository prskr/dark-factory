# Spec Delta

## ADDED Requirements

### Requirement: Push state after every turn
After the push step of every turn in a writable workspace, and before the next turn starts, the runtime SHALL tell the control plane whether every commit of the task branch is on the remote. It SHALL do so also when there was nothing to push, when the push failed, and when nothing is pushed because the workspace is diverged. A read-only workspace SHALL send nothing.

#### Scenario: Pushed
- **WHEN** a turn ends with 2 new commits and the push succeeds
- **THEN** the runtime reports the branch as pushed, after the `PushReport`

#### Scenario: Nothing to push
- **WHEN** a turn ends without a new commit and the last push succeeded
- **THEN** no `PushReport` is sent and the runtime reports the branch as pushed

#### Scenario: Failed push
- **WHEN** the push after a turn is rejected or fails for another reason
- **THEN** the runtime reports the branch as not pushed

#### Scenario: Diverged workspace
- **WHEN** the workspace was found diverged when the run prepared it, and a turn ends
- **THEN** no `PushReport` for the task branch is sent and the runtime reports the branch as not pushed

#### Scenario: Prompt already queued
- **WHEN** a prompt is queued when the turn ends, so that the run never waits for input
- **THEN** the push state is reported before the next turn starts
