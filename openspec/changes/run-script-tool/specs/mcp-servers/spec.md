## MODIFIED Requirements

### Requirement: Server name
A server name SHALL be 1 to 20 characters of lowercase letters, digits and hyphens, start with a letter, end with a letter or digit, contain no two hyphens in a row, and be unique in the instance. The names `factory` and `search` SHALL be refused, because scripts reach factory tools as `tools.factory` and the tool search as `tools.search`. The name SHALL NOT change after creation, because it is part of every tool name agents see.

#### Scenario: Invalid name
- **WHEN** an admin creates a server named `my--tools` or `tools-`
- **THEN** the form rejects it with "Use lowercase letters, digits and single hyphens: start with a letter, end with a letter or digit, at most 20 characters." under the name

#### Scenario: Reserved name
- **WHEN** an admin creates a server named `factory` or `search`
- **THEN** the form rejects it with "This name is reserved for scripts (tools.factory, tools.search). Choose another name." under the name

#### Scenario: Rename
- **WHEN** an admin edits server `context7`
- **THEN** the form "Edit MCP server" shows the name read-only with "The name can't be changed: it is part of every tool name agents see (context7__<tool>)."

### Requirement: Call records in the run view
The control plane SHALL store the call records the gateway reports with their run and show them in the run view: time, server, tool (`tools/list` for a failed list), outcome, duration, request and response size, and for a call made by a script the first 8 characters of its script ID. Arguments and results SHALL NOT be stored. Records SHALL be deleted with their run.

#### Scenario: Server missing from the tool list
- **WHEN** `wiki` timed out while the run listed its tools
- **THEN** the run view shows a `wiki` record with tool `tools/list` and outcome `timeout`

#### Scenario: Run with two calls
- **WHEN** a run called `context7__resolve-library-id` once successfully and `wiki__search` once while `wiki` was disabled
- **THEN** the run's entry in the run view has a section "Tool calls (MCP)" with the count 2, listing both oldest first, each with its tool name, an outcome badge (`ok`, then `rejected`), time, duration and request and response size

#### Scenario: Call made by a script
- **WHEN** a script with ID `0193f0c8-7d1e-7000-8000-000000000001` called `context7__query-docs`
- **THEN** the record in the run view shows "via script 0193f0c8"

#### Scenario: Run without calls
- **WHEN** a run has no call records
- **THEN** its entry in the run view has no "Tool calls (MCP)" section

#### Scenario: Server not connected during a run
- **WHEN** a run listed its tools while the credential of `linear` needed authorization
- **THEN** the run view shows a `linear` record with tool `tools/list` and the outcome badge `not-authorized` in the failed tone, like `rejected`
