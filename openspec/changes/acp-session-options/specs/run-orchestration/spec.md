## ADDED Requirements

### Requirement: Session option start values in Assign
`Assign.harness.acp.config_options` SHALL carry the run's start values, `thought_level` before `mode`: per category the task's chosen value if it has one, otherwise the persona's value if it has one, otherwise no entry.

#### Scenario: Persona defaults
- **WHEN** `Assign` is built for a task without choices whose persona has reasoning effort `high` and no session mode
- **THEN** `config_options` is one entry `thought_level` `high`

#### Scenario: Task choice wins
- **WHEN** the persona has reasoning effort `high` and the task's chosen effort is `low`
- **THEN** `config_options` holds `thought_level` `low`

#### Scenario: Nothing set
- **WHEN** neither the task nor the persona has a value
- **THEN** `config_options` is empty

### Requirement: Changing a session option of a task
A board member allowed to send messages to a task SHALL be able to choose a value of the task's offered effort or mode option. The control plane SHALL store it as the task's choice for that category, audit `task.session_option` with the board member, category and value, and, when the task's run is active, have the runtime receive `SetSessionOption`. The choice SHALL apply to all later runs of the task.

#### Scenario: During a run
- **WHEN** a board member sets Effort to `high` on `DF-9` while its run awaits input
- **THEN** the task's effort choice is `high`, an audit entry `task.session_option` names the board member, and the runtime receives `SetSessionOption`

#### Scenario: Between runs
- **WHEN** a board member sets Mode to `plan` on chat `DF-12-CHAT` after its run ended, and later sends a message
- **THEN** nothing is sent at the time of the choice, and the new run's `Assign` holds `mode` `plan`

### Requirement: Session option choices checked against the agent's offer
The control plane SHALL accept a choice only for the categories `thought_level` and `mode` and only for a value among the choices of the latest stored session options of the task's runs; otherwise nothing SHALL be stored, audited or sent.

#### Scenario: Value not offered
- **WHEN** a board member posts Effort `xhigh` and the latest stored options of the task offer `low`, `medium` and `high`
- **THEN** the board member sees "Not offered by the agent" and nothing is stored, audited or sent

#### Scenario: Model not changeable
- **WHEN** a request names the category `model`
- **THEN** it is rejected and nothing is stored
