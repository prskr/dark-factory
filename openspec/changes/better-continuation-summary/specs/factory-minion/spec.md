## MODIFIED Requirements

### Requirement: Continuation summary job
The minion SHALL offer a `continuation-summary` job that takes the task title, description, folded transcript entries and an optional previous summary, and returns a Markdown summary with the sections, in order: "Requests and intent", "Key concepts", "Files and code", "Errors and fixes", "User messages", "Open tasks", "Current work", "Next step". An output without the headings "Requests and intent", "User messages" and "Next step" SHALL fail the job with outcome `rejected_output`.

#### Scenario: Structured summary
- **WHEN** a caller runs the `continuation-summary` job for a task with two earlier runs
- **THEN** it receives a Markdown text with the eight section headings in order

#### Scenario: Unstructured answer
- **WHEN** the model answers with a paragraph without section headings
- **THEN** the job fails with outcome `rejected_output` and the caller receives an error

## ADDED Requirements

### Requirement: Update of a previous summary
With a previous summary, the `continuation-summary` job SHALL put it into the delimited data block together with the entries and use a prompt that asks to update it with the entries in the same sections. The previous summary SHALL NOT be cut to fit the input cap; the oldest entries SHALL be dropped first.

#### Scenario: Update of an earlier summary
- **WHEN** the job runs with a previous summary and the entries of one new run
- **THEN** the request's data block contains both, the update prompt is used, and the answer has the eight section headings in order

#### Scenario: Large input
- **WHEN** the previous summary is 30 KiB and the new entries are 400 KiB
- **THEN** the request contains the whole previous summary and the newest entries that fit the 256 KiB input cap

### Requirement: Continuation summary job retries
A `minion.continuation_summary` outbox job SHALL be retried and given up on the same statuses as the other background minion jobs, and SHALL be given up 1 h after it was enqueued.

#### Scenario: Provider down for longer
- **WHEN** the provider answers `503` to every attempt of a `minion.continuation_summary` job for more than 1 h
- **THEN** the job is given up and the stored summary of the task is unchanged
