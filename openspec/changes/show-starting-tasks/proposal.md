# Proposal

## Why

Peter Kurfer reports tasks and chats that are shown as "running" although the last message in the transcript says that the pod was deleted.

The stored status is correct, but it says too little. A task becomes `running` when its run is created, before a pod exists. If no new pod can start, the task restarts three times and then fails. With the default settings this takes about 42 minutes. For 30 of them the page says "running", and the last message stays "Sandbox lost: sandbox is gone: pod deleted", because a restart that never connects writes nothing.

**Assumption:** this is what happened to Peter's tasks. It follows from the code; nobody has looked at one of these tasks yet (task 1.1). A page that no longer gets live updates looks similar. That is a separate bug and not part of this change.

## What Changes

- **"starting" instead of "running"** until the run begins its first turn, in the look of `queued`, wherever the web UI shows the status of a task or chat. This holds for every start, not only after a failure.
- **"Now" explains a restart**, for example "Starting again · sandbox lost · attempt 2 of 4".
- **Every failed restart leaves a line in the transcript**, for example "Runtime did not connect: the sandbox did not connect within 600 s". The exception is a run that found no capacity: it is tried again without a limit and would fill the transcript. "Now" shows that wait already.
- **An old status line is no longer shown as current.** It is cleared when a run starts and when a run fails.
- **The chat page shows the resume time and its reason** in "Now", like the task page.

There is no new task status: "starting" is derived from the state of the run. Filters, counters, actions and lifecycle events treat the task as `running`, as today.

## Out of Scope

- **Faster recovery from a lost node:** backlog (proposed at archive). The design has a short finding ("What a lost node does to the retry").
- **Notices for runs that ended before this change:** rejected. The run list shows how they ended.
- **"Starting again" in the rows of the task list and the chat list:** rejected. The badge "starting" is enough there.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `task-ui`: "starting", the text of "Now" for a restart, the status cue of a row.
- `chat-ui`: the badge of a chat, "Now" in the Overview.
- `transcript-storage`: which run ends write the `run.ended` notice.
- `task-management`: when the status line is cleared.

`run-orchestration` stays as it is: when a run starts, when it is resumed and which status the task gets do not change.

## Impact

- **Code:** `crates/df-core/src/domain.rs`, `crates/df-core/src/task_transition.rs`; `crates/df-db/src/transcript.rs`, `crates/df-db/src/task_events.rs`, `crates/df-db/src/task_views.rs`, `crates/df-db/src/chat_views.rs`; `crates/df-web/src/components/badges.rs`, `crates/df-web/src/task_pages/`, `crates/df-web/src/chat_pages.rs`, `crates/df-web/src/chat_pages/view.rs`, `crates/df-web/src/sse.rs`.
- **No** migration, setting, protobuf change, lifecycle event or new dependency.
- **Docs:** `docs/content/using/tasks.md`, `docs/content/using/chats.md`, `docs/content/architecture/agent-runs.md`; `crates/df-core/docs/task-transitions.md`, `docs/design-system.md`.
- **Design:** PenPot gets one badge variant and one board (design D8).
- **Domain model:** new glossary terms **Starting** and **Infrastructure failure**; **Notice** changed. No ADR: the decisions are easy to reverse.
- **Tech debt** (`cargo xtask tech-debt for --change openspec/changes/show-starting-tasks`, run on 2026-12-28; every entry stays):
  - TD-92, TD-150, TD-151 (the continuation summary, `crates/df-db/src/transcript.rs`): out of scope. This change edits only the run-end notice in that file.
  - TD-155 (the delete and Keep dialogs have no browser test, `crates/df-web/src/task_pages/`): out of scope. This change does not touch the dialogs.
  - TD-122, TD-148 (missing browser test of the Artifacts tab, contrast of code themes, `crates/df-e2e`): out of scope. This change only adjusts e2e tests that expect "running" at a start.
  - TD-157 (a parent and its subtask can start in the same pass, `crates/df-db/src/runs.rs`): out of scope. This change does not edit that file.

### Relation to other changes

- **`lazy-tool-call-content`** (PR #696) changes how `crates/df-web/src/sse.rs` renders transcript rows. This change edits `rendered_regions` in the same file. No common requirement; either order works.
- **PR #700** (long project list on the chats page) changes the project list in `crates/df-web/src/chat_pages/view.rs`. This change edits the badges and the Overview in the same file. Either order works.
- **`wake-parent-on-stopped-subtask`** and **`cancel-subtask-tool`** (not built) change other arms of `crates/df-core/src/task_transition.rs`. No common requirement; either order works.
