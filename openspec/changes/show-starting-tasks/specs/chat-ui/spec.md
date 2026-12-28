# Spec Delta

## ADDED Requirements

### Requirement: Current activity of a chat
The "Now" section in the Overview of a chat SHALL show, in this order: the resume time with its reason while the chat waits for one, the start of a run (`task-ui`, "Starting tasks" and "Restart after an infrastructure failure"), the status line, or the status name.

#### Scenario: Chat waits for its resume time
- **WHEN** run 4 of `DF-12-CHAT` ended `sandbox_lost` and the chat is `queued` with resume time 14:32
- **THEN** "Now" reads "Resumes at 14:32 · sandbox lost"

#### Scenario: Chat starts again
- **WHEN** run 5 of `DF-12-CHAT` is then `connecting`, with resume count 1 and `runs.maxAutoResumes` 3
- **THEN** "Now" reads "Starting again · sandbox lost · attempt 2 of 4"

#### Scenario: Chat works
- **WHEN** the run of `DF-12-CHAT` has begun its first turn and its agent reported "Reading the logs"
- **THEN** "Now" reads "Reading the logs"

## MODIFIED Requirements

### Requirement: Project and chat list
At desktop widths the left column SHALL list the projects with their number of chats and a "needs you" marker, and below them the selected project's chats that are not archived. Each chat entry SHALL show the persona, its status unless the chat is `waiting`, the time of the last activity, the topic and the last message: the newest user or agent message item, as stored so far. The column SHALL end with an entry to the archived chats with their count.

#### Scenario: Idle chat without badge
- **WHEN** `DF-12-CHAT` is `waiting` after a reply
- **THEN** its entry shows no status badge

#### Scenario: Running chat
- **WHEN** `DF-12-CHAT` is `running` and its run has begun its first turn
- **THEN** its entry shows the badge "Running"

#### Scenario: Starting chat
- **WHEN** `DF-12-CHAT` is `running` and its run is `connecting`
- **THEN** its entry shows the badge "starting"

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
