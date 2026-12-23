# Proposal

## Why

A subtask with a writable workspace that completes without ever pushing its branch, such as a reviewer or a research subtask created without `read_only`, becomes `in_review`. It has no pull request, so nothing ever makes it Done: no merge webhook names its branch, and its parent becoming Done does not touch its subtasks. It stays `in_review` until a board member marks it done by hand. Example: HOME-77, the reviewer of HOME-76, stayed `in_review` after PR #78 of HOME-76 was merged and HOME-76 became Done.

Read-only subtasks already avoid this: their Completion is Done at once (`task_transition.rs`, `run_ended`). This change gives the same rule to every subtask that cannot have a pull request.

## What Changes

- **Done at once for a subtask without a pull request:** when a run of a task whose parent is a task of the same project ends `completed`, the task has no PR, it works on its own `factory/task/<KEY>` branch, and no run of it pushed that branch (this run included; a push without a known result counts as pushed), the task becomes `completed` (Done) instead of `in_review`. It gets exactly what a read-only subtask gets: Completion and Done in one transition, open requests closed with reason `task-completed`, dependents of both kinds notified, one `task.child_ended` message for the parent, no `pr.sync` job.
- **Unchanged:** a waiting message still makes the task `queued`; a cancelled task stays `cancelled`; a top-level task, which includes a writable subtask of a chat and a delegated task, still becomes `in_review` without a PR (pull-request-lifecycle scenario "Completed without a push"); a subtask whose branch was pushed still becomes `in_review` and waits for its PR; a writable subtask on an existing branch still becomes `in_review`.
- **`TaskSnapshot` learns what the rule needs:** new fields `top_level`, `existing_branch` and `task_branch_ever_pushed`, the last one loaded from the pushes of the task's runs (`git_pushes`). The runtime's `task_branch_pushed` is not used for the rule: it is also `true` for a run that pushed nothing.

Out of scope:
- **Subtasks that are `in_review` without a PR today** (for example HOME-77): rejected; pre-MVP, a board member marks them done. No migration.
- **Subtasks that pushed but whose PR was never opened** (a branch pushed without commits ahead of its base, or a `pr.sync` job that gave up): they stay `in_review`, because their branch may hold work a human must see. A failing `pr.sync` (`invalid input: Validation Failed` on GitHub) is a separate bug: backlog (proposed at archive).
- **Closing a parent's subtasks when the parent becomes Done:** change `subtask-closing-and-deadlocks` (decided by the board on 2026-12-22); a subtask with an open PR stays open there.

## Capabilities

### New Capabilities
None.

### Modified Capabilities
- `run-orchestration`: the run-end status mapping and the Done-at-once rule cover every subtask without a PR and without a pushed branch, not only read-only ones.
- `task-delegation`: the single `task.child_ended` message for Completion and Done applies to the same subtasks.
- `task-management`: the status vocabulary defines `completed` including the Done-at-once subtasks.

## Impact

- `crates/df-core`: `task_transition.rs`: the new `TaskSnapshot` fields, the condition of `done_at_once` and of the `EnqueuePrSync` effect in `run_ended`; tests next to the existing read-only subtask tests. `crates/df-core/docs/task-transitions.md`: the diagram edge and the paragraph on read-only subtasks.
- `crates/df-db`: `task_events.rs` `load_snapshot` reads the new fields with checked queries over `tasks`, `runs` and `git_pushes`; `.sqlx/` regenerated.
- Docs: `docs/content/using/delegation.md`, `docs/content/using/tasks.md` (status table), `docs/content/architecture/agent-runs.md` (run end table).
- Domain model: glossary entries **Completion** and **Done** extended to a subtask that completes without a pull request and without a push (`product/GLOSSARY.md`). No ADR: the rule extends an existing one and is easy to reverse.
- Tech debt: `cargo xtask tech-debt for --change openspec/changes/subtask-without-pr-done` could not run while planning (Bash blocked in the planning session); a task runs it first and records the result here.
- No new dependency, no protobuf change, no configuration key.
