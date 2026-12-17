## MODIFIED Requirements

### Requirement: Demo task contents
For every demo task that has run, the demo profile SHALL write runs with outcomes, transcript items (user messages, agent messages, tool calls) and token usage per model. At least two tasks SHALL have artifacts, together a Markdown report, an image and a log. Transcript text SHALL read like real work, and timestamps SHALL lie in the recent past relative to the time of seeding. At least two edit tool calls SHALL carry diffs, one of a changed file and one of a new file.

#### Scenario: Seeding a fresh database
- **WHEN** a developer runs `just seed-demo` against an empty, migrated `serve-local` database
- **THEN** the task list shows tasks in all listed states across 3 projects, and the details of the in-review task show runs, token usage, a PR link and its artifacts

#### Scenario: Artifacts
- **WHEN** the artifacts tab of the task with the report is opened
- **THEN** it lists a Markdown report, an image and a log, and each opens with its content

#### Scenario: Edit with a diff
- **WHEN** a board member opens the tool call "Edit src/cart/total.ts" of the cart rounding task
- **THEN** it shows a line diff of `src/cart/total.ts` with added and removed lines

#### Scenario: Demo transcript as items
- **WHEN** `just seed-demo` has run and the in-review task's transcript is opened
- **THEN** every agent message shows as one message, complete, with its tool calls between messages
