## ADDED Requirements

### Requirement: Persona reasoning effort and session mode
A persona MAY have a reasoning effort and a session mode: each empty, or a word of ASCII letters, digits, `_`, `.` and `-` starting with a letter and at most 64 characters. The persona form SHALL offer both as optional text fields and SHALL NOT check them against the model or the harness; a run of the persona SHALL get them as start values of the categories `thought_level` and `mode`.

#### Scenario: Saved
- **WHEN** a board member saves persona `ada` with reasoning effort `high` and session mode `plan`
- **THEN** the persona is stored with both and the form shows them on the next edit

#### Scenario: Claude Code mode
- **WHEN** a board member saves persona `ada` with session mode `acceptEdits`
- **THEN** the persona is stored with `acceptEdits`

#### Scenario: Empty
- **WHEN** a board member leaves both fields empty
- **THEN** the persona is stored without a reasoning effort and without a session mode

#### Scenario: Invalid shape
- **WHEN** a board member enters `High!` as the reasoning effort
- **THEN** the form rejects it at the field and nothing is stored

#### Scenario: Not checked against the model
- **WHEN** a board member saves persona `ada` with reasoning effort `xhigh` and a model whose harness offers only `low`, `medium` and `high`
- **THEN** the persona is stored; a run does not send the value and reports `harness.session_option_ignored` instead
