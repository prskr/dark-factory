# Spec Delta

## ADDED Requirements

### Requirement: Stall counter
The control plane SHALL count each stall (`task-delegation`, "Stalled child") in the counter `df.agent.stalls`, also when the parent is not told of it. The counter SHALL carry `project` and `persona` as defined in "Run attribution attributes", and `model`, the model of the run's persona, bounded as in "Bounded attributes from untrusted input".

#### Scenario: Stall counted
- **WHEN** a task of persona `implementer`, which uses model `claude-sonnet-5-5`, stalls in project `DF`
- **THEN** `df.agent.stalls{project="DF",persona="implementer",model="claude-sonnet-5-5"}` increases by one

#### Scenario: Stall that the parent is not told of
- **WHEN** a task stalls for the third time in a row, or while its parent is Done
- **THEN** `df.agent.stalls` increases by one

#### Scenario: Turn end without a stall
- **WHEN** the turn of a task ends while its blocking question is pending
- **THEN** `df.agent.stalls` does not change
