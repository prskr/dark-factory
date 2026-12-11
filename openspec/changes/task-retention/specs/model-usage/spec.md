# Spec Delta

## MODIFIED Requirements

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
