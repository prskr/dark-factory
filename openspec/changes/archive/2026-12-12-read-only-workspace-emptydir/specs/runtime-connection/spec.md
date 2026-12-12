# Spec Delta

## MODIFIED Requirements

### Requirement: Idempotent command handling
The runtime SHALL ignore duplicate `Assign`, `Prompt` (same prompt id) and `ToolCallResult` messages, and SHALL re-send pending tool-call requests with the same ids after reconnecting. A tool call whose 30-minute wait for a result has ended SHALL NOT be re-sent.

#### Scenario: Prompt re-sent after reconnect
- **WHEN** the control plane re-sends a prompt the runtime already holds
- **THEN** it is delivered to the harness once

#### Scenario: Timed-out tool call
- **WHEN** a tool call got no result within 30 minutes and the stream reconnects afterwards
- **THEN** the call is not re-sent
