# Spec Delta

## ADDED Requirements

### Requirement: Run attribution attributes
Every run-scoped instrument of the control plane SHALL carry `project` (the project key) and `persona` (the persona handle, not the display name or the persona id), both read from the database. Run-scoped are the instruments of "Run and turn instruments", "Tool, push and runtime instruments" and "Connection instruments", plus `df.agent.runtime.rejected` and `df.transcript.dropped_events`. Gateway and minion instruments SHALL NOT carry `persona`.

#### Scenario: Run ended with persona
- **WHEN** a run of persona `implementer` in project `DF` ends with outcome `completed`
- **THEN** `df.runs.ended{project="DF",persona="implementer",outcome="completed"}` increases by one

#### Scenario: Reconnect with persona
- **WHEN** a runtime of a run of persona `reviewer` in project `DF` reconnects
- **THEN** `df.agent.reconnects{project="DF",persona="reviewer"}` increases by one and `df.agent.connections{project="DF",persona="reviewer"}` returns to its previous value

#### Scenario: Renamed handle
- **WHEN** an operator changes the handle of persona `reviewer` to `critic` and a new run of that persona ends
- **THEN** the new sample carries `persona="critic"` and earlier samples keep `persona="reviewer"`

### Requirement: Token attribution
`df.agent.tokens` SHALL carry `project` and `persona` as defined in "Run attribution attributes". The control plane SHALL resolve them from the run of a usage record when it stores the record; the gateway SHALL NOT send them. If the run no longer exists when the attributes are resolved, the tokens SHALL NOT be recorded.

#### Scenario: Token usage with persona
- **WHEN** a gateway usage record `{model: "claude-sonnet-5-5", input: 100}` for a run of persona `reviewer` in project `DF` is stored
- **THEN** `df.agent.tokens{project="DF",persona="reviewer",model="claude-sonnet-5-5",token_type="input"}` increases by 100

#### Scenario: Run deleted before resolution
- **WHEN** a usage record is stored and its run is deleted before the control plane resolves project and persona
- **THEN** `df.agent.tokens` does not change and the control plane logs that the tokens were not counted

## MODIFIED Requirements

### Requirement: Best-effort run metrics
The control plane SHALL record run metrics from agent messages at most once per message: only after the transaction that persists the message commits, and never for a message dropped as already persisted. Recording is best-effort: observations not yet recorded when a control plane process stops are lost and SHALL NOT be requested again from the runtime. The attributes every run metric carries are defined in "Run attribution attributes".

#### Scenario: Replayed batch
- **WHEN** a runtime reconnects and replays a `TurnEnded` event that was already persisted
- **THEN** `df.agent.turns` is not incremented again

#### Scenario: Failed transaction
- **WHEN** persisting a batch containing a `RunReport` fails and the transaction rolls back
- **THEN** `df.runs.ended` is unchanged until the batch is persisted on a later attempt

#### Scenario: Control plane stops after commit
- **WHEN** a control plane process stops after committing a batch with a `RuntimeTiming` but before recording it
- **THEN** the sequence stays acknowledged, the runtime does not resend the message and the sample is missing from `df.agent.runtime.duration`
