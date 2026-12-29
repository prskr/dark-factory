## ADDED Requirements

### Requirement: Effort and mode pickers in the message box
The message box of a task and of a chat SHALL show one picker per option in the stored offer of the task's persona in its project, labelled with the option's name from the agent, with "Default" (naming the persona's value when it has one) and the agent's choices. It SHALL show the task's choice, or "Default" without one, and a choice SHALL change the task's session option without a page reload. Without an offer there SHALL be no picker.

#### Scenario: Pickers of a chat
- **WHEN** a board member opens a chat whose persona `ada` has an offer in the project with effort and mode, and `ada` has reasoning effort `high`
- **THEN** the message box shows an Effort picker on "Default (high)" and a Session Mode picker on "Default"

#### Scenario: Change applied
- **WHEN** the board member chooses `High` in the Effort picker while the run awaits input
- **THEN** the transcript shows "Effort set to high by" the board member and the picker shows `High`, without a reload

#### Scenario: After the run ended
- **WHEN** the chat's run ended as idle and the board member chooses `Plan` in the Session Mode picker
- **THEN** the picker shows `Plan` and the chat's next run starts in `plan`

#### Scenario: Agent changed the mode
- **WHEN** the task's choice is `plan` and the agent switches to `build` during the run
- **THEN** the transcript shows the agent's change and the picker still shows `Plan`

#### Scenario: On a phone
- **WHEN** the chat with both pickers is opened at 390 px width
- **THEN** both pickers and Send are reachable without horizontal scrolling

#### Scenario: Narrow transcript column
- **WHEN** the chat with both pickers is opened in a transcript column of 360 px
- **THEN** both pickers and Send are reachable without horizontal scrolling

#### Scenario: While a queued message is edited
- **WHEN** a queued message of the chat is being edited
- **THEN** the pickers are hidden and Save is reachable

#### Scenario: New offer while the page is open
- **WHEN** the first run of the persona in the project reports its offer while the chat page is open
- **THEN** the pickers appear after a reload of the page

#### Scenario: No offer
- **WHEN** the task's persona has never run in the project
- **THEN** the message box shows no picker
