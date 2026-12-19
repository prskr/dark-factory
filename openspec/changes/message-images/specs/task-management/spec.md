# Spec Delta

## ADDED Requirements

### Requirement: Message content
A queued message SHALL hold an ordered list of content blocks: text and, when attached, images (`message-images`). A message with neither text nor image SHALL be rejected, and the blocks SHALL keep the order the board member wrote them in. A chat message SHALL have the same content shape.

#### Scenario: Image next to text
- **WHEN** a board member queues "look here" with a screenshot on a task
- **THEN** the message content is a text block followed by the image block

#### Scenario: Chat message
- **WHEN** a board member sends an image in a chat
- **THEN** its message has the same content shape as a task message
