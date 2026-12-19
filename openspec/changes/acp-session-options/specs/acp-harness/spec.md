## ADDED Requirements

### Requirement: Session option start values
After the ACP session is set up and before the first prompt, for a new and for a loaded session, the runtime SHALL send `session/set_config_option` for each entry of `Assign.harness.acp.config_options`, in order, to the first option of the entry's category in the latest list the agent reported. A failing entry SHALL NOT stop later entries or fail the run.

#### Scenario: Configured effort
- **WHEN** run 1 of an `opencode` persona with reasoning effort `high` starts and the agent reports option `effort` with category `thought_level`
- **THEN** `session/set_config_option` with `effort` `high` is sent after the `session/new` response and before the first `session/prompt`

#### Scenario: Resumed session
- **WHEN** run 2 resumes the harness session with `session/load` and `config_options` holds `mode` `plan`
- **THEN** the option of category `mode` is set to `plan` after the load response and before the first prompt

#### Scenario: No values
- **WHEN** `Assign.harness.acp.config_options` is empty
- **THEN** the runtime sends no `session/set_config_option`

### Requirement: Ignored session options reported
For a value whose category the agent does not report, which the agent rejects, or which the adapter cannot set because it lacks the method, the runtime SHALL emit one `harness.session_option_ignored` notice (level `WARNING`) naming the category, the value and the reason, and SHALL continue.

#### Scenario: No option of the category
- **WHEN** the agent reports no option of category `thought_level` and `config_options` holds `thought_level` `high`
- **THEN** the transcript has one `harness.session_option_ignored` notice naming `thought_level` and `high`, and the run's first turn starts

#### Scenario: Rejected value
- **WHEN** the agent rejects `effort` `xhigh` with `-32602`
- **THEN** one `harness.session_option_ignored` notice names the value and the agent's message

#### Scenario: Adapter without the method
- **WHEN** the adapter answers `-32601` to `session/set_config_option`
- **THEN** one `harness.session_option_ignored` notice names the value and the missing method, and the run's first turn starts

### Requirement: Session options reported to the control plane
The runtime SHALL send a `SessionOptions` message with every `select` option the agent reports (id, name, category, current value, choices) after session setup and its start values, and again after every change of a value, whether the runtime or the agent made it.

#### Scenario: After setup
- **WHEN** an `opencode` session is set up and its start values are applied
- **THEN** one `SessionOptions` message lists `model`, `effort` and `mode` with their current values and choices

#### Scenario: After a change
- **WHEN** the runtime sets `effort` to `high`
- **THEN** a new `SessionOptions` message carries `high` as the current value of `effort`

### Requirement: Session option changed during a run
On `SetSessionOption` the runtime SHALL set the value while no turn runs, and otherwise right after the running turn ends and before the next prompt, keeping only the latest value per category received during the turn. On success it SHALL emit a `harness.session_option_set` notice (level `INFO`) naming the option, the value and the board member; on failure the ignored notice.

#### Scenario: Change while awaiting input
- **WHEN** the run awaits input and `SetSessionOption` with `thought_level` `high` by Ada arrives
- **THEN** `session/set_config_option` is sent at once and the transcript shows "Effort set to high by Ada"

#### Scenario: Change during a turn
- **WHEN** `SetSessionOption` with `mode` `plan` and then with `mode` `build` arrive during a turn
- **THEN** after the turn ends one `session/set_config_option` sets `build`, before the next prompt is sent

### Requirement: Agent-changed session options reported
On `current_mode_update` or `config_option_update` the runtime SHALL emit one `harness.session_options_changed` notice naming only the options whose value differs from the latest known list, and SHALL NOT fail a turn because of an update.

#### Scenario: Plan to build
- **WHEN** the agent sends `current_mode_update` with `build` after the session reported `plan`
- **THEN** the transcript has one `harness.session_options_changed` notice naming the mode `build`

#### Scenario: Same change reported twice
- **WHEN** the agent sends `current_mode_update` with `build` and then a `config_option_update` whose `mode` is `build`
- **THEN** only one notice appears

#### Scenario: Fallback model
- **WHEN** a `config_option_update` names `model` `other` after the session reported `model` `first`
- **THEN** one `harness.session_options_changed` notice names `model` `other` and no unchanged option
