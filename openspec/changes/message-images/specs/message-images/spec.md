# Spec Delta

## Purpose

Images a board member attaches to a message on a task or a chat: the formats and limits, where the bytes live and for how long, how the web serves them, and how they reach the run's agent.

## ADDED Requirements

### Requirement: Attaching images to a message
A board member SHALL be able to attach images to a message on a task or a chat, alone or with text. Each image SHALL be PNG, JPEG, WebP or GIF, detected from its content.

#### Scenario: Text and image
- **WHEN** a board member attaches a PNG and writes "The button overlaps" on a task
- **THEN** one message is queued whose content holds a text block and an image block, and the task becomes `queued`

#### Scenario: Image only
- **WHEN** a board member attaches a PNG and writes no text
- **THEN** the message is queued with the image block alone

#### Scenario: Unsupported type
- **WHEN** a board member attaches an SVG
- **THEN** the request is rejected with an error naming the supported formats and nothing is queued

### Requirement: Message image limits
A message SHALL hold at most `messages.maxImages` images, each at most `messages.maxImageBytes` and 8000 px wide and high, and `messages.maxTotalImageBytes` together. An image of another type or over a limit, or a message with neither text nor an image, SHALL be rejected with an error naming the limit and queue nothing.

#### Scenario: Image too large
- **WHEN** a board member attaches a 4 MiB PNG with the default limits
- **THEN** the error names the 3 MiB limit and nothing is queued

#### Scenario: Image too wide
- **WHEN** a board member attaches a 9000 × 600 PNG
- **THEN** the error names the 8000 px limit and nothing is queued

#### Scenario: Too many images
- **WHEN** a board member attaches 5 images with `messages.maxImages` 4
- **THEN** the error names the 4-image limit and nothing is queued

#### Scenario: Empty message
- **WHEN** a board member sends no text and no image
- **THEN** the request is rejected and nothing is queued

### Requirement: Message image limits in the instance configuration
The control plane SHALL read `messages.maxImages` (default 4), `messages.maxImageBytes` (default 3 MiB) and `messages.maxTotalImageBytes` (default 8 MiB) from the instance configuration, use the defaults when the section is missing, and refuse to start when a value is 0, is above the value the chart allows, or when `messages.maxTotalImageBytes` is above the agent channel's message limit.

#### Scenario: Missing section
- **WHEN** the instance configuration has no `messages` section
- **THEN** the control plane starts with 4 images, 3 MiB each and 8 MiB together

#### Scenario: Invalid value
- **WHEN** the instance configuration sets `messages.maxImages: 0`
- **THEN** the control plane exits at startup with an error naming the option

#### Scenario: Total above the channel limit
- **WHEN** the instance configuration sets `messages.maxTotalImageBytes` to 32 MiB
- **THEN** the control plane exits at startup, naming the agent channel's limit

### Requirement: Where an attached image lives
An attached image SHALL be stored once per distinct content and shared by reference, so the message refers to it instead of repeating its bytes, and it SHALL stay readable as long as its message. Task retention SHALL delete the task's references to it with the task (`task-retention`); the bytes SHALL be deleted only when no reference remains.

#### Scenario: The same image on two messages
- **WHEN** the same screenshot is attached to two messages
- **THEN** its bytes are stored once and both messages show it

#### Scenario: One of two tasks is deleted
- **WHEN** one task that references an image is deleted while another task still references it
- **THEN** the image stays readable for the other task

### Requirement: Serving an attached image
The web SHALL serve an attached image at a task-scoped URL with the content type detected from its content, `X-Content-Type-Options: nosniff`, an inline disposition and an ETag, and SHALL answer 404 for an image that does not belong to that task.

#### Scenario: Rendered image
- **WHEN** a message with a PNG is shown on a task page
- **THEN** its element loads from the task-scoped URL and the response carries `Content-Type: image/png`, `X-Content-Type-Options: nosniff` and an ETag

#### Scenario: Image of another task
- **WHEN** an image URL of another task is requested under a task that does not hold it
- **THEN** the answer is 404

### Requirement: An image reaches the run's agent
When a run delivers a message that carries images, the control plane SHALL send the image bytes inline, as image content blocks of `Prompt.content`, in the order the board member attached them, so no hash the sandbox cannot resolve is sent.

#### Scenario: Inline image
- **WHEN** a run delivers a message with one image
- **THEN** the `Prompt` carries an inline image block with the stored MIME type and bytes

#### Scenario: Attachment order
- **WHEN** a message carries two images
- **THEN** `Prompt.content` lists them in the attachment order, after the message's text
