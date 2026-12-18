## ADDED Requirements

### Requirement: Context usage message
The runtime SHALL send an `AgentMessage` with a `ContextUsage` body (`used`, `size`, in tokens) when the harness reports the fill of its context window. It SHALL NOT be a transcript event.

#### Scenario: Message sent
- **WHEN** the harness reports 142000 of 200000
- **THEN** the runtime sends one `ContextUsage` with `used` 142000 and `size` 200000

### Requirement: Context usage rate
The runtime SHALL send at most one `ContextUsage` every 5 seconds, except the latest value at the end of a turn, which it SHALL send before that turn's `RuntimeTiming` at once. It SHALL send a value held back by the limit when the interval is over (without a further update), and SHALL NOT repeat a value equal to the last one sent. Updates between turns SHALL follow the 5 second limit.

#### Scenario: Held value sent later
- **WHEN** the harness reports a value 2 seconds after the runtime sent one and reports nothing more
- **THEN** the runtime sends the held value 3 seconds later

#### Scenario: Turn end order
- **WHEN** a turn ends while a reported value is still held back
- **THEN** the runtime sends that `ContextUsage` before the `RuntimeTiming` of the turn

#### Scenario: Update between turns
- **WHEN** the harness reports a value after a compaction while no turn is running
- **THEN** the runtime sends it at once, or when 5 seconds have passed since the previous `ContextUsage`

#### Scenario: Many updates in one turn
- **WHEN** the harness reports 40 context updates within the first 8 seconds of a turn that is still running
- **THEN** the runtime sends at most 2 `ContextUsage` messages in those 8 seconds, and the last one of the turn, sent at its end, carries the harness's latest value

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
