# Spec Delta

## ADDED Requirements

### Requirement: Highlighting a part of a file in a diff
When a diff holds only a part of a file, that part SHALL be highlighted on its own. Code that cannot be recognized in it SHALL be shown without colour, never left out.

#### Scenario: Part of a file
- **WHEN** a diff of `src/lib.rs` holds only three lines from the middle of a function, with a closing brace that has no opening brace
- **THEN** all three lines are shown complete, and their keywords and strings are coloured

## MODIFIED Requirements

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
- **THEN** the added line shows the heading in the heading colour

#### Scenario: Unknown extension
- **WHEN** a diff's path is `data/notes.unknownext`
- **THEN** its lines are shown as plain escaped text with their tints

#### Scenario: Readable in both themes
- **WHEN** no code themes are configured and a board member opens a tool call with a diff in the light and in the dark theme
- **THEN** every text of the diff block, highlighted code and emphasised words included, meets the minimum contrast of the page contrast check
