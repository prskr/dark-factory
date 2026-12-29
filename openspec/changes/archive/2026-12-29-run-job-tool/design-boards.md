# Design boards: run-job-tool

- Status: none needed (every UI point reuses an existing component with new text)
- Tokens added: none
- Components added or changed: none

## Boards

| Board (page / name) | Route | Data | Viewport |
|---|---|---|---|

## Decisions the specs don't carry

- Run badge (`run_card` in `crates/df-web/src/task_pages/view.rs`): the existing `tone_badge`, with the readable label of `task-ui` "Run state labels" in place of `run.state.as_str()`. `awaiting_job` takes `Tone::Running`; every other tone stays.
- Interrupt: `interruptible()` already returns true only for `running`, so `awaiting_job` shows the Send button.
- `job.ended` message: the existing system-principal message style, author "Job" from the `system_reason` name table in `crates/df-core/src/domain.rs` (precedent: `push.rejected` → "Push check").
- `job.killed` and `job.ended` notices: the existing notice rendering, no new style.
