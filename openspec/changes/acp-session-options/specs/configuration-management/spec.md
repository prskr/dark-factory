## ADDED Requirements

### Requirement: Persona reasoning effort
A persona MAY have a reasoning effort: empty, or a lowercase word of `[a-z0-9_-]` starting with a letter and at most 32 characters. The persona form SHALL offer it as an optional text field, SHALL NOT check it against the model, and a run of the persona SHALL get it as the session option `effort`.

#### Scenario: Saved
- **WHEN** a board member saves persona `ada` with reasoning effort `high`
- **THEN** the persona is stored with `high` and the form shows it on the next edit

#### Scenario: Empty
- **WHEN** a board member leaves the effort field empty
- **THEN** the persona is stored without a reasoning effort

#### Scenario: Invalid shape
- **WHEN** a board member enters `High!` as the reasoning effort
- **THEN** the form rejects it at the field and nothing is stored

#### Scenario: Not checked against the model
- **WHEN** a board member saves persona `ada` with reasoning effort `xhigh` and a model whose harness offers only `low`, `medium` and `high`
- **THEN** the persona is stored; a run reports `harness.session_option_ignored` instead
