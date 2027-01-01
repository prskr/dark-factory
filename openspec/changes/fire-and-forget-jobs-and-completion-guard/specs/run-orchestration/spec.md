# Spec Delta

## MODIFIED Requirements

### Requirement: Run end with undelivered prompts or a human status
If undelivered prompts exist at run end and the outcome is neither `failed` nor `rate_limited`, the task SHALL become `queued` instead of the mapped status; this also applies to a task a human marked done. For a run stopped by a human, only prompts queued after the stop count. Without undelivered prompts, a task a human marked done (`completed`) SHALL keep its status, whatever the outcome. A task whose status is still `cancelled` SHALL stay `cancelled`.

#### Scenario: Message arrived during finalize
- **WHEN** a message is queued while a run is finalizing and the run ends with `end_turn`
- **THEN** the task becomes `queued` and the next run starts with that message

#### Scenario: Marked done while idle
- **WHEN** a board member marks a task done while its run is `awaiting_input`
- **THEN** the run is cancelled, its sandbox deleted, and the task stays `completed`

#### Scenario: Completed with an undelivered message
- **WHEN** a human queues a message after the agent's `complete_task` succeeded and before the run has ended
- **THEN** the run ends `completed`, the PR is marked ready, and the task becomes `queued` so the next run addresses the message

#### Scenario: Stopped with an undelivered message
- **WHEN** a message queued before the stop is still undelivered when the stopped run's `RunReport` arrives
- **THEN** the task becomes `waiting` and no new run starts until another message is queued

#### Scenario: Reopened while the stopped run finalizes
- **WHEN** a task is cancelled, a board member queues a message before the stopped run's `RunReport` arrives, and the run then reports `RUN_OUTCOME_CANCELLED`
- **THEN** the task stays `queued` and the next run starts with that message once the stopped run has ended
