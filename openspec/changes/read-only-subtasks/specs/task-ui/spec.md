# Spec Delta

## ADDED Requirements

### Requirement: Read-only marker
The Overview tab of a task of kind `task` with a read-only workspace SHALL show a "Read-only subtask" marker next to its base task link. The marker SHALL NOT name a purpose such as a review. The new-task composer SHALL NOT offer a read-only option.

#### Scenario: Read-only subtask
- **WHEN** a board member opens read-only subtask `DF-21` with base task `DF-20`
- **THEN** the Overview shows the "Read-only subtask" marker and `DF-20` as the base task link

#### Scenario: Writable task
- **WHEN** a board member opens writable task `DF-22` with base task `DF-20`
- **THEN** the Overview shows `DF-20` as the base task link without a read-only marker

#### Scenario: Composer
- **WHEN** a board member opens the options menu of the new-task composer
- **THEN** it offers no read-only option
