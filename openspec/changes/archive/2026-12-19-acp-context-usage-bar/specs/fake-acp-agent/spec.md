## ADDED Requirements

### Requirement: Usage update step
A script SHALL be able to send an ACP `usage_update` with a given `used` and `size` at any point of a turn.

#### Scenario: Usage update step
- **WHEN** a step is `usage_update: { used: 142000, size: 200000 }`
- **THEN** the agent sends `usage_update` with those values to the client
