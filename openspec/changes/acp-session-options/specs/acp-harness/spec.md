## ADDED Requirements

### Requirement: Session config options applied at setup
After the ACP session is set up and before the first prompt, the runtime SHALL send `session/set_config_option` for each entry of `Assign.harness.acp.config_options`, in order, for a new and for a loaded session. An entry that fails SHALL NOT stop the later entries and SHALL NOT fail the run.

#### Scenario: Configured effort
- **WHEN** run 1 of an `opencode` persona with reasoning effort `high` starts
- **THEN** `session/set_config_option` with `effort` `high` is sent after the `session/new` response and before the first `session/prompt`

#### Scenario: Resumed session
- **WHEN** run 2 resumes the harness session with `session/load` and the persona has reasoning effort `low`
- **THEN** `effort` `low` is set after the load response and before the first prompt

#### Scenario: No options
- **WHEN** `Assign.harness.acp.config_options` is empty
- **THEN** the runtime sends no `session/set_config_option`

### Requirement: Ignored session options reported
For an entry that fails because the agent does not know the option, rejects the value, or has no such method, the runtime SHALL emit one `harness.session_option_ignored` notice (level `WARNING`) naming the option id, the value and the agent's message, and SHALL continue with the next entry.

#### Scenario: Unknown option
- **WHEN** the setup response lists no `effort` and the agent rejects `effort` `high` with `-32602`
- **THEN** the transcript has one `harness.session_option_ignored` notice (level `WARNING`) naming `effort`, `high` and the agent's message, and the run's first turn starts

#### Scenario: Adapter without the method
- **WHEN** the adapter answers `-32601` to `session/set_config_option`
- **THEN** one `harness.session_option_ignored` notice names the option and the method, and the run's first turn starts

### Requirement: Agent-changed session options reported
The runtime SHALL track the value of every session option it read from a setup response or set itself. On `current_mode_update` it SHALL emit a `harness.session_mode_changed` notice, and on `config_option_update` a `harness.session_options_changed` notice, each naming only options whose value differs from the tracked one; an update SHALL NOT fail a turn.

#### Scenario: Plan to build
- **WHEN** the agent sends `current_mode_update` with `plan` after the session reported `build`
- **THEN** the transcript has one `harness.session_mode_changed` notice naming `plan`

#### Scenario: Same mode reported twice
- **WHEN** the agent sends `current_mode_update` with `plan` and then a `config_option_update` whose `mode` is `plan`
- **THEN** only the mode notice appears and no options notice

#### Scenario: Fallback model
- **WHEN** a `config_option_update` names `model` `other` after the session reported `model` `first`
- **THEN** one `harness.session_options_changed` notice names `model` `other` and no unchanged option
