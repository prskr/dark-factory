# Spec Delta

## ADDED Requirements

### Requirement: Read-only subtasks hold no branch
A task with a read-only workspace SHALL have no task branch and no WIP branch, and SHALL NOT hold a branch for the "One open task per branch" rule. No branch named after its key SHALL be created on the forge.

#### Scenario: Branches after two runs
- **WHEN** read-only subtask `DF-21` (base task `DF-20`) has run twice and is Done
- **THEN** neither `factory/task/DF-21` nor `factory/wip/DF-21` exists on the forge

#### Scenario: Base task's branch stays free
- **WHEN** read-only subtask `DF-21` is based on `DF-13`, which holds `renovate/serde-1.x`, `DF-13` is cancelled, and a task is created on `renovate/serde-1.x`
- **THEN** the new task is created; `DF-21` doesn't hold the branch
