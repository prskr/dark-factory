## ADDED Requirements

### Requirement: Slash command autocomplete
The message box of a chat and of the new chat dialog SHALL list the stored commands of the chat's persona and project (of the chosen persona in the dialog) in a list anchored to the top edge of the composer box while the text before the caret starts with `/` and has no whitespace. Each row SHALL show `/name` and the description on one line. The list SHALL be filtered by the typed name, name prefixes first. The task message box SHALL NOT show the list.

#### Scenario: Typing a slash
- **WHEN** the stored list has `review` and `init` and a board member types `/` in the box of `DF-12-CHAT`
- **THEN** both commands are listed with their descriptions

#### Scenario: Filtering
- **WHEN** the board member then types `re`
- **THEN** only `review` is listed

#### Scenario: Task box shows no list
- **WHEN** a board member types `/` in the message box of a task page
- **THEN** no command list is shown

### Requirement: Slash command list availability
The list SHALL be shown also while the chat has no active run. A persona without a stored list, or a text that is not a command, SHALL show no list, and the message SHALL be sent as typed.

#### Scenario: Idle chat
- **WHEN** `DF-12-CHAT` is `waiting` without an active run
- **THEN** the autocomplete lists the stored commands of its persona and project

#### Scenario: New chat dialog follows the persona
- **WHEN** the board member switches the persona in the new chat dialog from Linus to Grace and types `/`
- **THEN** the list is Grace's stored list for the project

#### Scenario: No stored list
- **WHEN** a persona has never run in the project and the board member types `/`
- **THEN** no list is shown, and Enter sends the text

#### Scenario: Not a command
- **WHEN** the text is `see /review` or `/etc/hosts is wrong`
- **THEN** no list is shown while the caret is past the first token

### Requirement: Slash command keyboard control
Up and Down SHALL move the selection; Enter or Tab SHALL insert `/name ` and the input hint as placeholder; Enter without an open list SHALL send the message. Escape SHALL close the list and SHALL be cancelled so it does not close the dialog. The list SHALL close when the preview opens.

#### Scenario: Choosing
- **WHEN** `review` is selected and the board member presses Enter
- **THEN** the box contains `/review ` and the message is not sent

#### Scenario: Escape closes only the list
- **WHEN** the list is open in the new chat dialog and the board member presses Escape
- **THEN** the list closes and the dialog stays open

### Requirement: Slash command rendering and draft
Choosing a command SHALL write the composer's draft value so the stored draft follows. Names and descriptions SHALL be shown as text. The list SHALL be reachable by touch with rows of at least 44 px and by assistive technology as a listbox.

#### Scenario: Escaped text
- **WHEN** a stored description contains `<script>`
- **THEN** it is shown as literal text
