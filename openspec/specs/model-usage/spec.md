# model-usage Specification

## Purpose
Token usage of model requests as measured by the gateway: one record per request, stored by the control plane and aggregated per run and model. It is the only source of usage data (ADR-0050).

## Requirements

### Requirement: Usage records
The control plane SHALL store each usage record reported by a gateway with request ID, caller, time, model, wire API, upstream status, input, output, cache-read and cache-write tokens, and whether usage is known. A record with a request ID that is already stored SHALL be ignored. A record for a deleted task SHALL be ignored and logged.

#### Scenario: Retried report
- **WHEN** a gateway reports the same batch twice after a timeout
- **THEN** each request is stored once

#### Scenario: Run that already ended
- **WHEN** a record arrives for a run that ended a minute ago
- **THEN** it is stored for that run

#### Scenario: Retried report after a deletion
- **WHEN** a gateway retries a batch for a run of `DF-1` after `DF-1` was deleted and purged
- **THEN** nothing is stored and the usage of `DF-1` is unchanged

### Requirement: Usage per run and model
The usage of a run SHALL be the sum of its known records per model, plus the number of requests with unknown usage. Minion records SHALL NOT count towards any run. For a task whose records were purged after its deletion, the usage of its runs and its minion usage SHALL be the totals stored before the records were removed, with the same values as before the purge.

#### Scenario: Two models in one run
- **WHEN** run R has two records for `claude-sonnet-5-5` with 100 and 50 input tokens and one for `claude-haiku-5-5` with 10
- **THEN** R's usage shows 150 input tokens for `claude-sonnet-5-5` and 10 for `claude-haiku-5-5`

#### Scenario: Unknown usage
- **WHEN** run R has one record with unknown usage
- **THEN** R's usage shows one request with unknown usage and no tokens for it

#### Scenario: Minion record of the same task
- **WHEN** task `DF-7` has run R and one minion record of job `task-title`
- **THEN** R's usage does not contain the minion record

#### Scenario: Usage of a deleted task
- **WHEN** run R of `DF-1` used 150 input tokens of `claude-sonnet-5-5`, a minion job of `DF-1` used 20, and `DF-1` is deleted and purged
- **THEN** R's usage still shows 150 input tokens for `claude-sonnet-5-5` and the minion usage of `DF-1` still shows 20

### Requirement: No usage from the runtime
The control plane SHALL take token usage only from gateway records; turn ends carry no usage. The context usage of the harness (`ContextUsage`, see `run-orchestration`) is a display value, not usage: it SHALL NOT be added to, or compared with, the usage of a run.

#### Scenario: Harness reports usage over ACP
- **WHEN** the harness reports usage for a turn
- **THEN** the runtime does not forward it as usage and the run's usage only contains gateway records

#### Scenario: Context usage is not token usage
- **WHEN** the harness reports a context usage of 142000 tokens while the gateway recorded 300000 input tokens for the run
- **THEN** the run's usage still shows the gateway's tokens only

### Requirement: Usage record caller
The caller of a usage record SHALL be either a run, or the minion with its job kind and the project, task and persona the job belongs to (each optional). A minion record whose project, task or persona no longer exists SHALL be stored without that reference.

#### Scenario: Minion record for a persona
- **WHEN** a record of job `persona-description` for persona "Reviewer" arrives
- **THEN** it is stored with caller minion, job `persona-description`, persona "Reviewer" and no run, project or task

### Requirement: Minion usage per task
The usage section of a task SHALL show one card titled "Factory minion" after the run cards, in the style of a run card, with the summed tokens per model of the task's minion records (model, then `in`, `out` and `cache`) and the number of minion requests with unknown usage. Without minion records the card SHALL NOT be shown; with minion records it SHALL be shown also when the task has no runs.

#### Scenario: Generated title
- **WHEN** task `DF-7` has one minion record of 300 input and 12 output tokens for `claude-haiku-5-5`
- **THEN** the task's usage section shows the card "Factory minion" after the run cards with `claude-haiku-5-5`, 300 input and 12 output tokens
