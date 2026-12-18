## ADDED Requirements

### Requirement: Context usage of a run
The control plane SHALL store the latest `ContextUsage` (`used`, `size`) of a run on the run, replacing the previous value, and publish a task change (`TaskChanged`, not `RunChanged`) only when the stored value changed. A message with `size` 0 SHALL be ignored. The value SHALL stay after the run ends. A run without a message SHALL have no value, and a continuation run SHALL start without one.

#### Scenario: Latest value wins
- **WHEN** run R reports 100000 / 200000 and later 142000 / 200000
- **THEN** R's stored context usage is 142000 / 200000

#### Scenario: Window changes
- **WHEN** run R reports 50000 / 1000000 and, after the first result, 52000 / 200000
- **THEN** R's stored context usage is 52000 / 200000

#### Scenario: Unchanged value
- **WHEN** run R reports the value it already has
- **THEN** no notification is published

#### Scenario: Changed value
- **WHEN** run R of task T reports a new value
- **THEN** `TaskChanged` for T is published and no `RunChanged` is published

#### Scenario: Zero window
- **WHEN** run R reports `used` 100 and `size` 0
- **THEN** R's stored value is unchanged

#### Scenario: Kept after the run ends
- **WHEN** run R ends with a stored context usage of 142000 / 200000
- **THEN** the value is still stored on R

#### Scenario: New run after a continuation
- **WHEN** a follow-up message starts run 2 of a task whose run 1 had a context usage
- **THEN** run 2 has no value until its harness reports one, and run 1 keeps its own
