## MODIFIED Requirements

### Requirement: Pending requests page
The UI SHALL list all pending requests addressed to humans across tasks, newest first, with task key and title, kind, type, the agent's text or reason and the time raised, and SHALL update live when requests change. A question readdressed to humans SHALL be marked with the parent task that ended. Questions addressed to a parent task SHALL NOT be listed.

#### Scenario: New request appears
- **WHEN** an agent raises a question while a board member has the inbox open
- **THEN** the question appears without a page reload

#### Scenario: Question to a parent not listed
- **WHEN** the agent of `DF-21` asks its parent `DF-20` a question
- **THEN** the inbox doesn't list it

#### Scenario: Readdressed question appears
- **WHEN** `DF-20` is cancelled while `DF-21`'s question to it is pending
- **THEN** the inbox lists the question with "Asked humans, parent DF-20 ended" in its meta line, without a page reload

### Requirement: Pending count in the navigation
The navigation SHALL show the number of pending requests addressed to humans on every page and update it live.

#### Scenario: Count after a decision
- **WHEN** one of three pending requests is decided
- **THEN** the navigation shows 2

#### Scenario: Question to a parent not counted
- **WHEN** two requests addressed to humans and one question addressed to a parent task are pending
- **THEN** the navigation shows 2

### Requirement: Requests on the task timeline
The task detail SHALL show each request of the task as a card on the timeline at the time it was raised, with its state, decision, decider and the actions for pending requests. A question card SHALL name its addressee (the parent task with its persona, or humans) and, for a readdressed question, the parent task that ended; the actions SHALL also be offered for a pending question addressed to a parent task. A request card SHALL be visually distinct from messages and tool calls in both themes.

#### Scenario: Decided request in history
- **WHEN** a board member opens a task whose question was answered yesterday
- **THEN** the timeline shows the question card with the answer and who gave it

#### Scenario: Card stands out in the light theme
- **WHEN** a board member opens a task with a pending question in the light theme
- **THEN** the question card is set apart from the surrounding messages by the styling chosen in the request card design

#### Scenario: Question to the parent on the task page
- **WHEN** a board member opens `DF-21` while its question to `DF-20` is pending
- **THEN** the card's meta line says "Asked DF-20 (ceo)" (`DF-20` linking to its task page, `ceo` its persona), and the card offers the input of its kind and "Answer"

#### Scenario: Question to humans on the task page
- **WHEN** a board member opens a task without a parent while its question is pending
- **THEN** the card's meta line says "Asked humans"

#### Scenario: Answered by the parent's agent
- **WHEN** a board member opens `DF-21` after the agent of `DF-20` answered its question
- **THEN** the card shows the answer and "Answered by DF-20 (ceo)" in its meta line

#### Scenario: Readdressed question on the task page
- **WHEN** a board member opens `DF-21` after its parent `DF-20` was cancelled while `DF-21`'s question to it was pending
- **THEN** the card's meta line says "Asked humans, parent DF-20 ended"
