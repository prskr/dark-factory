## ADDED Requirements

### Requirement: Script ID in call records
When a `tools/call` carries the header `Df-Script-Id` with a UUID, the gateway SHALL put that script ID into the call's record. Any other value SHALL be ignored. The header SHALL NOT be sent to the upstream.

#### Scenario: Call from a script
- **WHEN** a `tools/call` carries `Df-Script-Id: 0193f0c8-7d1e-7000-8000-000000000001`
- **THEN** the record carries that script ID and the upstream request has no `Df-Script-Id` header

#### Scenario: Invalid script header
- **WHEN** a `tools/call` carries `Df-Script-Id: x`
- **THEN** the call is forwarded and its record has no script ID
