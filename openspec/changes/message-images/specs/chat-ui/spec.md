# Spec Delta

## MODIFIED Requirements

### Requirement: New chat dialog
"New chat" SHALL open a dialog with the selected project, not changeable, and a composer (`composer`) with the message and the persona picker. The message field SHALL require text, and SHALL accept images like the task message input, next to that text. Sending SHALL start the chat and open it.

#### Scenario: Start from the dialog
- **WHEN** a board member picks Grace, writes a message and sends it
- **THEN** the new chat is selected, listed first and its transcript shows the message

#### Scenario: Dialog over an open chat
- **WHEN** a board member has a draft in the message box of `DF-12-CHAT` and opens "New chat"
- **THEN** the message of the dialog is empty, and the draft of `DF-12-CHAT` is unchanged after the dialog is closed

#### Scenario: Start with a screenshot
- **WHEN** a board member writes "The login page looks broken", attaches a screenshot and sends it
- **THEN** the new chat starts and its first message carries the text and the image

## ADDED Requirements

### Requirement: Attaching images in a chat
The chat message box SHALL accept images like the task message input (`message-images`) and the chat transcript SHALL show a message's images as on the task page. An image-only message SHALL show as "Image" in the chat list's last-message preview.

#### Scenario: Image in the chat message box
- **WHEN** a board member attaches a screenshot in the chat message box and sends it
- **THEN** the message is queued with the image and the transcript shows it

#### Scenario: Image-only last message
- **WHEN** the last message of a chat carries an image and no text
- **THEN** the chat list shows "Image" as that chat's last-message preview
