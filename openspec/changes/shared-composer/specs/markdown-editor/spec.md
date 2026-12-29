# Spec Delta

## MODIFIED Requirements

### Requirement: Preview rendered by the server
Opening "Preview" or the live preview SHALL show the current text rendered by the server with the same rules as other Markdown in the UI ("Untrusted Markdown", code highlighting by fence language, code themes, Mermaid diagrams, GitHub extensions); a single newline SHALL be a soft break, in the composer (`composer`) a line break. An empty text SHALL show "Nothing to preview".

#### Scenario: Code in the preview
- **WHEN** a board member writes a fence tagged `rust` and opens "Preview"
- **THEN** the preview shows the block highlighted exactly like the same Markdown in an agent message

#### Scenario: Script in the text
- **WHEN** the text contains `<script>alert(1)</script>` and the board member opens "Preview"
- **THEN** the preview shows the text literally and no script runs

#### Scenario: Diagram in the preview
- **WHEN** the text contains a `mermaid` fence with `flowchart LR; A-->B` and the board member opens "Preview"
- **THEN** the preview shows the diagram, isolated like every other diagram

#### Scenario: Newline in a system prompt
- **WHEN** a system prompt has two lines without a blank line between them and the board member opens "Preview"
- **THEN** the preview shows them as one paragraph without a line break

### Requirement: Editor bundle loaded only where needed
The highlighting editor SHALL be served by the control plane and loaded only on pages that show a Markdown field with highlighting or a composer (`composer`), at most once per page. When the bundle is not part of the build or fails to load, the field SHALL stay a plain text field with its preview, and the rest of the page SHALL work.

#### Scenario: Page without an editor
- **WHEN** the task list is opened
- **THEN** the page does not request the editor bundle

#### Scenario: Build without the editor
- **WHEN** a control plane built without the editor bundle shows the System prompt tab of a persona
- **THEN** the System prompt is a plain text field with its preview, no "Highlighting" switch is shown, and the page saves normally

#### Scenario: Bundle fails to load
- **WHEN** the request for the editor bundle fails
- **THEN** the field stays a plain text field and its text is kept
