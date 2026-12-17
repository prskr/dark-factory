## ADDED Requirements

### Requirement: Context usage message
The runtime SHALL send an `AgentMessage` with a `ContextUsage` body (`used`, `size`, in tokens) when the harness reports the fill of its context window. It SHALL NOT be a transcript event.

#### Scenario: Message sent
- **WHEN** the harness reports 142000 of 200000
- **THEN** the runtime sends one `ContextUsage` with `used` 142000 and `size` 200000

### Requirement: Context usage rate
The runtime SHALL send at most one `ContextUsage` every 5 seconds, SHALL send the latest value at the end of a turn before that turn's `RuntimeTiming`, and SHALL NOT repeat a value equal to the last one sent.

#### Scenario: Many updates in one turn
- **WHEN** the harness reports 40 context updates within 8 seconds of a turn
- **THEN** the runtime sends at most 2 `ContextUsage` messages in that time, and the last one of the turn carries the harness's latest value

#### Scenario: Unchanged value
- **WHEN** the harness reports the same `used` and `size` twice in a row
- **THEN** the runtime sends one `ContextUsage`

### Requirement: Context usage delivery
`ContextUsage` SHALL use the same sequence numbering, outbox persistence and replay as every other agent message. A control plane that does not know the body SHALL keep its place in the sequence and ignore it.

#### Scenario: Survives a reconnect
- **WHEN** the runtime sends a `ContextUsage` while the stream is down and reconnects later
- **THEN** the message is replayed from the outbox and acknowledged once

#### Scenario: Older control plane
- **WHEN** a runtime sends `ContextUsage` to a control plane built before the message existed
- **THEN** the control plane acknowledges the sequence number and the following messages are persisted without a gap
