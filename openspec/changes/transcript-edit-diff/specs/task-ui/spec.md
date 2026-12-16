## ADDED Requirements

### Requirement: Line diff of a file change
An opened tool call SHALL show each diff as a block with the file path, the number of added and removed lines, and a unified line diff: changed lines with up to 3 unchanged lines around them, added lines marked `+` on a green tint, removed lines marked `-` on a red tint, and the unchanged lines between two hunks as one row with their count.

#### Scenario: One line changed
- **WHEN** a board member opens a tool call with a diff of `src/cart/total.ts` from `a\nb\nc\nd\ne\nf\ng\nh\ni` to `a\nb\nc\nd\nE\nf\ng\nh\ni`
- **THEN** the block shows `src/cart/total.ts`, "+1 −1", the unchanged lines `b` to `d` without a tint, `- e` on the red tint, `+ E` on the green tint and the unchanged lines `f` to `h` without a tint; `a` and `i` are not shown

#### Scenario: Two changes far apart
- **WHEN** a diff changes line 2 and line 20 of a 25-line file
- **THEN** the block shows two hunks with a row "11 unchanged lines" between them

### Requirement: Syntax highlighting in diffs
The code in diff lines SHALL be highlighted by the file extension of the diff's path, in the configured code theme, as fenced code in agent messages is. A line SHALL be highlighted in the context of its whole text, so a line inside a multi-line comment or string keeps that colour. A path whose extension the highlighter does not know SHALL show plain lines.

#### Scenario: Rust file
- **WHEN** a board member opens a tool call with a diff of `src/money.rs` that adds the line `let total = 0;`
- **THEN** the added line shows `let` in the keyword colour of the code theme

#### Scenario: Line inside a block comment
- **WHEN** a diff of `src/lib.rs` changes the second line of a three-line `/* … */` comment
- **THEN** the removed and the added line are shown in the comment colour

#### Scenario: Unknown extension
- **WHEN** a diff's path is `data/notes.unknownext`
- **THEN** its lines are shown as plain escaped text with their tints

#### Scenario: Readable in both themes
- **WHEN** a board member opens a tool call with a diff in the light and in the dark theme
- **THEN** every text of the diff block meets the minimum contrast of the page contrast check

### Requirement: New file in a diff
A diff without old text SHALL be shown as a new file: a "New file" badge next to the path and every line of the new text as an added line.

#### Scenario: File created
- **WHEN** a board member opens a tool call whose diff for `docs/setup.md` has no old text and a new text of 3 lines
- **THEN** the block shows "New file", "+3" and the 3 lines as added lines

### Requirement: Diffs of the same file in one block
Consecutive diffs of a tool call for the same path SHALL be shown in one block under one path, their hunks separated by a gap row without a count (the distance is unknown) and their counts added up.

#### Scenario: Edit in two places
- **WHEN** a tool call has two consecutive diffs for `src/money.rs`, each changing one line
- **THEN** the details show one block for `src/money.rs` with "+2 −2" and two hunks separated by a gap row

### Requirement: Shortened and omitted diffs
A diff marked truncated SHALL say so in its block: with text, the block SHALL show the kept lines and state that parts of the file are not shown; without text, the block SHALL show the path and state that the change is too large to show.

#### Scenario: Large file with a small change
- **WHEN** a board member opens a tool call whose diff is marked truncated and holds the changed line with its shared lines
- **THEN** the block shows the hunk and the note "Shortened: parts of the file are not shown"

#### Scenario: Change too large
- **WHEN** a diff is marked truncated and holds no text
- **THEN** the block shows the path and "This change is too large to show" and no diff lines

### Requirement: Edit calls without a diff
An edit tool call without diff content SHALL show its input, output and raw result as other tool calls do.

#### Scenario: Harness without diffs
- **WHEN** a board member opens an edit tool call with input `{"path":"src/money.rs"}`, the output "derive(Deserialize) added" and no diff
- **THEN** the details show the Input and Output blocks and no diff block

### Requirement: Diff lines do not widen the page
A long diff line SHALL scroll inside its block; the page SHALL not scroll sideways, on a phone and on a desktop.

#### Scenario: Long line on a phone
- **WHEN** a board member opens a tool call with a diff line of 400 characters at a width of 390 px
- **THEN** the diff block scrolls sideways and the page does not

## MODIFIED Requirements

### Requirement: Readable tool input and output
Opened tool details SHALL show the input as pretty-printed, highlighted JSON, preceded by a highlighted shell line when the input has a top-level `command` string. Text output of a finished call SHALL be rendered as Markdown, fences highlighted by language; output of a running call SHALL stay plain text. Diffs SHALL be shown as line diffs (see "Line diff of a file change"), raw results as pretty-printed JSON. Input that is not valid JSON SHALL be shown as plain text.

#### Scenario: Console output
- **WHEN** a finished tool call's output is a fence tagged `console` containing `$ cargo test`
- **THEN** the output is shown as a highlighted code block without the fence markers

#### Scenario: Shell command input
- **WHEN** a tool call's input is `{"command":"cargo test -p df-web","timeout":120000}`
- **THEN** the details start with `cargo test -p df-web` highlighted as shell, followed by the input as indented, highlighted JSON

#### Scenario: Invalid JSON input
- **WHEN** a tool call's input is not valid JSON
- **THEN** it is shown as plain escaped text

#### Scenario: Script in output
- **WHEN** a finished tool call's output contains `<script>alert(1)</script>`
- **THEN** the text is shown literally and no script runs

#### Scenario: Script in a diff
- **WHEN** a diff's new text contains `<script>alert(1)</script>`
- **THEN** the line is shown literally as an added line and no script runs
