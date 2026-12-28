# Spec Delta

## MODIFIED Requirements

### Requirement: Diagrams without JavaScript
Without JavaScript, a `mermaid` fence SHALL be shown as its source in a plain code block; all other Markdown of a page, including highlighted code, SHALL render without JavaScript. The content of a tool call is not part of the page (`task-ui`, "Tool call content loads when its row is opened") and needs JavaScript.

#### Scenario: Script disabled
- **WHEN** a page with a `mermaid` fence and a `rust` fence is opened with JavaScript disabled
- **THEN** the diagram source is shown as plain text and the Rust code is highlighted

#### Scenario: Tool call with scripts disabled
- **WHEN** a task page with a finished tool call is opened with JavaScript disabled
- **THEN** the row shows the title, kind and status of the call, and its content is not available
