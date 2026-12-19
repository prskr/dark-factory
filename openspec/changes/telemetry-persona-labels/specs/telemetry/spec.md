# Spec Delta

## MODIFIED Requirements

### Requirement: Best-effort run metrics
The control plane SHALL record run metrics from agent messages at most once per message: only after the transaction that persists the message commits, and never for a message dropped as already persisted. Recording is best-effort: observations not yet recorded when a control plane process stops are lost and SHALL NOT be requested again from the runtime. All run metric instruments SHALL carry `project` (the project key from the database) and `persona` (the persona handle from the database).

#### Scenario: Replayed batch
- **WHEN** a runtime reconnects and replays a `TurnEnded` event that was already persisted
- **THEN** `df.agent.turns` is not incremented again

#### Scenario: Failed transaction
- **WHEN** persisting a batch containing a `RunReport` fails and the transaction rolls back
- **THEN** `df.runs.ended` is unchanged until the batch is persisted on a later attempt

#### Scenario: Control plane stops after commit
- **WHEN** a control plane process stops after committing a batch with a `RuntimeTiming` but before recording it
- **THEN** the sequence stays acknowledged, the runtime does not resend the message and the sample is missing from `df.agent.runtime.duration`

### Requirement: Run and turn instruments
The control plane SHALL record:

| Instrument | Type | Attributes | Source |
|------------|------|------------|--------|
| `df.runs.ended` | counter | `project`, `persona`, `outcome` | `RunReport` |
| `df.run.duration` | histogram (s) | `project`, `persona`, `outcome` | run start to `RunReport` |
| `df.agent.turns` | counter | `project`, `persona`, `stop_reason` | `TurnEnded` |
| `df.agent.tokens` | counter | `project`, `persona`, `model`, `token_type` | stored gateway usage records |

`token_type` is one of `input`, `output`, `cache_read`, `cache_write`. `persona` is the persona handle (the short, unique, lowercase name), not the display name or the UUID.

#### Scenario: Token usage
- **WHEN** a gateway usage record `{model: "claude-sonnet-5-5", input: 100, output: 20}` for a run of persona `reviewer` in project `DF` is stored
- **THEN** `df.agent.tokens` increases by 100 for `token_type=input` and by 20 for `token_type=output` with `model=claude-sonnet-5-5`, `project=DF`, `persona=reviewer`

#### Scenario: Duplicate record
- **WHEN** a usage record with an already stored request ID arrives again
- **THEN** `df.agent.tokens` does not change

#### Scenario: Run ended with persona
- **WHEN** a run of persona `implementer` in project `DF` ends with outcome `completed`
- **THEN** `df.runs.ended{project="DF",persona="implementer",outcome="completed"}` increases by one

### Requirement: Tool, push and runtime instruments
The control plane SHALL record:

| Instrument | Type | Attributes | Source |
|------------|------|------------|--------|
| `df.agent.tool_calls` | counter | `project`, `persona`, `kind`, `origin`, `status` | each terminal status update of a tool call |
| `df.agent.pushes` | counter | `project`, `persona`, `target`, `status` | `PushReport` |
| `df.agent.runtime.duration` | histogram (s) | `project`, `persona`, `operation`, `result` | `RuntimeTiming` |

A terminal status is `completed` or `failed`.

#### Scenario: Tool call counted once
- **WHEN** a tool call reports `in_progress` and then `completed`
- **THEN** `df.agent.tool_calls{status="completed"}` increases by one and nothing is recorded for `in_progress`

### Requirement: Connection instruments
The control plane SHALL record `df.agent.connections` (up-down counter of open agent channel streams; attributes `project`, `persona`) and `df.agent.reconnects` (counter of `Hello` messages for a run that already had a stream; attributes `project`, `persona`).

#### Scenario: Reconnect
- **WHEN** a runtime's stream drops and it reconnects for the same run
- **THEN** `df.agent.reconnects` increases by one and `df.agent.connections` returns to its previous value
