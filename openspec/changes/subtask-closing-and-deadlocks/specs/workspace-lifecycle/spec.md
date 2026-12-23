# Spec Delta

## MODIFIED Requirements

### Requirement: Other Git failures are not retried
Any Git failure other than a connection error, HTTP 503 or the 403 `df: unknown source` SHALL NOT be retried, in particular rejections reported by the proxy (`remote rejected`, other 403s) and 502 (the forge rejected the proxy's credential). A later push of the same commits, after the turn or before a tool call (`factory-mcp-server`), is not a retry.

#### Scenario: Credential rejected upstream
- **WHEN** a push gets 502 because the forge rejected the proxy's credential
- **THEN** the runtime doesn't retry and sends one `PushReport` with status `FAILED`

#### Scenario: Rejected push is not retried
- **WHEN** the push after a turn is rejected with `df:ref-not-allowed`
- **THEN** the runtime reports it once and doesn't push again before the next turn
