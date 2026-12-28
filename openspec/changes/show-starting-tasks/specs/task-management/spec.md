# Spec Delta

## ADDED Requirements

### Requirement: Lifetime of the status line
The status line that a task's agent reported SHALL be cleared when a run of the task starts, and when a run ends with outcome `failed`, `sandbox_lost`, `connect_timeout` or `provisioning_failed`. Every other run end SHALL keep it.

#### Scenario: Next run starts
- **WHEN** `DF-9` is `waiting` with the status line "tests pass", and a message starts its next run
- **THEN** its status line is empty until the agent reports a new one

#### Scenario: Run fails
- **WHEN** the agent of `DF-8` reported "Running the tests" and the run then ends `sandbox_lost`
- **THEN** its status line is empty

#### Scenario: Work is complete
- **WHEN** the agent of `DF-9` reported "tests pass" and its run ends `completed`
- **THEN** its status line is still "tests pass"
