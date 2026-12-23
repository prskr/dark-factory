# Spec Delta

## MODIFIED Requirements

### Requirement: Runtime timings
The runtime SHALL send an `AgentMessage` with a `RuntimeTiming` body (`operation`, `duration_ms`, `ok`) after each of these operations finishes: workspace prepare, harness start (process spawn until the ACP session is ready), turn (prompt sent until the prompt response or cancel), push after a turn or before a tool call, and finalize.

#### Scenario: Timing per turn
- **WHEN** a run executes two turns
- **THEN** the runtime sends two `RuntimeTiming` messages with operation `turn`

#### Scenario: Push before a tool call
- **WHEN** the push before a `create_subtask_on_my_branch` call finishes
- **THEN** the runtime sends a `RuntimeTiming` with operation `push`, as after a turn
