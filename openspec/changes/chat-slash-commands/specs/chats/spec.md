## ADDED Requirements

### Requirement: Commands per persona and project
The control plane SHALL keep the last list of slash commands a run reported, for the persona and the project of the run, and replace it with every list a run reports, also from task runs.

#### Scenario: List stored
- **WHEN** a run of persona Linus in project `DF` reports `review` and `init`
- **THEN** the stored list for Linus and `DF` is `review` and `init`

#### Scenario: Next run replaces the list
- **WHEN** a later run of Linus in `DF` reports only `review`
- **THEN** the stored list is `review`

#### Scenario: Other persona or project
- **WHEN** a run of Grace in `DF` reports `qa`
- **THEN** the list for Linus and `DF` is unchanged

### Requirement: Hidden commands
Before storing a list the control plane SHALL drop the commands on the hide list: `login`, `logout`, `config`, `permissions`, `model`, `add-dir`, `terminal-setup`, `install-github-app`, `plugin`, `marketplace`, `mcp`, `remote-control`, `teleport`, `proxy-setup`, `leanstall`, `unleanstall`, `usage` and `clear`. Hidden commands SHALL NOT be blocked when typed.

#### Scenario: Hidden command dropped
- **WHEN** a run reports `review`, `init` and `login`
- **THEN** the stored list is `review` and `init`

#### Scenario: MCP prompt kept
- **WHEN** a run reports `mcp:forgejo:summarize`
- **THEN** it is stored (only the exact name `mcp` is hidden)

#### Scenario: Hidden command typed by hand
- **WHEN** a board member sends `/config` in a chat
- **THEN** the message is delivered to the agent like any other message

### Requirement: Bounded commands
Before storing a list the control plane SHALL drop every command whose name is not `[A-Za-z0-9][A-Za-z0-9:_.-]{0,63}` and every duplicate name after the first, keep at most 200 commands, cut descriptions to 300 and input hints to 100 characters, and remove control characters.

#### Scenario: Bounds
- **WHEN** a run reports 300 commands, one named `bad name!`, one description of 1,000 characters
- **THEN** at most 200 are stored, the invalid name is dropped and the description has 300 characters
