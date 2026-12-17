## ADDED Requirements

### Requirement: Context usage bar in the chat details
The runs in the Overview of the chat details SHALL show the context usage bar of the run card (see `task-ui`, "Context usage bar in the run card").

#### Scenario: Bar in a chat run
- **WHEN** the current run of `DF-12-CHAT` has 142000 used of 200000
- **THEN** the Overview shows "142k / 200k, 71%" in that run
