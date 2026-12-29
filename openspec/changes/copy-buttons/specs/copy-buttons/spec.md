# Spec Delta

## Purpose

Defines how board members copy code, messages, tool call content and artifacts from the web UI to the clipboard with one press, without a larger transcript.

## ADDED Requirements

### Requirement: Copy a code block
Every code block in rendered Markdown SHALL have a button "Copy code". It SHALL copy the code as plain text, without the fence, the highlighting and the final line break, and without a request to the server. The button SHALL stay in the corner of the block when the code scrolls sideways and SHALL NOT cover the end of a line that is scrolled into view. A Mermaid block SHALL copy its source, also while the diagram is shown.

#### Scenario: Highlighted code
- **WHEN** a board member presses "Copy code" on a block tagged `rust` with two lines
- **THEN** the clipboard holds the two lines as plain text, without a line break at the end, and the browser sent no request

#### Scenario: Diagram
- **WHEN** a board member presses "Copy code" on a drawn diagram with the source `flowchart LR; A-->B`
- **THEN** the clipboard holds `flowchart LR; A-->B`

#### Scenario: Long line
- **WHEN** a code line is wider than its block and the board member scrolls the block to its end
- **THEN** the button is still in the top right corner of the block and the last character of the line is visible next to it

#### Scenario: Live update
- **WHEN** a live update changes a message that shows a code block
- **THEN** the block still has one working "Copy code" button

### Requirement: Copy tool call content
In an opened tool call row, the shell line, the input, the raw result and the plain output of a running call SHALL each have the button "Copy code", which copies the text as shown. A row that was not opened SHALL add nothing to the page for copying.

#### Scenario: Shell command
- **WHEN** a board member opens a tool call with the input `{"command":"cargo test"}` and presses "Copy code" on the shell line
- **THEN** the clipboard holds `cargo test`

#### Scenario: Closed row
- **WHEN** a task page with a finished tool call is loaded
- **THEN** the page holds no copy button for that call

### Requirement: Copy a message
A finished message of a board member or an agent SHALL have a button "Copy message" that copies its whole text as it was written, as Markdown. A message that still streams SHALL have no button; it SHALL get one when it is finished, also when it was interrupted. Hidden content blocks SHALL NOT be copied. The button SHALL work in an archived chat too.

#### Scenario: Agent message with a table
- **WHEN** a board member presses "Copy message" on an agent message with a heading, a table and a `rust` fence
- **THEN** the clipboard holds the Markdown source with the heading marker, the pipes and the fence

#### Scenario: Streaming message
- **WHEN** an agent message streams and then ends
- **THEN** it has no "Copy message" button while it streams, and has one after its end without a page reload

#### Scenario: Hidden block
- **WHEN** `web.showHiddenBlocks` is `true` and a board member copies a message with a visible and a hidden block
- **THEN** the clipboard holds only the visible text

#### Scenario: Archived chat
- **WHEN** a board member presses "Copy message" in the transcript of an archived chat
- **THEN** the clipboard holds the Markdown of the message

### Requirement: Transcript does not carry the source of messages
Pages and live updates SHALL NOT contain the Markdown source of a finished message next to its rendered form. The browser SHALL load the source of one message when its button is pressed.

#### Scenario: Page with a long message
- **WHEN** a task page with a finished agent message that contains `**done**` is loaded
- **THEN** the HTML shows the rendered text and does not contain `**done**`

### Requirement: Message text endpoint
`GET /tasks/{key}/transcript/{item}/raw` and the same path under `/chats/` SHALL serve the visible text of one finished message as `text/plain; charset=utf-8` with `X-Content-Type-Options: nosniff` and `Cache-Control: no-store`, with the access rules of the task or chat page. A deleted task or chat SHALL answer 410. An unknown item, an item of another task, an item that is not a message and a message that still streams SHALL answer 404.

#### Scenario: Markup in a message
- **WHEN** a signed-in board member opens the address of a message that contains `<script>alert(1)</script>` in the browser
- **THEN** the browser shows the text literally and no script runs

#### Scenario: Not signed in
- **WHEN** a request without a session asks for the text of a message
- **THEN** no text of the message is returned

#### Scenario: Message of another task
- **WHEN** the address names `DF-12` and a message of `DF-13`
- **THEN** the answer is 404

#### Scenario: Not a message
- **WHEN** the address names a tool call or a thought
- **THEN** the answer is 404

#### Scenario: Deleted task
- **WHEN** the address names a message of a deleted task
- **THEN** the answer is 410

### Requirement: Copy an artifact
The header of an artifact SHALL have a copy button in the split view, on the artifact page and in the archive modal. For a text artifact, "Copy text" SHALL copy the whole text, for Markdown its source in Preview and in Source. For an image, "Copy image" SHALL copy the image as PNG; a JPEG, WebP or GIF SHALL be converted in the browser, an animated GIF to its first frame.

#### Scenario: Markdown in Preview
- **WHEN** a board member presses "Copy text" while `findings.md` is shown as Preview
- **THEN** the clipboard holds the whole Markdown source of `findings.md`

#### Scenario: Text file
- **WHEN** a board member presses "Copy text" on `sketch.rs`
- **THEN** the clipboard holds the whole text of the file

#### Scenario: JPEG
- **WHEN** a board member presses "Copy image" on `photo.jpg` with 800 x 600 pixels
- **THEN** the clipboard holds a PNG image with 800 x 600 pixels

### Requirement: Copy buttons keep the transcript calm
Where the pointer can hover, the buttons of code blocks and messages SHALL show only while the pointer is over the block or the message, or while the button has the keyboard focus. Without hover they SHALL always show. Their target SHALL be at least 44 x 44 px on touch screens. A button that shows or hides SHALL NOT move other content. The button of an artifact SHALL always show.

#### Scenario: Mouse
- **WHEN** a board member moves the mouse over an agent message with two code blocks, but not over the blocks
- **THEN** "Copy message" shows, the two "Copy code" buttons do not, and nothing moves

#### Scenario: Keyboard
- **WHEN** a board member moves the focus to "Copy code" with the Tab key
- **THEN** the button shows, and Enter copies the code

#### Scenario: Phone
- **WHEN** a transcript with a message and a code block is shown on a touch screen of 390 px width
- **THEN** both buttons show without a tap, each has a target of at least 44 x 44 px, and the page does not scroll sideways

### Requirement: Copy feedback
After a copy, the button SHALL show a check mark for 2 seconds, and screen readers SHALL announce "Copied" without a move of the focus. When a copy fails, a toast "Could not copy" SHALL appear and the clipboard SHALL keep its content. The answer of a sign-in page or an error page SHALL never be copied.

#### Scenario: Success
- **WHEN** a board member copies a message
- **THEN** the button shows a check mark for 2 seconds, "Copied" is announced and the focus stays on the button

#### Scenario: No connection
- **WHEN** a board member presses "Copy message" without a connection to the server
- **THEN** the toast "Could not copy" appears and the button shows no check mark

#### Scenario: Session ended
- **WHEN** the session has ended and a board member presses "Copy message"
- **THEN** the toast "Could not copy" appears and the sign-in page is not copied

#### Scenario: Slow answer
- **WHEN** the answer with the text of a message arrives 7 seconds after the press
- **THEN** the clipboard holds the text of the message

### Requirement: Copy buttons need a secure clipboard
The copy buttons of code blocks, tool calls, messages and artifacts SHALL show only where the browser offers the asynchronous clipboard API (HTTPS or a loopback host) and JavaScript runs. Without it the buttons SHALL take no space.

#### Scenario: Plain HTTP
- **WHEN** a task page is opened at `http://factory.internal`
- **THEN** it shows no copy button, and code blocks and messages have the same position as before this change
