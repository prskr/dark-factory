## MODIFIED Requirements

### Requirement: New chat dialog
"New chat" SHALL open a dialog with the selected project, not changeable, a message field and a persona picker listing every persona available in that project (`project-personas`) with harness, model and description. Sending SHALL start the chat and open it.

#### Scenario: Start from the dialog
- **WHEN** a board member picks Grace, writes a message and sends it
- **THEN** the new chat is selected, listed first and its transcript shows the message

#### Scenario: Project personas of other projects left out
- **WHEN** the selected project is `DF` and personas `linus` (all projects), `df-ops` (`DF`) and `docs-writer` (`WEB`) exist
- **THEN** the persona picker lists `df-ops` and `linus`, and not `docs-writer`
