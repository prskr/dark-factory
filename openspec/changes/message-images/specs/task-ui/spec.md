# Spec Delta

## MODIFIED Requirements

### Requirement: Message input
The task detail page SHALL have a message input, a composer (`composer`), that queues a message on the task. The draft SHALL survive SSE reconnects and a page reload. Queued, undelivered messages SHALL be shown in the queued message stack above the input until the transcript shows them delivered. The input SHALL accept images by file picker, paste and drag-and-drop (`message-images`).

#### Scenario: Follow-up message
- **WHEN** the board member sends "also add a test for X" on a `waiting` task
- **THEN** the message appears in the queued message stack and the task status becomes `queued`

#### Scenario: Attach by paste
- **WHEN** a board member pastes a screenshot into the message input
- **THEN** a thumbnail for it appears in the input

## ADDED Requirements

### Requirement: Image attachments in the input
Pending images SHALL show as thumbnails with a remove action before sending, and a rejected image SHALL show an error naming the supported formats without losing the text. With pending images the action SHALL be Send (or Save while editing) even when the text is empty, so an image-only message is not shown as Interrupt while a turn runs. The draft holds text only: after a reload the text is back and the pending images are not.

#### Scenario: Remove before sending
- **WHEN** a board member removes a thumbnail before sending
- **THEN** that image is not part of the sent message

#### Scenario: Rejected image
- **WHEN** a board member attaches an SVG
- **THEN** the input shows an error naming the supported formats and keeps its text

#### Scenario: Image-only while a turn runs
- **WHEN** a turn is running and the input holds only an attached image and no text
- **THEN** the input shows Send, not Interrupt

#### Scenario: Draft after reload loses images
- **WHEN** a board member attaches an image, writes text and reloads the page
- **THEN** the text is back in the input and the image is not

### Requirement: Images in a message
A board member's message that carries images SHALL show them in its bubble, scaled to fit, and opening one SHALL show the full image. The same rendering SHALL be used wherever the transcript is shown, the chat page included.

#### Scenario: Two images in the bubble
- **WHEN** a message with two images appears in the transcript
- **THEN** its bubble shows two scaled images

#### Scenario: Open the full image
- **WHEN** a board member opens one of the images
- **THEN** the full-size image is shown

#### Scenario: Image in the queued stack
- **WHEN** a message with an image waits in the queued message stack
- **THEN** its row shows a thumbnail

#### Scenario: Editing keeps the images
- **WHEN** a board member edits the text of a queued message that carries an image
- **THEN** the message keeps its image and its text changes
