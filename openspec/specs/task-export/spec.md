# task-export Specification

## Purpose

Lets a board member download one task or chat as a self-describing, mostly human-readable archive, for example before deleting it. Best effort: the format is versioned, but no import is promised.

## Requirements

### Requirement: Export of one task
A board member SHALL be able to download any task or chat that is not deleted as one zip archive named `<KEY>.zip`. The archive SHALL contain only that task, not its subtasks or other related tasks.

#### Scenario: Export a completed task
- **WHEN** a board member exports `DF-1`
- **THEN** the browser downloads `DF-1.zip` with the content of `DF-1` only

#### Scenario: Export of a deleted task
- **WHEN** a board member requests the export of deleted `DF-2`
- **THEN** the request is rejected because the content was removed

### Requirement: Archive layout
The archive SHALL contain a top-level directory `<KEY>/` with `manifest.json`, `transcript.jsonl`, `conversation.md`, the artifacts under `artifacts/<name>`, and the binary blobs the transcript refers to under `blobs/<sha256>`.

#### Scenario: Task with an image artifact and a pasted screenshot
- **WHEN** `DF-1` has the artifacts `findings.md` and `chart.png` and a screenshot in its transcript
- **THEN** the archive holds `DF-1/artifacts/findings.md`, `DF-1/artifacts/chart.png` and `DF-1/blobs/<sha256>` for the screenshot

### Requirement: Manifest
`manifest.json` SHALL hold the export format name and version, the export time and exporting board member, and the task's key, kind, title, description, persona, project, status, creation and close times, parent key, PR link, and per run its number, outcome, start and end time and usage per model.

#### Scenario: Manifest of a task with two runs
- **WHEN** `DF-1` with runs 1 and 2 and PR #42 is exported
- **THEN** `manifest.json` names format version 1, `DF-1`, its title, PR #42 and both runs with their outcomes

### Requirement: Transcript as JSONL
`transcript.jsonl` SHALL hold one line per transcript item in id order, with the item's id, run number, turn id, revision, kind, state, time, schema version and the stored canonical JSON payload unchanged. It SHALL hold every item whose id is at most the highest item id stored when the export started, each in its state when it is read; that state MAY be later than at the start. Items added while the export runs MAY be missing.

#### Scenario: Items of a running task
- **WHEN** a board member exports `DF-3` while its run streams a message and finishes a tool call that existed when the export started
- **THEN** the file holds every item that existed when the export started, in id order, including the message and the tool call in the state read, and no item added later

#### Scenario: Closed task exported complete
- **WHEN** a board member exports `DF-1`, whose last run ended
- **THEN** the file holds every transcript item of `DF-1`

### Requirement: Export survives a deletion
An export that started before its task was deleted SHALL complete with the full content. If content it needs is missing, the export SHALL abort so that the download is visibly broken, never a valid but incomplete archive.

#### Scenario: Deleted while the download runs
- **WHEN** a board member exports `DF-1` and another board member deletes `DF-1` while the download runs
- **THEN** the downloaded `DF-1.zip` is complete

#### Scenario: Content gone during export
- **WHEN** an artifact the export lists cannot be read anymore while the export runs
- **THEN** the download ends with an error and the archive has no central directory

#### Scenario: Slow download
- **WHEN** a board member exports `DF-1`, `DF-1` is deleted meanwhile, and the download takes 40 minutes
- **THEN** the content of `DF-1` is not purged before the download ends and the archive is complete

#### Scenario: Blob missing from the store
- **WHEN** a transcript item of `DF-1` refers to an image whose blob is not stored
- **THEN** the export ends with an error instead of writing an archive without that image

#### Scenario: Description cleared by a deletion
- **WHEN** `DF-1` is deleted right after its export started
- **THEN** `manifest.json` holds the description `DF-1` had when the export started

### Requirement: Readable conversation
`conversation.md` SHALL list the user message items (visible text) and agent message items of the task in order, grouped by run, each with author and time; interrupted items SHALL be marked "(interrupted)". Hidden user content (for example wake-up messages), thoughts, tool calls and other items SHALL NOT be rendered there; they are in `transcript.jsonl`.

#### Scenario: Read without tools
- **WHEN** a board member opens `DF-1/conversation.md` from the archive
- **THEN** it shows "Run 1", the first prompt with its author and the agent's replies as text

#### Scenario: Wake-up message
- **WHEN** `DF-1` was woken by a forge event with a hidden wake-up message
- **THEN** `conversation.md` does not show the hidden text and `transcript.jsonl` holds its item

#### Scenario: Interrupted reply and thought
- **WHEN** run 1 of `DF-1` ended with an interrupted agent message after a thought
- **THEN** `conversation.md` shows the message text marked "(interrupted)" and not the thought

### Requirement: Streamed export
The export SHALL be streamed to the client while it is built, with memory use independent of the transcript size.

#### Scenario: Large transcript
- **WHEN** a board member exports a task with 200,000 transcript items
- **THEN** the download starts before the whole transcript is read and the control plane holds at most one page of items and one artifact or blob in memory per export

### Requirement: Export warning
The UI SHALL say before the download that the export contains everything the transcript and artifacts contain, including secrets that were pasted or printed, and that no import is promised.

#### Scenario: Export dialog
- **WHEN** a board member clicks Export on `DF-1`
- **THEN** a note says the archive may contain secrets from the transcript and that it cannot be imported

### Requirement: Export audit
Each export SHALL write an audit entry `task.export` with the task key, kind and project, the exporting board member and the format version, when the export starts.

#### Scenario: Export audited
- **WHEN** a board member exports `DF-1`
- **THEN** an audit entry `task.export` names the board member and `DF-1`
