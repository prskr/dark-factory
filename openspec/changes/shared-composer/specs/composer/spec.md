# Spec Delta

## Purpose

The composer is the one text box in which a board member writes to an agent. This capability defines its layout, its height, its preview, its drafts and the persona picker, for the message box of tasks and chats, the new-chat dialog and the new-task composer.

## ADDED Requirements

### Requirement: One composer for all text boxes
The message box of a task and of a chat, the new-chat dialog and the new-task composer SHALL use the same composer: the text field on top and one toolbar row below it. The toolbar SHALL have the controls that add to the text at its left end, the pickers after them, and the send action at its right end. In the dialogs, one row above the text, inside the box, SHALL have the project at its left end and the close button at its right end.

#### Scenario: Message box of a task
- **WHEN** a board member opens `DF-12` at 1440 px width
- **THEN** the text field spans the width of the message box and Send is below it, at the right end of the toolbar

#### Scenario: New task
- **WHEN** a board member opens the new-task composer
- **THEN** the project picker and the close button are inside the box on one row above the text, and the toolbar shows "Task options" at the left end, then the persona picker, and "Create task" at the right end

#### Scenario: Linked issue and branch
- **WHEN** a board member enters issue 7 and the branch `renovate/serde-1.x` in the options menu
- **THEN** the chips "Issue #7" and "Branch renovate/serde-1.x" are inside the box, between the text and the toolbar

### Requirement: Rows in a narrow box
The toolbar and the row above the text SHALL each stay on one row inside the box at 390 px page width and in a transcript column of 360 px. When the room is short, the pickers and the project SHALL shorten their labels; the other controls SHALL keep their size, on phones at least 44 px.

#### Scenario: Long persona name on a phone
- **WHEN** a board member opens the new-chat dialog at 390 px width and the chosen persona's display name has 60 characters
- **THEN** the name is cut with an ellipsis, "Start chat" is fully visible on the same row, and the page does not scroll horizontally

#### Scenario: Long project name on a phone
- **WHEN** a board member writes in the new-task composer at 390 px width and the name of the chosen project has 60 characters
- **THEN** the name is cut, and the tabs and the close button are fully visible on the same row

#### Scenario: Narrow transcript column
- **WHEN** the side columns are dragged so wide that the transcript column is 360 px
- **THEN** every control of the message box's toolbar is inside the box

### Requirement: The text field grows with its text
The text field SHALL start at one row in the message box and at five rows in the dialogs, and SHALL grow and shrink with its text in every supported browser. It SHALL grow up to 40 % of the viewport height, below 768 px page width up to 30 %, and then scroll inside.

#### Scenario: Five lines
- **WHEN** a board member writes five lines into the message box
- **THEN** all five lines are visible without scrolling

#### Scenario: Long text
- **WHEN** a board member pastes 200 lines into the message box at 1440 x 1000
- **THEN** the text field is 400 px high and scrolls inside, and the toolbar stays visible

#### Scenario: Long text on a phone
- **WHEN** a board member pastes 200 lines into the message box at 390 x 844
- **THEN** the text field is at most 254 px high and scrolls inside

#### Scenario: Sent
- **WHEN** the board member sends the five lines
- **THEN** the message box is one row high again

### Requirement: Resize handle
From 768 px page width the composer SHALL have a handle on its top edge that changes the height of the text field, by dragging and as a focusable separator with the arrow keys (Shift for larger steps), Home (automatic height) and End (maximum height). The chosen height SHALL be the smallest height of the field: a longer text SHALL still grow it as without a chosen height. The maximum SHALL be 60 % of the viewport height. Below 768 px there SHALL be no handle and no chosen height.

#### Scenario: Drag up
- **WHEN** a board member drags the handle of the empty message box up by 200 px at 1440 x 1000
- **THEN** the top edge follows the pointer and the text field is 200 px higher

#### Scenario: Drag in a centered dialog
- **WHEN** a board member drags the handle of the new-task composer up by 80 px
- **THEN** the top edge of the box is at the pointer

#### Scenario: Long text in a chosen height
- **WHEN** the chosen height is 240 px at 1440 x 1000 and the board member pastes 200 lines
- **THEN** the text field grows to 400 px and scrolls inside

#### Scenario: Keyboard
- **WHEN** the handle has focus and the board member presses the up arrow key
- **THEN** the text field gets higher, and a screen reader can read the new height as the value of the separator

#### Scenario: Phone
- **WHEN** a board member opens `DF-12` at 390 px width in a browser that remembers a height
- **THEN** the message box has no handle and is one row high

### Requirement: Back to the automatic height
A double click on the handle, Home, or dragging the handle down to the height that the text needs SHALL remove the chosen height.

#### Scenario: Dragged down
- **WHEN** the chosen height is 240 px, the message box is empty, and the board member drags the handle down below one row
- **THEN** the text field is one row high and grows with the text again

### Requirement: Remembered height
The browser SHALL remember the chosen height separately for the message box (one height for all tasks and chats), the new-chat dialog and the new-task composer. The composer SHALL work when browser storage is unavailable.

#### Scenario: Another task
- **WHEN** a board member chooses a height in the message box of `DF-12` and opens the chat `DF-25-CHAT` the next day
- **THEN** the message box of the chat has that height

#### Scenario: Dialogs keep their own height
- **WHEN** a height is chosen for the message box only
- **THEN** the new-task composer opens at five rows

#### Scenario: Storage blocked
- **WHEN** the browser blocks storage and a board member drags the handle
- **THEN** the height changes for this page view and no error is shown

### Requirement: Write and Preview tabs
While the composer has text, it SHALL show the tabs "Write" and "Preview" above the text, at the right, following the WAI-ARIA tabs pattern. "Write" SHALL show the text field. "Preview" SHALL show the text as the sent message will look, with a single newline as a line break. The rules of `markdown-editor` "Preview requests outside the Split view", "Preview requests stay on the page" and "Preview endpoint" SHALL apply.

#### Scenario: Preview like the sent message
- **WHEN** a board member writes `**Fix** this:`, a newline and `the login` and opens "Preview"
- **THEN** the preview shows "Fix" in bold and "the login" on its own line, as in the transcript after sending

#### Scenario: Empty box
- **WHEN** the message box is empty
- **THEN** it shows no tabs

#### Scenario: Server not reachable
- **WHEN** the preview request fails
- **THEN** "Preview not available" with "Retry" is shown, and "Write" still holds the text

### Requirement: Highlighting in the composer
From 768 px page width the composer SHALL highlight Markdown while the board member types, with the highlighting editor of `markdown-editor`, in the font and size of the plain text field. It SHALL be a plain text field below 768 px, without the editor bundle, and in a browser where "Highlighting" is turned off. The composer SHALL NOT show a "Highlighting" switch or an indent hint. Every other requirement of the composer SHALL hold with and without the editor.

#### Scenario: Bold text and inline code
- **WHEN** a board member types `**Fix** the` and `` `Secure` `` with backticks into the message box at 1440 px
- **THEN** "Fix" is shown bold, `Secure` has the background of inline code, and the message is sent exactly as typed

#### Scenario: Phone
- **WHEN** a board member writes in the message box at 390 px width
- **THEN** the text field is a plain text field and the editor bundle is not requested

#### Scenario: Highlighting turned off
- **WHEN** a board member has turned "Highlighting" off on the page of a persona and opens `DF-12`
- **THEN** the message box is a plain text field

### Requirement: Editor behaves like the text field
The highlighting editor of the composer SHALL show the placeholder while it is empty and SHALL use the spell checker of the browser. Ctrl+Enter and Cmd+Enter SHALL send without adding a line. When the editor replaces the focused text field, the focus, the cursor and the typed text SHALL stay.

#### Scenario: Typing while the editor loads
- **WHEN** a board member opens the new-task composer and types "Fix the login" while the editor bundle is still loading
- **THEN** after the editor is shown, the text is "Fix the login", the cursor is behind it and the next key adds to it

#### Scenario: Shortcut in the editor
- **WHEN** a board member writes "also add a test" in the highlighting editor and presses Ctrl+Enter
- **THEN** the message "also add a test" is queued once, without a line break at its end, and the editor is empty and shows the placeholder

#### Scenario: Interrupt while the editor is empty
- **WHEN** a turn is running and the highlighting editor is empty
- **THEN** the message box offers Interrupt, and it offers Send as soon as text is typed

### Requirement: Send from the preview
The send action, Ctrl+Enter and Cmd+Enter SHALL work in "Preview" as in "Write". While a turn is running, a box with text SHALL offer Send and not Interrupt, in "Preview" too. The composer SHALL go back to "Write" when its text is sent and when a board member starts to edit a queued message.

#### Scenario: Shortcut in the preview
- **WHEN** a board member opens "Preview" in the message box and presses Ctrl+Enter
- **THEN** the message is queued once and the message box shows an empty text field

#### Scenario: Preview while a turn runs
- **WHEN** the agent of `DF-12` starts a turn while the board member looks at the preview of a text
- **THEN** the message box still offers Send

#### Scenario: Edit from the preview
- **WHEN** a board member looks at the preview of a draft and chooses "Edit queued message" of a queued message
- **THEN** "Write" is selected, the text field holds the queued message and has the focus

### Requirement: Drafts in the browser tab
The composer SHALL keep unsent text (the draft) in the browser tab: one draft per task and per chat, one for the new-chat dialog and one for the new-task composer. A draft SHALL survive a reload, a change to another page and closing the dialog. It SHALL be removed when it is sent or when the field is emptied. A newly opened tab SHALL NOT show it. When browser storage is unavailable, the composer SHALL work and keep the draft until the page is left.

#### Scenario: Reload
- **WHEN** a board member writes "also check the logout" in the message box of `DF-12` and reloads the page
- **THEN** the message box holds "also check the logout"

#### Scenario: Two tasks
- **WHEN** a board member writes a draft on `DF-12`, opens `DF-13` and then `DF-12` again
- **THEN** the message box of `DF-13` is empty and that of `DF-12` holds the draft

#### Scenario: Closed dialog
- **WHEN** a board member writes a description in the new-task composer, presses Escape and opens the composer again
- **THEN** the description is in the field

#### Scenario: Sent
- **WHEN** a board member creates a task and opens the new-task composer again
- **THEN** the description field is empty

#### Scenario: Send fails
- **WHEN** the board member sends a message, the server cannot be reached, and the board member reloads the page
- **THEN** the message box still holds the text

#### Scenario: Storage blocked
- **WHEN** the browser blocks storage and a board member writes and sends a message
- **THEN** the message is queued and no error is shown

### Requirement: Drafts and other texts in the field
Text that the server returns with a form error SHALL win over the stored draft. While a queued message is edited, the stored draft SHALL stay the one from before the edit.

#### Scenario: Rejected new task
- **WHEN** the new-task composer is submitted with a branch that `DF-13` holds
- **THEN** the composer shows the error and the submitted description, and a reload followed by "New task" shows that description

#### Scenario: Reload during an edit
- **WHEN** a board member with the draft "first" edits the queued message "second" and reloads the page
- **THEN** the message box holds "first", and the queued message "second" is unchanged

### Requirement: Persona picker
The new-chat dialog and the new-task composer SHALL use the same persona picker: a button with the display name of the chosen persona that opens the list of all personas. Each entry SHALL show display name, harness and model, and SHALL NOT show the persona's description. The list SHALL stay inside the width of the composer.

#### Scenario: Entries
- **WHEN** a board member opens the persona picker of the new-task composer
- **THEN** Linus is listed with "Claude Code" and the model of the persona, without the description

#### Scenario: Two personas with the same display name
- **WHEN** two personas are named "Linus", one on Claude Code and one on OpenCode
- **THEN** the list shows both, and the harness tells them apart

#### Scenario: List on a phone
- **WHEN** a board member opens the persona picker at 390 px width
- **THEN** the left and right edges of the list are inside the box and its rows are at least 44 px high

### Requirement: Persona picker with the keyboard
Opening the persona picker SHALL move the focus to the chosen persona. The arrow keys SHALL choose another persona and keep the list open. Enter and Escape SHALL close the list and move the focus back to the button; they SHALL NOT send the form or close the dialog.

#### Scenario: Choose with the arrow keys
- **WHEN** a board member opens the list with Linus chosen, presses the down arrow key twice and then Enter
- **THEN** the second persona after Linus is chosen, the list is closed, the button has the focus, and nothing was sent

#### Scenario: Escape
- **WHEN** the list is open and the board member presses Escape
- **THEN** the list is closed, and the dialog stays open with its text
