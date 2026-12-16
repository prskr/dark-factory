# Spec Delta

## ADDED Requirements

### Requirement: Read-only marker
The Overview of a task of kind `task` with a read-only workspace SHALL show a neutral chip "Read-only" in its Now section, right-aligned on the row of the "Now" label. The marker SHALL NOT name a purpose such as a review. The Overview SHALL leave out the Branch row of a task without a branch. The new-task composer SHALL NOT offer a read-only option.

#### Scenario: Read-only subtask
- **WHEN** a board member opens read-only subtask `DF-21` with base task `DF-20`
- **THEN** the Now section shows the "Read-only" chip on the row of the "Now" label, the properties show `DF-20` as the base task link and no Branch row

#### Scenario: Writable task
- **WHEN** a board member opens writable task `DF-22` with base task `DF-20`
- **THEN** the Overview shows `DF-20` as the base task link and its Branch row, without a "Read-only" chip

#### Scenario: Composer
- **WHEN** a board member opens the options menu of the new-task composer
- **THEN** it offers no read-only option
