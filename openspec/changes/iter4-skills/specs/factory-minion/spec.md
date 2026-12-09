# Spec Delta

## ADDED Requirements

### Requirement: Skill description job
The minion SHALL offer a `skill-description` job that takes the body of a skill and returns one line saying what the skill is for and when to load it. It SHALL run only on request from the skill page, never as a background job.

#### Scenario: Description of a skill
- **WHEN** a caller runs the `skill-description` job for a body that explains how to write release notes from merged pull requests
- **THEN** it receives one line of at most 1024 characters, and no outbox job is enqueued

## MODIFIED Requirements

### Requirement: Output is sanitized plain text
`task-title` output SHALL be sanitized with the title rules of `df-core` (80 characters). `persona-description` output SHALL be sanitized with the same rules and cut to 500 characters. `skill-description` output SHALL be sanitized with the same rules and cut to 1024 characters. `continuation-summary` output SHALL have control characters other than line feed and tab removed and be cut to 64 KiB. An output that is empty after sanitizing SHALL fail the job.

#### Scenario: Title with Markdown and line breaks
- **WHEN** the model answers `"Title: **Fix login**\n\nand logout"`
- **THEN** the stored title is `**Fix login** and logout` with no line breaks and the `Title:` prefix and quotes removed

#### Scenario: Empty answer
- **WHEN** the model answers only whitespace
- **THEN** the job fails and the title stays unchanged

#### Scenario: Skill description over several lines
- **WHEN** the model answers a `skill-description` job with two paragraphs of 1500 characters together
- **THEN** the result is one line of at most 1024 characters

### Requirement: Bounded input and output
Each job kind SHALL cut its input and send an output token ceiling with room for reasoning: `task-title` 8 KiB input and 2048 output tokens, `persona-description` 32 KiB and 4096, `skill-description` 32 KiB and 4096, `continuation-summary` 256 KiB and 32768. The gateway SHALL lower a ceiling to the model's max output tokens where set. Inputs SHALL be cut on a character boundary; transcript input SHALL drop the oldest entries first.

#### Scenario: Long description
- **WHEN** a task description is 20 KiB long
- **THEN** the `task-title` request contains only its first 8 KiB

#### Scenario: Reasoning model
- **WHEN** the minion model reasons by default and uses 900 tokens for reasoning before a 10-token title
- **THEN** the call returns the title, and the task gets it

#### Scenario: Model with a lower output limit
- **WHEN** the minion model has max output tokens 1024 in its provider settings and a `task-title` job runs
- **THEN** the upstream request asks for at most 1024 output tokens

#### Scenario: Long skill body
- **WHEN** a skill body is 200 KiB long
- **THEN** the `skill-description` request contains only its first 32 KiB

### Requirement: Failures never block
A failed minion call (no gateway pod, deadline exceeded, an error status of `Complete`, empty or rejected output) SHALL leave the target unchanged, SHALL NOT fail the action that started it, SHALL be logged at `warn` without the input or output text, and SHALL be counted in `df.minion.jobs` with its job kind and outcome. Deadlines SHALL be 60 s for `task-title`, 90 s for `persona-description` and `skill-description`, and 300 s for `continuation-summary`.

#### Scenario: Provider down
- **WHEN** the minion's provider answers 503 to a `task-title` request
- **THEN** the task keeps its placeholder title, the task creation succeeded, and `df.minion.jobs{job="task-title",outcome="failed"}` increases by one
