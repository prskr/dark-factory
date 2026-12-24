# Proposal

## Why

A subtask with a writable workspace that completes without ever pushing its branch, such as a reviewer or a research subtask created without `read_only`, becomes `in_review`. It has no pull request, so nothing ever makes it Done: no merge webhook names its branch, and its parent becoming Done does not touch its subtasks. It stays `in_review` until a board member marks it done by hand. Example: HOME-77, the reviewer of HOME-76, stayed `in_review` after PR #78 of HOME-76 was merged and HOME-76 became Done.

Read-only subtasks already avoid this: their Completion is Done at once (`task_transition.rs`, `run_ended`). This change gives the same rule to every subtask that cannot have a pull request.

## What Changes

- **Done at once for a subtask without a pull request:** when a run of a task whose parent is a task of the same project ends `completed`, the task has no PR, it works on its own `factory/task/<KEY>` branch, no run of it recorded a push of that branch (this run included, whatever the verdict — a refused push can have reached the forge and can leave a pending exception request), and no other task has it as base task (its branch is created and merged into through the forge, so no push of its runs records it), the task becomes `completed` (Done) instead of `in_review`. It gets exactly what a read-only subtask gets: Completion and Done in one transition, open requests closed with reason `task-completed`, dependents of both kinds notified, one `task.child_ended` message for the parent, no `pr.sync` job.
- **Unchanged:** a waiting message still makes the task `queued`; a cancelled task stays `cancelled`; a top-level task, which includes a writable subtask of a chat and a delegated task, still becomes `in_review` without a PR (pull-request-lifecycle scenario "Completed without a push"); a subtask whose branch was pushed still becomes `in_review` and waits for its PR; a writable subtask on an existing branch still becomes `in_review`.
- **`TaskSnapshot` learns what the rule needs:** new fields `top_level`, `existing_branch`, `task_branch_ever_pushed` and `is_base_task`, the third loaded from the pushes of the task's runs (`git_pushes`), the last from the tasks that name it as base task. The runtime's `task_branch_pushed` is not used for the rule: it is also `true` for a run that pushed nothing.
- **TD-153 fixed along the way:** `render_config` in `crates/df-core/src/harness/mistral_vibe.rs` serializes Vibe's `.vibe/config.toml` from a serde struct with the `toml` crate instead of `format!` and the hand-written `toml_string` escaper. The key-injection test stays; `docs/tech-debt/TD-153.md` is deleted. The rendered document is unchanged apart from formatting.

Out of scope:
- **Subtasks that are `in_review` without a PR today** (for example HOME-77): rejected; pre-MVP, a board member marks them done. No migration.
- **Subtasks that pushed but whose PR was never opened** (a branch pushed without commits ahead of its base, or a `pr.sync` job that gave up): they stay `in_review`, because their branch may hold work a human must see. A failing `pr.sync` (`invalid input: Validation Failed` on GitHub) is a separate bug: DF-237.
- **Closing a parent's subtasks when the parent becomes Done:** change `subtask-closing-and-deadlocks` (decided by the board on 2026-12-22); a subtask with an open PR stays open there.
- **Tech debt on `crates/df-db/` and `crates/df-core/`** that the run-end rule does not touch: TD-49, TD-76, TD-89, TD-92, TD-97, TD-139, TD-147, TD-150, TD-151, TD-152.
- **TD-154** (automatic deletion crosses projects): belongs to `project-links-delegation`, which creates the cross-project trees it concerns.

## Capabilities

### New Capabilities
None.

### Modified Capabilities
- `run-orchestration`: the run-end status mapping and the Done-at-once rule cover every subtask without a PR and without a pushed branch, not only read-only ones.
- `task-delegation`: the single `task.child_ended` message for Completion and Done applies to the same subtasks.
- `task-management`: the status vocabulary defines `completed` including the Done-at-once subtasks.

## Impact

- `crates/df-core`: `task_transition.rs`: the new `TaskSnapshot` fields, the condition of `done_at_once` and of the `EnqueuePrSync` effect in `run_ended`; tests next to the existing read-only subtask tests. `crates/df-core/docs/task-transitions.md`: the diagram edge and the paragraph on read-only subtasks. `src/harness/mistral_vibe.rs`: `render_config` serializes with `toml` (TD-153).
- `crates/df-db`: `task_events.rs` `load_snapshot` reads the new fields with checked queries over `tasks`, `runs` and `git_pushes`; `.sqlx/` regenerated.
- Docs: `docs/content/using/delegation.md`, `docs/content/using/tasks.md` (status table), `docs/content/architecture/agent-runs.md` (run end table).
- Domain model: glossary entries **Completion** and **Done** extended to a subtask that completes without a pull request and without a push (`product/GLOSSARY.md`). No ADR: the rule extends an existing one and is easy to reverse.
- Tech debt: TD-153 fixed (see What Changes); the other entries reported by `cargo xtask tech-debt for` are out of scope.
- `toml` moves from the dev-dependencies to the dependencies of `df-core` (already a workspace dependency, no new crate in the graph). No protobuf change, no configuration key.
