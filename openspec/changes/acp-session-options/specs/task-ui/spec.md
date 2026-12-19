## ADDED Requirements

### Requirement: Effort and mode pickers in the message box
The message box of a task and of a chat SHALL show one compact picker per stored session option of the task's latest run that has them (effort, mode), labelled with the option's name from the agent, listing its choices by name and showing the current value. Choosing a value SHALL change the task's session option without a page reload. Without stored session options the message box SHALL show no picker. On a phone the pickers SHALL stay reachable without horizontal scrolling.

#### Scenario: Pickers of a running chat
- **WHEN** a board member opens a chat whose run reported effort `default` and mode `build`
- **THEN** the message box shows an Effort picker on `Default` and a Session Mode picker on `Build`

#### Scenario: Change applied
- **WHEN** the board member chooses `High` in the Effort picker while the run awaits input
- **THEN** the transcript shows "Effort set to high by" the board member and the picker shows `High`, without a reload

#### Scenario: After the run ended
- **WHEN** the chat's run ended as idle
- **THEN** the pickers still show the last reported options, and a choice is kept for the next run

#### Scenario: No report yet
- **WHEN** a task's first run has not reported session options
- **THEN** the message box shows no picker
