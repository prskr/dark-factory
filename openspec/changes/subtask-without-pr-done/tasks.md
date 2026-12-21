## 1. Preparation

- [ ] 1.1 Run `cargo xtask tech-debt for --change openspec/changes/subtask-without-pr-done` and record each reported entry in `proposal.md` (What Changes or Out of scope, with the reason)
- [x] 1.2 Verify that `RunEnded.task_branch_pushed` is `true` only for an accepted push of the task branch, and that a rejected push leaves no accepted ref in `git_pushes`; correct the design if not (done in review: the flag is also `true` without a push, so the rule uses `git_pushes` only)

## 2. Transition rule (df-core)

- [ ] 2.1 Write failing unit tests in `crates/df-core/src/task_transition.rs` (next to the read-only subtask tests), one per scenario of "Subtask without a pull request" and the first of "Recorded pushes decide whether a branch was pushed": reviewer subtask completes without a push although the runtime reports `task_branch_pushed: true` (`completed`, no `EnqueuePrSync`, Completion and Done firsts, `CloseRequests`, one `NotifyParent(Completed)`), pushed in an earlier run (`in_review`), pushes in the ending run (`in_review` with `EnqueuePrSync { open: true }`), top-level task without a push, with and without a parent (`in_review`), subtask on an existing branch (`in_review`), message waiting (`queued`)
- [ ] 2.2 Add `top_level` (`true` in `new_task()`), `existing_branch` and `task_branch_ever_pushed` (`false`) to `TaskSnapshot` and the predicate `has_no_pull_request(&self)`; use it in `run_ended` for `done_at_once` and for skipping `EnqueuePrSync`
- [ ] 2.3 Update `crates/df-core/docs/task-transitions.md`: the diagram edge `running --> completed` and the paragraph on read-only subtasks, the effects table row

## 3. Snapshot loading (df-db)

- [ ] 3.1 Write failing `df-db` tests for a subtask with a writable workspace whose run ends `completed`: `completed` when no push of its branch exists or only rejected and `upstream-failed` ones; `in_review` when a push of an earlier run or of the ending run was accepted, when one is still `forwarding` or was marked `unknown`, when the forge accepted the task branch but refused another ref of the push, when the parent is a chat or a task of another project, and when the task is on an existing branch
- [ ] 3.2 Read `top_level`, `existing_branch` and `task_branch_ever_pushed` in `load_snapshot` (`crates/df-db/src/task_events.rs`) as design D3 says; regenerate `.sqlx/`
- [ ] 3.3 Write a `df-db` test for "Writable subtask without a push unblocks a done dependency" (dependent with kind `done` becomes `queued`)
- [ ] 3.4 Write a `df-db` test for "Writable child without a push done": the parent gets exactly one `task.child_ended` message with the summary and no PR link

## 4. Docs and domain model

- [x] 4.1 Update `product/GLOSSARY.md`: **Completion** and **Done** name a subtask without a pull request (read-only, or one on its own branch that was never pushed) instead of only a read-only subtask (done while planning)
- [ ] 4.2 Update `docs/content/using/delegation.md` (Done at once, one message), `docs/content/using/tasks.md` (status table, `completed` row; "What needs you"), `docs/content/architecture/agent-runs.md` (run end table and `complete_task` row); run `just docs-build`

## 5. Checks

- [ ] 5.1 `cargo nextest run -p df-core -p df-db` (container-backed `df-db` tests need a socket; state which could not run), `cargo clippy --all-targets --all-features -- -D warnings`, `openspec validate subtask-without-pr-done --strict`
