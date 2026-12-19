## ADDED Requirements

### Requirement: Context usage of the harness
The runtime SHALL translate the harness's ACP `usage_update` (`used`, `size`) into the agent message `ContextUsage`. It SHALL ignore the update's cost. A harness that sends no `usage_update` SHALL NOT cause an error or a notice.

#### Scenario: Usage update forwarded
- **WHEN** the harness sends `usage_update` with `used` 142000 and `size` 200000
- **THEN** the runtime sends `ContextUsage { used: 142000, size: 200000 }` (subject to the rate limit of `agent-channel`)

#### Scenario: Harness without usage updates
- **WHEN** a run's harness never sends `usage_update`
- **THEN** the run proceeds normally and the runtime sends no `ContextUsage`

#### Scenario: Cost is not forwarded
- **WHEN** the harness sends `usage_update` with a `cost`
- **THEN** the forwarded message carries no cost and the run's usage still comes only from gateway records
