# agent-channel Specification

## Purpose

The control plane end of the agent protocol v1 (`contract/proto/darkfactory/agent/v1/agent.proto`): who may connect, how a connection is bound to a run, and the delivery guarantees in both directions (ADR-0006, ADR-0027).

## Requirements

### Requirement: Mutual TLS on a dedicated port
The agent port SHALL accept only TLS connections presenting a client certificate issued by the instance's private CA. It SHALL be separate from the UI port.

#### Scenario: No client certificate
- **WHEN** a client connects without a certificate
- **THEN** the TLS handshake fails

#### Scenario: Certificate from another CA
- **WHEN** a client presents a certificate from a different CA
- **THEN** the TLS handshake fails

### Requirement: Identity bound to the sandbox pod
The control plane SHALL extract the URI SAN `spiffe://dark-factory/ns/<ns>/pod/<name>/<uid>` and the peer IP, and SHALL accept the stream only if they resolve to an active run: the pod exists, its UID matches, it belongs to a Sandbox created by this instance, and the peer IP equals the pod IP.

#### Scenario: Stolen key used elsewhere
- **WHEN** a valid certificate is presented from an IP that isn't the pod's IP
- **THEN** the stream is rejected with `UNAUTHENTICATED`

#### Scenario: Pod of a finished run
- **WHEN** a pod whose run is terminal connects
- **THEN** the stream is rejected with `UNAUTHENTICATED`

### Requirement: Handshake
The first agent message SHALL be `Hello`; the control plane SHALL answer `HelloAck` with the bound run id, the last persisted sequence number and its capabilities, followed by `Assign`, `HarnessCredentials`, every undelivered prompt of the task and `Cancel` if one was requested. A different `previous_run_id` in `Hello` SHALL NOT change the binding.

#### Scenario: First connect
- **WHEN** the runtime of run R connects for the first time
- **THEN** it receives `HelloAck { run_id: R, last_persisted_seq: 0 }`, then `Assign`, `HarnessCredentials` and the assignment prompt

#### Scenario: Message before Hello
- **WHEN** the first message on a stream isn't `Hello`
- **THEN** the stream is closed with `FAILED_PRECONDITION`

### Requirement: Reliable agent-to-control-plane delivery
The control plane SHALL acknowledge cumulatively only after persisting, SHALL drop messages whose sequence number it already received on the stream or persisted, and SHALL close the stream on a sequence gap. A transcript chunk SHALL count as persisted only once the stored draft of its item contains it. A message other than a chunk SHALL be applied only after every earlier chunk of the run is persisted. A chunk dropped by rule (ended run, text cap) SHALL count as persisted.

#### Scenario: Replay after reconnect
- **WHEN** the runtime reconnects and replays seq 5–9 while 5–7 were already persisted
- **THEN** 5–7 are dropped, 8–9 are persisted once and the ack is 9

#### Scenario: Gap
- **WHEN** a stream delivers seq 12 after seq 10
- **THEN** the stream is closed with `DATA_LOSS` and nothing after 10 is persisted

#### Scenario: Chunks not yet in the draft
- **WHEN** chunks seq 20–25 of one message arrived and the stored draft contains the text up to seq 22
- **THEN** the ack is at most 22, and a reconnect replays 23–25 into the same message item

#### Scenario: Next batch after held chunks
- **WHEN** chunks seq 20–25 are held for the draft and the same stream then delivers seq 26
- **THEN** the stream stays open and seq 26 is applied

#### Scenario: Tool call request after chunks
- **WHEN** chunks seq 20–25 are held for the draft, a factory tool call request with seq 26 arrives, and the stream then breaks before the ack reaches the runtime
- **THEN** after the replay the tool call has run once and chunks 20–25 are in the message once

### Requirement: Idempotent commands after reconnect
Commands to the runtime SHALL be derived from the database, so a reconnect to any replica produces the same `Assign` and the same pending prompts, tool results and credential grants.

#### Scenario: Reconnect to another replica
- **WHEN** replica A restarts and the runtime reconnects to replica B
- **THEN** B sends the same `Assign` and re-sends prompts not yet confirmed as delivered

### Requirement: Message size limit
The agent port SHALL accept messages up to 16 MiB and reject larger ones with `RESOURCE_EXHAUSTED`.

#### Scenario: Oversized message
- **WHEN** a 20 MiB message arrives
- **THEN** the stream fails with `RESOURCE_EXHAUSTED`

### Requirement: Runtime timings
The runtime SHALL send an `AgentMessage` with a `RuntimeTiming` body (`operation`, `duration_ms`, `ok`) after each of these operations finishes: workspace prepare, harness start (process spawn until the ACP session is ready), turn (prompt sent until the prompt response or cancel), push after a turn, and finalize.

#### Scenario: Timing per turn
- **WHEN** a run executes two turns
- **THEN** the runtime sends two `RuntimeTiming` messages with operation `turn`

### Requirement: Runtime timing delivery
`RuntimeTiming` messages SHALL use the same sequence numbering, outbox persistence and replay as every other agent message. A control plane that does not know the body SHALL keep its place in the sequence and ignore it.

#### Scenario: Timing survives a reconnect
- **WHEN** the runtime sends a `RuntimeTiming` for a turn while the stream is down and reconnects later
- **THEN** the message is replayed from the outbox and acknowledged once

#### Scenario: Older control plane
- **WHEN** a runtime sends `RuntimeTiming` to a control plane built before the message existed
- **THEN** the control plane acknowledges the sequence number and the following messages are persisted without a gap

### Requirement: Unknown persona model
If the persona of a run selects a model provider that no longer exists, or a model its provider does not list, when the run's `Assign` is first built, the run SHALL end `FAILED` with a reason naming the model, and the stream SHALL be closed with `FAILED_PRECONDITION`.

#### Scenario: Model removed from its provider
- **WHEN** the persona of run R selects `glm-5.3`, its provider no longer lists it, and R's runtime connects for the first time
- **THEN** R ends `FAILED` with a reason naming `glm-5.3`, the stream is closed with `FAILED_PRECONDITION` and no harness starts

### Requirement: Context usage message
The runtime SHALL send an `AgentMessage` with a `ContextUsage` body (`used`, `size`, in tokens) when the harness reports its context usage. It SHALL NOT be a transcript event.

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
