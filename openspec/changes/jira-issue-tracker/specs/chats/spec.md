## MODIFIED Requirements

### Requirement: Tools of a chat run
A chat run SHALL be offered `set_task_title`, `create_task`, `list_personas`, `send_message`, `report_progress`, `ask_question`, `request_approval`, `write_artifact`, `list_artifacts`, `read_artifact`, `list_issues`, `read_issue` and `create_issue`, and SHALL NOT be offered `complete_task`, `update_pull_request` or `comment_on_issue`. A call to a tool not offered SHALL be answered with a tool error and change nothing.

#### Scenario: Delegation from a chat
- **WHEN** the agent of `DF-12-CHAT` calls `create_task` for persona Linus
- **THEN** a task is created whose parent is `DF-12-CHAT`

#### Scenario: Completing a chat
- **WHEN** the agent of `DF-12-CHAT` calls `complete_task`
- **THEN** the call returns a tool error and the chat's status is unchanged

#### Scenario: Issues from a chat
- **WHEN** the agent of `DF-12-CHAT` calls `list_issues`
- **THEN** the call returns the open issues of the project's issue tracker

#### Scenario: Question from a chat
- **WHEN** the agent of `DF-12-CHAT` calls `ask_question` with kind `single_choice` and two options
- **THEN** a pending question of `DF-12-CHAT` exists, its card is on the chat timeline and the inbox lists it with a link to `/chats/DF-12-CHAT`

#### Scenario: Reading an issue from a chat
- **WHEN** the agent of `WEB-2-CHAT` calls `read_issue` with `key: "KAN-1"`
- **THEN** the call returns `KAN-1` and its comments from the project's Jira issue tracker
