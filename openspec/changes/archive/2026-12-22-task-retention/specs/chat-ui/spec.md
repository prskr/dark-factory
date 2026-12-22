# Spec Delta

## MODIFIED Requirements

### Requirement: Archive modal
The archived chats entry SHALL open a modal listing the project's archived chats with persona, topic, key, last message, number of artifacts and archive date, filtered by a search over topic, persona and messages. Selecting a chat SHALL turn the list into a sidebar and show the chat with the tabs Transcript and Artifacts and a borderless three-dot menu with the items Unarchive, Export and Delete (danger tone). The transcript SHALL be read-only.

#### Scenario: Search
- **WHEN** a board member types "helm" into the search of the archive modal
- **THEN** only archived chats whose topic, persona or messages contain "helm" are listed

#### Scenario: Unarchive from the modal
- **WHEN** a board member unarchives `DF-24-CHAT` in the modal
- **THEN** the modal closes and `DF-24-CHAT` is opened in the chat view

#### Scenario: Delete from the archive modal
- **WHEN** a board member deletes archived `DF-3-CHAT` in the archive modal and confirms
- **THEN** `DF-3-CHAT` is no longer listed among the archived chats and is listed under "Deleted"

#### Scenario: Export from the archive modal
- **WHEN** a board member exports archived `DF-3-CHAT` from the archive modal
- **THEN** the export warning is shown and confirming downloads `DF-3-CHAT.zip`

## ADDED Requirements

### Requirement: Deleted chats in the archive modal
The archive modal SHALL have, next to its title and count, a toggle "Archived" / "Deleted" (the active one filled dark). "Deleted" lists the project's deleted chats instead of the archived ones, each with persona, key and deletion date, and the title reads "Deleted chats".

#### Scenario: Deleted chats
- **WHEN** a board member switches the archive modal to "Deleted"
- **THEN** the project's deleted chats are listed and selecting one opens the deleted chat page

### Requirement: Delete an archived chat
The Delete action of the archive modal SHALL be offered on every instance, whether or not a retention period is set, and enabled when the chat is deletable (`task-retention`). Its confirmation SHALL name what is removed, say that it cannot be undone, and offer "Export first".

#### Scenario: Delete without retention
- **WHEN** the instance has no retention period and a board member selects archived `DF-3-CHAT` in the archive modal
- **THEN** Delete is enabled and its confirmation offers "Export first"

### Requirement: Export a chat
The chat page SHALL offer Export for the open chat in a borderless three-dot menu at the end of the chat header (`task-export`). A chat that is not archived SHALL offer no Delete action; it must be archived first.

#### Scenario: Export an active chat
- **WHEN** a board member clicks Export on `DF-12-CHAT`, which is not archived
- **THEN** the export warning is shown and confirming downloads `DF-12-CHAT.zip`, and no Delete action is offered

### Requirement: Deleted chat page
A deleted chat SHALL show its topic, persona, key, archive date and deletion date and deleter, and the text that its transcript, messages and artifacts were removed. It SHALL offer no actions.

#### Scenario: Link to a deleted chat
- **WHEN** a board member follows a link to deleted `DF-3-CHAT`
- **THEN** the page shows the chat's topic and "Deleted on <date> by <deleter>; transcript, messages and artifacts were removed" and no Unarchive action
