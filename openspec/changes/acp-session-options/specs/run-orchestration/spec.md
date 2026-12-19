## ADDED Requirements

### Requirement: Session option start values in Assign
`Assign.harness.acp.config_options` SHALL carry the run's start values, `thought_level` before `mode`: per category the task's chosen value if it has one, otherwise the persona's value if it has one, otherwise no entry. A change the agent made in an earlier run SHALL NOT change them.

#### Scenario: Persona defaults
- **WHEN** `Assign` is built for a task without choices whose persona has reasoning effort `high` and no session mode
- **THEN** `config_options` is one entry `thought_level` `high`

#### Scenario: Task choice wins
- **WHEN** the persona has reasoning effort `high` and the task's chosen effort is `low`
- **THEN** `config_options` holds `thought_level` `low`

#### Scenario: Agent left plan mode in the previous run
- **WHEN** the task's chosen mode is `plan` and the agent switched to `build` during run 1
- **THEN** run 2's `config_options` holds `mode` `plan`

#### Scenario: Nothing set
- **WHEN** neither the task nor the persona has a value
- **THEN** `config_options` is empty

### Requirement: Changing a session option of a task
A board member allowed to send messages to a task SHALL be able to choose a value of the effort or mode option the task's persona offers in its project, or "Default". The control plane SHALL store the value as the task's choice (or remove the choice for "Default"), audit `task.session_option`, and, when the task's run is active, send `SetSessionOption` with the chosen value, or for "Default" the persona's value when it has one. The choice SHALL apply to all later runs of the task.

#### Scenario: During a run
- **WHEN** a board member sets Effort to `high` on `DF-9` while its run awaits input
- **THEN** the task's effort choice is `high`, an audit entry `task.session_option` names the board member, and the runtime receives `SetSessionOption`

#### Scenario: Between runs
- **WHEN** a board member sets Mode to `plan` on chat `DF-12-CHAT` after its run ended, and later sends a message
- **THEN** nothing is sent at the time of the choice, and the new run's `Assign` holds `mode` `plan`

#### Scenario: Back to the default
- **WHEN** a board member chooses "Default" for Effort on a task whose choice is `low`, whose persona has `high`, while its run awaits input
- **THEN** the task has no effort choice and the runtime receives `SetSessionOption` with `thought_level` `high`

### Requirement: Session option choices checked against the offer
The control plane SHALL accept a choice only for the categories `thought_level` and `mode` and only for "Default" or a value among the choices of the stored offer of the task's persona in its project; otherwise nothing SHALL be stored, audited or sent.

#### Scenario: Value not offered
- **WHEN** a board member posts Effort `xhigh` and the stored offer of the task's persona offers `low`, `medium` and `high`
- **THEN** the board member sees "Not offered by the agent" and nothing is stored, audited or sent

#### Scenario: Model not changeable
- **WHEN** a request names the category `model`
- **THEN** it is rejected and nothing is stored
