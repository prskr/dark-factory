# Proposal

## Why

A board member who opens an edit tool call in the transcript cannot see what the agent changed. The runtime turns the ACP `diff` content of a tool call into an empty text block, so the change is lost before storage. The web UI's "Diff" block exists, but it prints every old line as removed and every new line as added; it is not a line diff. Both harnesses we run (Claude adapter, OpenCode) already send real diffs.

## What Changes

- `factory-agent` keeps ACP `diff` content of a tool call and of a tool call update as the transcript `Diff` (path, old text, new text) instead of an empty text block.
- `factory-agent` maps every ACP tool kind (`delete`, `move`, `fetch`, `switch_mode` included) to its transcript `ToolKind`; a kind string ACP v1 does not define arrives as `other` and is stored as `OTHER`; only a kind the mapping does not cover stays unspecified.
- Size limits for diffs: each text of a diff is kept up to 64 KiB, the limit of raw tool I/O. Above it, the runtime drops the lines that both texts share at the start and at the end; a diff still above the limit keeps no text. A new file keeps its first 64 KiB. All diffs of one transcript event together keep at most 1 MiB. A shortened diff is marked, and so is the tool call (`truncated`).
- Transcript proto: `Diff` gets a `truncated` flag (field number assigned at implementation).
- `df-web` shows `Diff` content as a unified line diff with context hunks (3 lines): one block per file with the path, a "New file" badge and the counts of added and removed lines; added and removed lines on a tint of the completed and failed status colours; the unchanged lines between hunks collapsed to one row. The code in the lines is syntax-highlighted by the file extension in the configured code theme, as fenced code in agent messages is. Consecutive diffs of the same file share one block. The fake line diff (`diff_text`) goes.
- Changed words inside a line: in a run of removed lines followed by added lines, the n-th removed line is paired with the n-th added line and the pair is compared word by word; the changed words sit on a stronger tint than their line (two-level highlighting). A pair whose lines share less than half of their text (leading indentation not counted) gets no word emphasis.
- An opened tool call with a diff shows its diff blocks and text output, not its input and raw result: the diff shows the change, the row its status.
- A shortened diff says so in its block; a diff without text says that the change is too large to show, and a merged block with a part without text says that part of the change is too large to show.
- An edit tool call without `diff` content keeps today's view (input, output, raw result).
- The demo seed gets edit tool calls with diff content (a changed file and a new file).
- New workspace dependency `imara-diff` (line diff, git's Histogram algorithm with the indent heuristic) for `df-web`, named in `docs/architecture.md`.
- The published docs describe the diff view (`docs/content/using/tasks.md`, "Reading the transcript").

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `acp-harness`: the runtime keeps tool call diffs within size limits and maps all tool kinds.
- `task-ui`: opened tool calls show diffs as unified line diffs with changed words emphasised; shortened and omitted diffs; edit calls without a diff.
- `demo-data`: the demo transcripts contain edit tool calls with diffs.

## Out of Scope

- Session replay built on the recorded edits (rebuilding a file's state from the diffs of a run): rejected, its value is unclear.
- Line numbers in the diff gutter: the stored texts of the Claude adapter's Edit are snippets without a position, so a number would be wrong; the location list above the block names the line where the harness knows it. Rejected for now.
- ACP v2 diffs and the `diffPatch` (git patch) extension of the Claude adapter: the runtime negotiates ACP v1 without that capability and gets standard diffs. Rejected for this change; ACP v2 support as a whole is backlog task DF-220.
- `terminal` tool call content, which the runtime still stores as an empty text block: backlog task DF-220 (ACP v2 agent-owned terminals; in v1 terminal content needs client terminal methods the runtime does not offer).
- A colour-vision palette for diffs (e.g. blue and orange instead of red and green): the diff colours sit behind their own tokens so a palette can replace them; the option itself is backlog task DF-224.
- A `fake-acp-agent` step for diff content: the end-to-end test writes its edit tool call into the transcript directly, as the tool call group test does. Rejected.

- TD-27 (container-backed tests cannot run on remote workers or in agent sandboxes), reported for `MODULE.bazel`: the change only reads `OPENCODE_VERSION` there and changes no test infrastructure. It stays; the container-backed tests of this change (`demo_seed`, e2e) run in CI.

## Impact

- Code: `factory-agent/src/transcript.rs` (content conversion, kind mapping, diff limits); `df-web/src/transcript/mod.rs` and `df-web/src/transcript/tool.rs` (diff model and blocks), `df-web/src/components/transcript.rs` (diff block component), `df-web/src/markdown.rs` (highlighting line by line, word emphasis), `df-web/styles/input.css` (line and word tints); `df-e2e/src/seed/demo/` (seed), `df-e2e/src/db.rs` (helper), `df-e2e/tests/transcript.rs` (e2e tests).
- Contract: `contract/proto/darkfactory/transcript/v1/transcript.proto`, one new field in `Diff`. Additive; stored events without it read as not shortened.
- Dependencies: `imara-diff` (0.2, new in `Cargo.lock`) becomes a dependency of `df-web`; `docs/architecture.md` names it.
- Storage: tool call events of edits grow by up to 128 KiB per diff and 1 MiB per event, well below the 16 MiB agent channel limit.
- Domain model: unchanged. No glossary term and no ADR is added or changed.
