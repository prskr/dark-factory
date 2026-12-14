# Spec Delta

## MODIFIED Requirements

### Requirement: Single tool-less model call
A minion job SHALL make one provider-neutral `Complete` call with the fixed system prompt of its job kind as instructions, one input text and the output token limit of its job kind, and SHALL use only the returned output text. Only "Text over the limit gets one retry" allows a second call. The control plane SHALL NOT build provider-specific requests or headers.

#### Scenario: Title job
- **WHEN** a `task-title` job runs
- **THEN** the control plane sends one `Complete` request with the `task-title` instructions, the framed description as input and a ceiling of 2048 output tokens, and the title is taken from the returned text

### Requirement: Output is sanitized plain text
`task-title` output SHALL be sanitized with the title rules of `df-core` (80 characters). `persona-description` and `skill-description` output SHALL be sanitized with the same rules and cut at a boundary to 500 and 1024 characters: the last sentence end in the second half of the limit, else the last word followed by `…` inside the limit. `continuation-summary` output SHALL be cut to 64 KiB, control characters other than line feed and tab removed. Empty output SHALL fail the job.

#### Scenario: Title with Markdown and line breaks
- **WHEN** the model answers `"Title: **Fix login**\n\nand logout"`
- **THEN** the stored title is `**Fix login** and logout` with no line breaks and the `Title:` prefix and quotes removed

#### Scenario: Empty answer
- **WHEN** the model answers only whitespace
- **THEN** the job fails and the title stays unchanged

#### Scenario: Skill description over several lines
- **WHEN** the model answers a `skill-description` job with two paragraphs of 1500 characters together
- **THEN** the result is one line of at most 1024 characters, cut at a sentence end or a word

#### Scenario: Persona description with a sentence end that fits
- **WHEN** the answer to a `persona-description` job is still over 500 characters after the retry and its last sentence end that fits lies between character 250 and 500
- **THEN** the stored description ends at that sentence end

#### Scenario: Persona description without a sentence end that fits
- **WHEN** the answer is over 500 characters after the retry and has no sentence end between character 250 and 500, for example only `e.g. ` early on
- **THEN** the stored description ends at a whole word followed by `…` and has at most 500 characters

## ADDED Requirements

### Requirement: Text over the limit gets one retry
When the answer of a `persona-description` or `skill-description` job is longer than the limit of its kind after flattening, the control plane SHALL send one more `Complete` call with the first input, the previous answer, its exact character count and a target of 90 % of the limit. The retry SHALL use what is left of the job deadline and SHALL be skipped when less than 10 seconds are left. When the retry fails or answers empty, the first answer SHALL be used. There SHALL be no further retry.

#### Scenario: Retry shortens the text
- **WHEN** the first answer has 639 characters and the limit is 500
- **THEN** the second call states "639 characters" and a target of 450 characters, and its answer is stored

#### Scenario: Retry is still too long
- **WHEN** the second answer is also over the limit
- **THEN** no third call is made and the second answer is cut at a boundary

#### Scenario: No time left
- **WHEN** the first call used all but 5 seconds of the deadline
- **THEN** no retry is made and the first answer is cut at a boundary
