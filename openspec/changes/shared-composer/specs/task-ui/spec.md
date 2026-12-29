# Spec Delta

## MODIFIED Requirements

### Requirement: Message input
The task detail page SHALL have a message input, a composer (`composer`), that queues a message on the task. The draft SHALL survive SSE reconnects and a page reload. Queued, undelivered messages SHALL be shown in the queued message stack above the input until the transcript shows them delivered.

#### Scenario: Follow-up message
- **WHEN** the board member sends "also add a test for X" on a `waiting` task
- **THEN** the message appears in the queued message stack and the task status becomes `queued`

### Requirement: New task composer
The UI SHALL offer a new-task composer, opened from the new-task action of the rail or bottom bar: a composer (`composer`) with project, assignee (the persona picker), one description field and an options menu holding the optional linked issue and the optional existing branch. Submitting it SHALL create the task through the task-management operations and open the new task.

#### Scenario: Create DF-1
- **WHEN** a board member submits the composer for project `DF` with a description
- **THEN** the new task `DF-1` opens with status `queued`

#### Scenario: Missing description
- **WHEN** the composer is submitted with an empty description
- **THEN** the composer stays open with an error and the chosen project and assignee kept

#### Scenario: Linked issue set
- **WHEN** issue 7 is entered in the options menu
- **THEN** the composer shows "Issue #7" as a removable chip and the task is created with issue number 7

#### Scenario: Existing branch set
- **WHEN** branch `renovate/serde-1.x` is entered in the options menu
- **THEN** the composer shows "Branch renovate/serde-1.x" as a removable chip and the task is created on that branch

#### Scenario: Rejected branch
- **WHEN** the composer is submitted with branch `renovate/serde-1.x` while `DF-13` holds it
- **THEN** the composer stays open with an error naming `DF-13` and the entered values kept

### Requirement: Editing queued messages in the input
Each held-back message of a human in the stack SHALL offer edit and remove. Edit SHALL load the message into the message input, mark the input as editing a queued message with a way to cancel, and replace the send action by save; the message in the stack stays highlighted until saved or cancelled. Saving and cancelling SHALL give back the draft from before the edit. Messages the agent has already received SHALL offer neither action.

#### Scenario: Edit and save
- **WHEN** a board member without a draft edits a queued message in the input and saves it
- **THEN** the stack shows the new text and the input is empty again

#### Scenario: Draft before the edit
- **WHEN** a board member with the draft "first" edits a queued message and saves it
- **THEN** the stack shows the new text and the input holds "first"

#### Scenario: Forwarded while editing
- **WHEN** the message is forwarded to the agent while it is being edited and the board member saves
- **THEN** the input keeps the edited text and shows "The agent has already received this message."

#### Scenario: Remove
- **WHEN** a board member removes a queued message
- **THEN** it disappears from the stack without a reload
