## MODIFIED Requirements

### Requirement: Project and chat list
At desktop widths the left column SHALL list the projects with their number of chats and a "needs you" marker, and below them the selected project's chats that are not archived. Each chat entry SHALL show the persona, its status unless the chat is `waiting`, the time of the last activity, the topic and the last message: the newest user or agent message item, as stored so far. The column SHALL end with an entry to the archived chats with their count.

#### Scenario: Idle chat without badge
- **WHEN** `DF-12-CHAT` is `waiting` after a reply
- **THEN** its entry shows no status badge

#### Scenario: Running chat
- **WHEN** `DF-12-CHAT` is `running`
- **THEN** its entry shows the badge "Running"

#### Scenario: Topic not set yet
- **WHEN** the agent of a new chat has not set the topic
- **THEN** the entry shows the start of the first message in italics and "<persona> sets the topic when the run starts"

#### Scenario: Reply still streaming
- **WHEN** the agent of `DF-12-CHAT` is streaming a reply
- **THEN** the entry's last message shows the start of that reply as stored in its draft

#### Scenario: Long reply moves the last activity
- **WHEN** the agent of `DF-12-CHAT` started a reply 5 minutes ago and is still streaming it
- **THEN** the entry's time of the last activity is at most a few seconds old

#### Scenario: Thought not shown as last message
- **WHEN** the newest item of `DF-12-CHAT` is a thought after the agent's reply
- **THEN** the entry's last message is the reply
