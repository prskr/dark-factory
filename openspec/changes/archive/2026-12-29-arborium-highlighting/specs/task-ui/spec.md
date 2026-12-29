# Spec Delta

## ADDED Requirements

### Requirement: Highlighting a part of a file in a diff
When a diff holds only a part of a file, that part SHALL be highlighted on its own. Code that cannot be recognized in it SHALL be shown without colour, never left out.

#### Scenario: Part of a file
- **WHEN** a diff of `src/lib.rs` holds only three lines from the middle of a function, with a closing brace that has no opening brace
- **THEN** all three lines are shown complete, and their keywords and strings are coloured

### Requirement: Agent messages without text
An agent message whose text is only whitespace SHALL NOT be shown, neither after a reload nor live, and SHALL NOT split the tool calls before and after it into two groups.

#### Scenario: Blank message between tool calls
- **WHEN** a turn has three tool calls, an agent message `\n\n`, two tool calls and then an agent message "Done"
- **THEN** one group row reads "5 tool calls", followed by the message "Done", and no empty message bubble is shown

#### Scenario: Blank message live
- **WHEN** the page is open while that turn runs
- **THEN** no empty message bubble appears at any point, and after the last call the page shows the same as after a reload

## MODIFIED Requirements

### Requirement: Readable tool input and output
Opened tool details SHALL show the input as pretty-printed, highlighted JSON, preceded by a highlighted shell line when the input has a top-level `command` string, which the JSON leaves out. Text output of a finished call SHALL be rendered as Markdown, fences highlighted by language; output of a running call SHALL stay plain text. Diffs SHALL be shown as line diffs (see "Line diff of a file change"), raw results as pretty-printed JSON. Input that is not valid JSON SHALL be shown as plain text.

#### Scenario: Console output
- **WHEN** a finished tool call's output is a fence tagged `console` containing `$ cargo test`
- **THEN** the output is shown as a highlighted code block without the fence markers

#### Scenario: Shell command input
- **WHEN** a tool call's input is `{"command":"cargo test -p df-web","timeout":120000}`
- **THEN** the details start with `cargo test -p df-web` highlighted as shell, followed by `{"timeout": 120000}` as indented, highlighted JSON, without `command`

#### Scenario: Command only
- **WHEN** a tool call's input is `{"command":"sleep 1"}`
- **THEN** the details show `sleep 1` highlighted as shell and no JSON block

#### Scenario: Invalid JSON input
- **WHEN** a tool call's input is not valid JSON
- **THEN** it is shown as plain escaped text

#### Scenario: Script in output
- **WHEN** a finished tool call's output contains `<script>alert(1)</script>`
- **THEN** the text is shown literally and no script runs

#### Scenario: Script in a diff
- **WHEN** a diff's new text contains `<script>alert(1)</script>`
- **THEN** the line is shown literally as an added line and no script runs

### Requirement: Syntax highlighting in diffs
The code in diff lines SHALL be highlighted by the file extension of the diff's path, in the configured code theme, as fenced code in agent messages is. A line SHALL be highlighted in the context of its whole text, so a line inside a multi-line comment or string keeps that colour. A path whose extension the highlighter does not know SHALL show plain lines.

#### Scenario: Rust file
- **WHEN** a board member opens a tool call with a diff of `src/money.rs` that adds the line `let total = 0;`
- **THEN** the added line shows `let` in the keyword colour of the code theme

#### Scenario: Line inside a block comment
- **WHEN** a diff of `src/lib.rs` changes the second line of a three-line `/* … */` comment
- **THEN** the removed and the added line are shown in the comment colour

#### Scenario: Markdown file
- **WHEN** a diff of `docs/setup.md` adds the line `## Install`
- **THEN** the added line shows `Install` in the function colour of the code theme, and the `##` marker in the text colour

#### Scenario: Unknown extension
- **WHEN** a diff's path is `data/notes.unknownext`
- **THEN** its lines are shown as plain escaped text with their tints

#### Scenario: Readable in both themes
- **WHEN** no code themes are configured and a board member opens a tool call with a diff in the light and in the dark theme
- **THEN** every text of the diff block, highlighted code and emphasised words included, meets the minimum contrast of the page contrast check
