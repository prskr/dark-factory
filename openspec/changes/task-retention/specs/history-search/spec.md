# Spec Delta

## MODIFIED Requirements

### Requirement: Search within one project
A history search SHALL return only tasks and messages of one project, including archived chats and excluding deleted tasks and chats, ranked by relevance and then newest first. Each hit SHALL name its source (`message` or `task`), task key, task kind, title, time, author and the matching text cut at 2 KiB with the matched words marked.

#### Scenario: Other project
- **WHEN** project `OPS` has a message with "RBE failure" and a search in `DF` runs for it
- **THEN** the `OPS` message is not in the result

#### Scenario: Archived chat
- **WHEN** archived chat `DF-12-CHAT` contains "release train"
- **THEN** a search in `DF` for "release train" returns a hit with task kind `chat`

#### Scenario: Forge comment not searchable
- **WHEN** forge user `mallory` comments "rotate the staging key" on the pull request of `DF-31`, which wakes `DF-31`, and the agent reads it with `read_pull_request_feedback`
- **THEN** a search in `DF` for "rotate the staging key" finds nothing from that comment, because only the hidden wake-up message and the tool result hold it

#### Scenario: Deleted task
- **WHEN** `DF-31` contains "RBE failure" in its title and messages and is deleted
- **THEN** a search in `DF` for "RBE failure" returns no hit from `DF-31`, also before its content is purged
