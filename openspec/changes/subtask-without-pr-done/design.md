# Design

## Context

`run_ended` in `crates/df-core/src/task_transition.rs` maps a run end with outcome `completed` to `in_review`. Since the read-only subtasks change, it makes a read-only subtask (`TaskSnapshot::is_read_only_subtask`) `completed` at once (`done_at_once`): Completion and Done firsts, requests closed with `task-completed`, one `task.child_ended` message, no `EnqueuePrSync`. A writable subtask that never pushes (a reviewer or researcher created without `read_only`) gets none of this: it becomes `in_review` with no PR, and only a board member can make it Done.

`TaskSnapshot` already has `pr: PrState` and `has_parent`. `has_parent` is also `true` for a subtask of a chat and a delegated task, which are top-level tasks (`product/GLOSSARY.md`).

`RunEnded.task_branch_pushed` is no evidence of a push: it says that HEAD equals the last commit known to be on the remote. The runtime starts with HEAD as that commit after a clean prepare (`record_initial_pushed_sha` in `crates/factory-agent/src/runner.rs`), so a reviewer that commits nothing reports `true`.

The evidence is `git_pushes` (refs with verdict per ref). The gateway stores every push as `forwarding` before anything reaches the forge ("Every push is recorded"), so the pushes of the ending run are there when its run end is handled. The final verdict can arrive later or get lost; the ref then stays `forwarding`.

## Goals / Non-Goals

**Goals:**
- A subtask whose run ends `completed` and that cannot have a pull request becomes Done in the same way a read-only subtask does.

**Non-Goals:**
- Fixing subtasks already stuck in `in_review`: rejected (pre-MVP, mark done by hand).
- Subtasks that pushed but have no PR (no commits ahead of base, or a `pr.sync` job that gave up): they stay `in_review`. The failing `pr.sync` is a separate bug: backlog (proposed at archive).
- Subtasks on an existing branch without a PR: they stay `in_review` (D1).
- Completing a parent's open subtasks when the parent becomes Done: rejected.

## Decisions

### D1: "Never pushed" decides, not "no PR"

A subtask without a PR can still have a pushed branch whose PR is about to open (a pending `pr.sync` job) or failed to open. Completing it would hide work that waits for review. A subtask whose branch was never pushed has nothing a PR could show, so it is safe to call it Done. The rule: kind `task`, `!top_level`, `pr == PrState::None`, `!existing_branch` and `!task_branch_ever_pushed`. A pending PR job that opens a PR for a pushed branch implies a push, so the rule needs no outbox lookup.

- `top_level`: no parent, a chat as parent, or a parent in another project. A human reviews these tasks, so they stay `in_review`.
- `existing_branch`: the task started on an existing branch, which can hold commits of others that no PR shows. It stays `in_review`, whether or not the task pushed.
- `task_branch_ever_pushed`: a push of the task branch by any run of the task, the ending one included, was accepted or has no final verdict yet. An unknown result counts as pushed, so a late verdict never hides work.

Alternative rejected: "no PR and no pending `pr.sync` job with `open`" (the "Needs you" rule). It completes a subtask whose `pr.sync` gave up, with commits on its branch.

Alternative rejected: record at prepare time whether the remote had the task branch. A `factory/task/<KEY>` branch reaches the remote only through the task's own pushes, and a task on another branch is known from its row (`TaskRow::on_existing_branch`).

### D2: One predicate for both kinds

`TaskSnapshot` gets `top_level`, `existing_branch` and `task_branch_ever_pushed` (all `bool`) and a method `has_no_pull_request(&self) -> bool` (read-only subtask, or the rule of D1). `run_ended` uses it where it uses `is_read_only_subtask` today: for `done_at_once` and to skip `EnqueuePrSync`. A read-only subtask keeps its current behavior, also below a chat, as it has no branch and no PR. `new_task()` sets `top_level` to `true` and the other two to `false`. `has_parent` stays: it decides whether the parent's page is notified.

### D3: Loading the fields

`df_db::task_events::load_snapshot` reads `top_level` with a left join of the parent (`FOR UPDATE OF` the task only) and derives `existing_branch` from `tasks.branch` and the key, as `TaskRow::on_existing_branch` does. It reads `task_branch_ever_pushed` with one checked `query_scalar!`: an `EXISTS` over `git_pushes` joined to `runs` of the task, with a ref named `'refs/heads/' || tasks.branch` whose own verdict is `accepted` or `forwarding`. It checks the ref's verdict, not the push's: a push is `upstream-failed` as a whole when the forge refused another ref, and `mark_stale_forwarding` sets only the push to `unknown`. An empty `tasks.branch` (read-only subtask) gives `false`. `.sqlx/` is regenerated.

## Risks / Trade-offs

- A writable subtask that made commits but never pushed them (its workspace was lost) becomes Done. → Its commits were never visible to anyone, so `in_review` would not have shown them either; the completion summary still reaches the parent.
- The parent learns "completed" for a reviewer, where before it heard "completed" and later nothing. → No change to the message text; one message, as for read-only children.
