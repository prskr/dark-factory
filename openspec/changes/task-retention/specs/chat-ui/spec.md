# Spec Delta

## ADDED Requirements

### Requirement: Delete an archived chat
The archive modal SHALL offer the action Delete for the selected chat on every instance, whether or not a retention period is set, when it is deletable (`task-retention`), with a confirmation that names what is removed and offers "Export first". A deleted chat SHALL leave the archive list.

#### Scenario: Delete from the archive modal
- **WHEN** a board member deletes archived `DF-3-CHAT` in the archive modal and confirms
- **THEN** `DF-3-CHAT` is no longer listed in the archive modal and opening `/chats/DF-3-CHAT` shows it as deleted

#### Scenario: Active chat
- **WHEN** a board member opens `DF-12-CHAT`, which is not archived
- **THEN** no Delete action is offered; the chat must be archived first

### Requirement: Export a chat
The chat page and the archive modal SHALL offer Export for the selected chat (`task-export`), archived or not.

#### Scenario: Export an archived chat
- **WHEN** a board member exports archived `DF-3-CHAT` from the archive modal
- **THEN** the export warning is shown and confirming downloads `DF-3-CHAT.zip`

### Requirement: Deleted chat page
A deleted chat SHALL show its topic, persona, key, archive date and deletion date and deleter, and the text that its transcript, messages and artifacts were removed. It SHALL offer no actions.

#### Scenario: Link to a deleted chat
- **WHEN** a board member follows a link to deleted `DF-3-CHAT`
- **THEN** the page shows the chat's topic and "Deleted on <date> by <deleter>; transcript, messages and artifacts were removed" and no Unarchive action
