## ADDED Requirements

### Requirement: Session option start values
After the ACP session is set up and before the first prompt, for a new and for a loaded session, the runtime SHALL send `session/set_config_option` for each entry of `Assign.harness.acp.config_options`, in order, to the first option of the entry's category in the option list of the setup response, and SHALL NOT send a value that list does not offer (it becomes an ignored notice). A failing entry SHALL NOT stop later entries or fail the run.

#### Scenario: Configured effort
- **WHEN** run 1 of an `opencode` persona with reasoning effort `high` starts and the agent reports option `effort` with category `thought_level`
- **THEN** `session/set_config_option` with `effort` `high` is sent after the `session/new` response and before the first `session/prompt`

#### Scenario: Value not listed
- **WHEN** `config_options` holds `thought_level` `xhigh` and the setup response lists only `low`, `medium` and `high` for that option
- **THEN** no `session/set_config_option` is sent for it and one `harness.session_option_ignored` notice names `thought_level` and `xhigh`

#### Scenario: Resumed session
- **WHEN** run 2 resumes the harness session with `session/load` and `config_options` holds `mode` `plan`
- **THEN** the option of category `mode` is set to `plan` after the load response and before the first prompt

#### Scenario: No values
- **WHEN** `Assign.harness.acp.config_options` is empty
- **THEN** the runtime sends no `session/set_config_option`

### Requirement: Ignored session options reported
For a value whose category the agent does not report, which is not among the choices the setup response listed, which the agent rejects, or which the adapter cannot set because it lacks the method, the runtime SHALL emit one `harness.session_option_ignored` notice (level `WARNING`) naming the category, the value and the reason, and SHALL continue.

#### Scenario: No option of the category
- **WHEN** the agent reports no option of category `thought_level` and `config_options` holds `thought_level` `high`
- **THEN** the transcript has one `harness.session_option_ignored` notice naming `thought_level` and `high`, and the run's first turn starts

#### Scenario: Rejected value
- **WHEN** the agent rejects `effort` `bogus` with `-32602`
- **THEN** one `harness.session_option_ignored` notice names the value and the agent's message

#### Scenario: Adapter without the method
- **WHEN** the adapter answers `-32601` to `session/set_config_option`
- **THEN** one `harness.session_option_ignored` notice names the value and the missing method, and the run's first turn starts

### Requirement: Session options offer reported
Once per run, after session setup, the runtime SHALL send a `SessionOptions` message with every `select` option of the setup response, before any start value is set: id, name, category and choices.

#### Scenario: After setup
- **WHEN** an `opencode` session is set up
- **THEN** one `SessionOptions` message lists `model`, `effort` and `mode` with their choices

### Requirement: Session option changed during a run
The runtime SHALL accept `SetSessionOption` at any time after `Assign` and keep the latest value per category until the session is idle: after the start values are applied, after a running turn ends, or at once while the run awaits input. Then it SHALL set the value before the next prompt and emit a `harness.session_option_set` notice (level `INFO`) naming the option, the value and the board member, or the ignored notice on failure.

#### Scenario: Change while awaiting input
- **WHEN** the run awaits input and `SetSessionOption` with `thought_level` `high` by Ada arrives
- **THEN** `session/set_config_option` is sent at once and the transcript shows "Effort set to high by Ada"

#### Scenario: Change during a turn
- **WHEN** `SetSessionOption` with `mode` `plan` and then with `mode` `build` arrive during a turn
- **THEN** after the turn ends one `session/set_config_option` sets `build`, before the next prompt is sent

#### Scenario: Change during setup
- **WHEN** `SetSessionOption` with `thought_level` `low` arrives before the start value `thought_level` `high` is applied
- **THEN** `high` is set first and `low` right after it, before the first prompt

### Requirement: Agent-changed session options reported
On `current_mode_update` or `config_option_update` the runtime SHALL emit one `harness.session_options_changed` notice naming only the options whose value differs from the latest known list, SHALL treat an update that sets an option to the value of its own in-flight `set_config_option` as its own change without that notice, and SHALL NOT fail a turn because of an update.

#### Scenario: Plan to build
- **WHEN** the agent sends `current_mode_update` with `build` after the session reported `plan`
- **THEN** the transcript has one `harness.session_options_changed` notice naming the mode `build`

#### Scenario: Same change reported twice
- **WHEN** the agent sends `current_mode_update` with `build` and then a `config_option_update` whose `mode` is `build`
- **THEN** only one notice appears

#### Scenario: Update before the result of the runtime's own change
- **WHEN** the runtime sets `mode` to `plan` and the agent sends `current_mode_update` with `plan` before answering the call
- **THEN** no `harness.session_options_changed` notice appears

#### Scenario: Fallback model
- **WHEN** a `config_option_update` names `model` `other` after the session reported `model` `first`
- **THEN** one `harness.session_options_changed` notice names `model` `other` and no unchanged option
