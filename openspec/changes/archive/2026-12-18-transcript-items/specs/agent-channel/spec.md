## MODIFIED Requirements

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
