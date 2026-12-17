## MODIFIED Requirements

### Requirement: No usage from the runtime
The control plane SHALL take token usage only from gateway records; turn ends carry no usage. The fill of the harness's context window (`ContextUsage`, see `run-orchestration`) is a display value, not usage: it SHALL NOT be added to, or compared with, the usage of a run.

#### Scenario: Harness reports usage over ACP
- **WHEN** the harness reports usage for a turn
- **THEN** the runtime does not forward it as usage and the run's usage only contains gateway records

#### Scenario: Context fill is not usage
- **WHEN** the harness reports a context fill of 142000 tokens while the gateway recorded 300000 input tokens for the run
- **THEN** the run's usage still shows the gateway's tokens only
