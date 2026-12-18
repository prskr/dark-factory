## MODIFIED Requirements

### Requirement: Indexed text
The control plane SHALL keep a full-text index over the title and description of every task and chat, and over the text of transcript items: the visible text of each user message item and the text of each agent message item, including interrupted ones and drafts as stored so far. Hidden user content blocks, thoughts, tool calls, tool results, notices and activity items SHALL NOT be indexed. The index SHALL be updated in the transaction that stores the item.

#### Scenario: Agent message indexed
- **WHEN** the agent of `DF-31` writes "Retrying `foo` fixed the RBE failure"
- **THEN** a history search in `DF` for "RBE failure" finds that message

#### Scenario: Phrase across chunks
- **WHEN** the agent text "the RBE failure" arrives as chunks "the RB" and "E failure" of one message
- **THEN** a history search in `DF` for "RBE failure" finds the message, with the whole message text in the hit

#### Scenario: Tool output not indexed
- **WHEN** a tool result of `DF-31` contains the word "kubeconfig" and no message does
- **THEN** a history search in `DF` for "kubeconfig" finds nothing in `DF-31`

#### Scenario: Hidden instruction not indexed
- **WHEN** a user message of `DF-25-CHAT` holds the hidden `set_task_title` instruction
- **THEN** a history search for its wording finds nothing in `DF-25-CHAT`

#### Scenario: Duplicate chunk delivery
- **WHEN** the runtime delivers the chunk with `seq` 7 of run 2 twice
- **THEN** the indexed message holds its text once, because a chunk is identified by its event's run and `seq`

#### Scenario: Two chunks with the same text
- **WHEN** chunks `seq` 7 and `seq` 8 of one message both hold "ha"
- **THEN** the indexed message holds "haha"

#### Scenario: Thought not indexed
- **WHEN** a thought of `DF-31` contains "flaky runner" and no message does
- **THEN** a history search in `DF` for "flaky runner" finds nothing in `DF-31`

#### Scenario: Interrupted message indexed
- **WHEN** an agent message of `DF-31` containing "release train" was interrupted
- **THEN** a history search in `DF` for "release train" finds it

### Requirement: Index backfill
The migration that converts stored transcript events into transcript items SHALL index the user and agent message items it creates, under the same rules.

#### Scenario: Existing transcripts
- **WHEN** the migration runs on an instance with existing transcripts whose agent messages are split into chunks
- **THEN** their user and agent messages are found by a history search as whole messages

#### Scenario: Oversized message before the migration
- **WHEN** a message of 3 MiB was stored before the migration
- **THEN** the migration succeeds and the message is found by a word from its beginning
