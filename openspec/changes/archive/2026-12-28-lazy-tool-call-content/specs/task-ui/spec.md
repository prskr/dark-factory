# Spec Delta

## ADDED Requirements

### Requirement: Tool call content loads when its row is opened
The task page, the chat page and the archived chat SHALL send a tool call row collapsed and without the call's content: file locations, input, output, result, diffs and the note "Truncated". This also holds for a new row that the live update adds. Opening the row (touch, mouse and keyboard) SHALL load and show the content, with "Loading…" until it arrives. Closing and reopening a row SHALL NOT load its content again.

#### Scenario: Page without tool call content
- **WHEN** a board member opens the page of `DF-31`, which has a finished tool call "Run tests" with the output `41 passed`
- **THEN** the page has the collapsed row with "Run tests", its kind and "completed", and `41 passed` is nowhere in the page

#### Scenario: Open a row with the keyboard
- **WHEN** the reader focuses the row "Run tests" and presses Enter
- **THEN** the row opens and shows its input and output as described in "Readable tool input and output", and the focus stays on the row

#### Scenario: Slow answer
- **WHEN** the reader opens a row and the answer takes two seconds
- **THEN** the opened row shows "Loading…" until the content replaces it

#### Scenario: Reopen a row
- **WHEN** the reader closes a row whose content was loaded and opens it again
- **THEN** the content is shown at once, without a request

#### Scenario: Row that arrived live
- **WHEN** a new tool call arrives on an open page and the reader opens its row
- **THEN** its content is loaded and shown

#### Scenario: Archived chat
- **WHEN** a board member selects archived `DF-3-CHAT` in the archive modal and opens a tool call row in its transcript
- **THEN** the content of the call is loaded and shown in the modal

### Requirement: Failed load of tool call content
When the content of a tool call cannot be loaded, its row SHALL stay open and show the button "Load content", and the page SHALL show an error toast. Pressing the button, or closing and opening the row, SHALL load the content again.

#### Scenario: No connection
- **WHEN** the reader opens a tool call row while the browser is offline
- **THEN** the row is open with the button "Load content", and a toast says that the server could not be reached

#### Scenario: Server error
- **WHEN** the server answers the load with an error
- **THEN** the row is open with the button "Load content", and a toast shows the error

#### Scenario: Try again with the button
- **WHEN** the connection is back and the reader presses "Load content" with the keyboard
- **THEN** the content is shown and the focus is on the row

#### Scenario: Try again by reopening
- **WHEN** the connection is back and the reader closes and opens the row
- **THEN** the content is shown

### Requirement: Live updates of an opened tool call row
When a tool call changes, its opened row SHALL stay open and show the newest content without an action of the reader and without an empty or loading state in between, also when the change arrives after a reconnect. An answer to a load that started before the change SHALL NOT replace the newer content.

#### Scenario: Running call finishes
- **WHEN** the row of a running tool call is open and the call finishes with the output `41 passed`
- **THEN** the row stays open and shows "completed" and `41 passed`

#### Scenario: Call finishes while the page is disconnected
- **WHEN** the row of a running tool call is open, the page loses its connection, the call finishes, and the page reconnects
- **THEN** the row is still open and shows the output of the finished call

#### Scenario: Change while the content loads
- **WHEN** the reader opens the row of a running tool call, the call finishes before the answer arrives, and then the answer with the older content arrives
- **THEN** the row shows the content of the finished call

### Requirement: Access to tool call content
The content of a tool call SHALL be served under its task or chat, with the access rules of that page. For a deleted task or chat the answer SHALL be `410 Gone`, also before its data is purged. For an unknown item, an item of another task or chat, and an item that is not a tool call, the answer SHALL be `404`.

#### Scenario: Not signed in
- **WHEN** a visitor who is not signed in requests the content of a tool call of `DF-31`
- **THEN** the visitor is sent to the sign-in, as for the page of `DF-31`, and gets no content

#### Scenario: Deleted task
- **WHEN** a board member has the page of `DF-31` open, `DF-31` is deleted, and the board member opens a tool call row
- **THEN** the answer is `410 Gone` without content

#### Scenario: Tool call of another task
- **WHEN** a board member requests a tool call of `DF-32` under `DF-31`
- **THEN** the answer is `404`

#### Scenario: Item that is not a tool call
- **WHEN** a board member requests an agent message of `DF-31` as a tool call
- **THEN** the answer is `404`

## MODIFIED Requirements

### Requirement: Transcript is announced to screen readers
The transcript of a task or chat SHALL be a log live region: screen readers SHALL announce items that the live update adds, without moving focus and without interrupting the user. The content of a tool call row SHALL NOT be announced on its own, neither when it loads nor when it changes.

#### Scenario: New agent message
- **WHEN** a screen-reader user reads the details of DF-12 and the agent's new message arrives through the live update
- **THEN** the screen reader announces the message after it finishes its current output, and focus stays where it was

#### Scenario: Open a tool call row
- **WHEN** a screen-reader user opens a tool call row whose output has 500 lines
- **THEN** the screen reader says that the row is expanded and does not start to read the 500 lines
