## ADDED Requirements

### Requirement: Tool call diffs kept
The runtime SHALL store ACP `diff` content of a tool call and of a tool call update as a transcript `Diff` with the path, the old text (absent for a new file) and the new text, in the order the harness sent the content.

#### Scenario: Edit with a diff
- **WHEN** the harness sends a tool call with a `diff` block for `src/lib.rs` with old text `a\nb` and new text `a\nc`
- **THEN** the stored tool call has a `Diff` for `src/lib.rs` with old text `a\nb` and new text `a\nc`, not shortened

#### Scenario: New file
- **WHEN** a tool call update carries a `diff` block with `oldText: null` for `docs/new.md`
- **THEN** the stored update has a `Diff` for `docs/new.md` without old text

### Requirement: Diff size limits
Each text of a stored diff SHALL hold at most 64 KiB. Above it the runtime SHALL drop the lines both texts share at the start and the end, keeping 3 of them next to the change; a diff still above the limit SHALL keep no text, and a new file SHALL keep its first 64 KiB, cut at a line end. The diffs of one event SHALL hold at most 1 MiB together. A shortened diff and its tool call SHALL be marked truncated.

#### Scenario: One line changed in a large file
- **WHEN** a diff changes one line in the middle of a 200 KiB file
- **THEN** the stored diff holds the changed line with 3 shared lines before and after it in both texts, and the diff and the tool call are marked truncated

#### Scenario: Large file rewritten
- **WHEN** a diff replaces every line of a 200 KiB file
- **THEN** the stored diff keeps the path, an empty old text and an empty new text, and is marked truncated

#### Scenario: Large new file
- **WHEN** a diff creates a 200 KiB file
- **THEN** the stored diff has no old text, a new text of at most 64 KiB that ends at a line end, and is marked truncated

#### Scenario: Many diffs in one event
- **WHEN** a tool call update carries 20 diffs of 60 KiB per text
- **THEN** the diffs in send order are kept with their texts while they fit into 1 MiB together, and every later diff keeps its path, no text and is marked truncated

### Requirement: All tool kinds mapped
The runtime SHALL map each ACP tool kind (`read`, `edit`, `delete`, `move`, `search`, `execute`, `think`, `fetch`, `switch_mode`, `other`) to the transcript tool kind of the same name; a kind string that ACP v1 does not define arrives as `other` and SHALL be stored as `OTHER`; only a kind the runtime's mapping does not cover SHALL be stored as unspecified.

#### Scenario: Fetch tool
- **WHEN** the harness sends a tool call with kind `fetch`
- **THEN** the stored tool call has kind `FETCH`

#### Scenario: Kind ACP does not define
- **WHEN** the harness sends a tool call with the kind string `foo`
- **THEN** the stored tool call has kind `OTHER`
