# Spec Delta

## MODIFIED Requirements

### Requirement: Editor colors
The highlighting editor's colors SHALL come from the UI's design tokens, inside fences from the configured code theme of the current color scheme, and SHALL switch with `prefers-color-scheme` without a reload. Headings SHALL use the function color of the configured code theme; the Markdown markers stay in the token colors.

#### Scenario: Heading in the code theme
- **WHEN** the light code theme is `Dark Factory` and a board member types `# Rules`
- **THEN** "Rules" is semibold in the function color of `Dark Factory` and `#` keeps the marker color

#### Scenario: Fence in the code theme
- **WHEN** the light code theme is `GitHub Light` and a board member types a fence tagged `rust` with `let s = "hi";`
- **THEN** `"hi"` has the string color of `GitHub Light`, the same as in the preview

#### Scenario: Color scheme changes
- **WHEN** the browser switches from light to dark while the editor is open
- **THEN** the editor's colors switch to the dark theme without a reload and the text is kept
