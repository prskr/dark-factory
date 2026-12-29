# Spec Delta

## MODIFIED Requirements

### Requirement: New chat dialog
"New chat" SHALL open a dialog with the selected project, not changeable, and a composer (`composer`) with the message and the persona picker. Sending SHALL start the chat and open it.

#### Scenario: Start from the dialog
- **WHEN** a board member picks Grace, writes a message and sends it
- **THEN** the new chat is selected, listed first and its transcript shows the message

#### Scenario: Dialog over an open chat
- **WHEN** a board member has a draft in the message box of `DF-12-CHAT` and opens "New chat"
- **THEN** the message of the dialog is empty, and the draft of `DF-12-CHAT` is unchanged after the dialog is closed
