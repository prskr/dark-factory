## ADDED Requirements

### Requirement: Available commands message
The runtime SHALL be able to send an `AgentMessage` with an `AvailableCommands` body (a list of `name`, `description`, `input_hint`). It SHALL use the same sequence numbering, outbox persistence and replay as every other agent message. A control plane that does not know the body SHALL keep its place in the sequence and ignore it. The control plane SHALL store the list for the persona and the project of the run (`chats`: "Commands per persona and project").

#### Scenario: List survives a reconnect
- **WHEN** the runtime sends `AvailableCommands` while the stream is down and reconnects later
- **THEN** the message is replayed from the outbox, acknowledged once, and stored once

#### Scenario: Older control plane
- **WHEN** a runtime sends `AvailableCommands` to a control plane built before the message existed
- **THEN** the control plane acknowledges the sequence number and the following messages are persisted without a gap
