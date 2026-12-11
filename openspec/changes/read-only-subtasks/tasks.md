# Tasks

Requires `read-only-workspace-emptydir` to be merged first. Container-backed tests (`df_test_postgres`) need a container socket; see `AGENTS.md`. Every task writes its tests first and names each test after the behavior it checks; the spec scenario a test covers is cited in its doc comment.

## 1. Contract

- [ ] 1.1 Add `string diff_base_branch` to `Workspace` in `agent.proto` with the comment of design D2. Assign the final number: the next free number of `Workspace` at implementation time, checked against its `reserved` entries. Replace the placeholder `<n1>` in `design.md` D2 and `proposal.md`. Verify with `cargo build -p df-proto`.
- [ ] 1.2 In `contract/mcp/factory-tools.v2.json`: add `read_only` (boolean) to `create_task` with a description that names no single purpose (needs `base_task`; no branch, no PR; pushes rejected; results through comments on the base task's PR, artifacts and `complete_task`; children may be writable; recommend `depends_on` of kind `completion` when the base task's result is needed). Say in `comment_on_pull_request` and `read_pull_request_feedback` that a read-only subtask acts on its base task's PR. Verify with the tool schema tests (`cargo test -p df-agent-channel tool_`).

## 2. Database (`df-db`)

- [ ] 2.1 Write failing migration tests, then add the migration of design D1: drop the `CHECK (read_only_workspace = (kind = 'chat'))` of `read-only-workspace-emptydir`, add `CHECK (kind <> 'chat' OR read_only_workspace)`, `CHECK (kind = 'chat' OR NOT read_only_workspace OR base_task_id IS NOT NULL)` and `CHECK (NOT read_only_workspace OR task_branch = '')`. Tests: a read-only subtask with base task and empty branch is accepted; one without base task, one with a branch, and a writable chat are rejected. Verify with `cargo test -p df-db migrations`.
- [ ] 2.2 Write failing tests, then add `read_only` to the creation input of `create_task_on` (`NewTask` or `TaskPlacement`): it sets `read_only_workspace`, stores an empty task branch and rejects `read_only` without base task. Extend the base-task check to reject a base task with a read-only workspace (`DbError::InvalidBaseTask`). Tests, one per scenario: `task-management` "Read-only subtask" and "Task"; `task-tree` "Read-only subtask as base task" and "Read-only subtask on the caller's own branch"; `task-branches` "Base task's branch stays free" (a task created on the base task's branch after the base task is cancelled); a chat as base task is still rejected. Regenerate `.sqlx/`. Verify with `cargo test -p df-db tasks`.
- [ ] 2.3 Write failing tests, then map run end `completed` to task status `completed` for tasks of kind `task` with a read-only workspace, keeping the undelivered-prompt, human-status and cancelled rules. Tests for `run-orchestration` "Run end of a read-only subtask" ("Read-only subtask completed", "Completed with an undelivered message", "Turn ended without completion") and `task-delegation` "Read-only child completes once" ("Read-only child done": exactly one `task.child_ended` message with the summary and no PR link; "Look again": a message reopens the Done child to `queued` and the next completion queues a second message). Verify with `cargo test -p df-db runs` and `cargo test -p df-agent-channel run_report`.

## 3. Control plane (`df-agent-channel`, `df-orchestrator`, `df-gateway-control`)

- [ ] 3.1 Write failing tests, then accept `read_only` in `create_task` (`crates/df-agent-channel/src/tools/delegation.rs`), pass it to `create_task_on`. Tests for `factory-tools` "create_task for a read-only subtask" ("Review subtask", "Research subtask", "Without a base task", "Default"), `read_only` + `branch` (existing error), and `task-tree` "Read-only subtask delegates a fix" (a writable child of a read-only subtask with its own task branch). Verify with `cargo test -p df-agent-channel delegation`.
- [ ] 3.2 Write a test in `crates/df-gateway-control/src/snapshot.rs`: a run of a task of kind `task` (key `DF-21`) with `read_only: true` gets a read-only route without task and WIP branch. No code change is expected (design D3); the test fails if the route is built from the key. Verify with `cargo test -p df-gateway-control snapshot`.
- [ ] 3.3 Write failing tests, then add the tool set choice of design D7 (`Chat`, `ReadOnlyTask`, `Task`) in `assign.rs` and use it in `build_assign` and in the "not available" check of `crates/df-agent-channel/src/tools.rs`. Tests for `factory-tools` "Tools of a read-only subtask" ("Tools listed", "Update a PR", "Merge a subtask PR"); chat and task tool lists unchanged. Verify with `cargo test -p df-agent-channel assign` and `cargo test -p df-agent-channel tools`.
- [ ] 3.4 Write failing tests, then add `READ_ONLY_TASK_INSTRUCTIONS` (design D7) and `diff_base_branch` to `build_assign`: the effective base branch of the base task (add `RunContext::diff_base_branch()` in `df-orchestrator`, loaded with the run context). Tests for `run-orchestration` "Assign for read-only subtask runs" ("Assign for DF-21", "Base task done"; a chat run has an empty `diff_base_branch`) and "Read-only subtask instructions" ("Instructions of DF-21", including that the text doesn't contain "review"). Verify with `cargo test -p df-agent-channel assign` and `cargo test -p df-orchestrator run_context`.
- [ ] 3.5 Write failing tests, then let `read_pull_request_feedback` and `comment_on_pull_request` resolve the base task's PR for a read-only subtask (design D6), with the fake forge. Tests for `factory-tools` "Pull request of a read-only subtask" ("Comment on the base task's PR", "Reply in a review thread", "Earlier feedback on a second run", "Base task without a PR"); the feedback cursor is stored on the read-only subtask. Verify with `cargo test -p df-agent-channel feedback`.
- [ ] 3.6 Write failing tests, then skip PR opening, ready update and summary comment for read-only subtasks in the PR job (`crates/df-orchestrator/src/pr.rs`, design D5), with the fake forge. Tests for `pull-request-lifecycle` "No pull request for a read-only subtask" ("Read-only subtask completed": no forge call; "Push report": no PR opened). Verify with `cargo test -p df-orchestrator pr`.
- [ ] 3.7 Write failing scheduler tests for `run-orchestration` "Read-only subtasks run in task slots" ("Chat slots full", "Task slots full"): a read-only subtask starts in a free task slot while chat slots are full, and waits while task slots are full. No code change is expected (kind `task`); the tests fail if the slot choice follows the read-only property. Verify with `cargo test -p df-orchestrator scheduler`.
- [ ] 3.8 Write a failing session test with `tokio::time::pause()` for "Message within the keep-alive window": a message 5 minutes after a turn of a read-only subtask is sent on the same run, and the run gets no new `Assign`. Verify with `cargo test -p df-agent-channel session`.

## 4. Runtime (`factory-agent`)

- [ ] 4.1 Write failing tests with a local bare repository, then emit the `workspace.read_only_checkout` info notice after `prepare_read_only` when `diff_base_branch` is non-empty (design D2): checked-out branch, full HEAD SHA, diff base and merge base (left out when there is none). Tests for `workspace-lifecycle` "Read-only subtask checkout" ("First run": detached at the branch head, `git merge-base HEAD origin/main` succeeds, `git rev-parse --is-shallow-repository` is `false`; "New run after new commits": a second prepare after a new commit checks out the new head; "Base task on an existing branch") and "Checked-out commit recorded" ("Notice per run"; "Chat": no notice for an empty `diff_base_branch`). Verify with `cargo test -p factory-agent workspace`.

## 5. Web (`df-web`)

- [ ] 5.1 Write a failing router test, then answer `POST /tasks/{key}/reset-workspace` with 409 for a task with a read-only workspace, without an audit entry (`task-management` "Reset request for a read-only subtask"). Verify with `cargo test -p df-web reset_workspace`.
- [ ] 5.2 Write failing router tests, then show the "Read-only subtask" marker next to the base task link in the Overview tab (`task-ui` "Read-only marker": "Read-only subtask", "Writable task"). Verify with `cargo test -p df-web task_page`.
- [ ] 5.3 Write a router test for `task-ui` "Composer": the rendered options menu of the new-task composer has the issue and branch options and no read-only option, and a task created through the composer has a writable workspace. Verify with `cargo test -p df-web composer`.

## 6. End-to-end (`crates/df-e2e`, skill `e2e`)

One test per behavior, each with the fake agent and its own project:

- [ ] 6.1 `read_only_subtask_push_is_rejected`: a read-only subtask commits and pushes; git reports `df:read-only` and Forgejo has no branch for it (`task-branches` "Branches after two runs").
- [ ] 6.2 `read_only_subtask_comments_on_base_task_pr`: the subtask's `comment_on_pull_request` lands on the base task's PR in Forgejo (`factory-tools` "Comment on the base task's PR").
- [ ] 6.3 `read_only_subtask_is_done_on_completion`: after `complete_task` the subtask is Done in the UI and the parent's transcript has exactly one child-ended message for it (`task-delegation` "Read-only child done").
- [ ] 6.4 `read_only_subtask_sees_new_head_after_message`: the base task pushes a new commit, the parent sends a message, and the new run's `workspace.read_only_checkout` notice in the UI names the new SHA (`workspace-lifecycle` "New run after new commits", "Notice per run").
- [ ] 6.5 Verify with `just e2e-local`.

## 7. Glossary and docs

- [ ] 7.1 In `product/GLOSSARY.md` (skill `domain-modeling`): add **Read-only subtask** (a subtask that works in a read-only checkout of its base task's branch, holds no branch and gets no pull request; _Avoid_: review task, read-only task); amend **Completion** and **Done** so a read-only subtask is Done at its Completion.
- [ ] 7.2 Update the published docs and verify with `just docs-build`:
  - `docs/content/using/delegation.md`: a "Read-only subtasks" section: `create_task` with `base_task` and `read_only`, uses (review, research, analysis), what the agent can and can't do, Done on completion, a message starts a new run on the new head, a message within the keep-alive window doesn't, writable children;
  - `docs/content/using/build-a-feature.md`: the reviewer step uses a read-only subtask;
  - `docs/content/using/tasks.md`: status of a read-only subtask after completion, the Overview marker, no reset workspace;
  - `docs/content/security/git-proxy.md`: read-only subtasks next to chats for `df:read-only`;
  - `docs/content/architecture/agent-runs.md`: the read-only subtask checkout and `diff_base_branch`;
  - `crates/factory-agent/docs/configuration.md`: `Workspace.diff_base_branch` and the notice `workspace.read_only_checkout`.
- [ ] 7.3 Run `cargo clippy --all-targets --all-features -- -D warnings`, `cargo machete`, `cargo xtask check-file-length`, `cargo xtask tech-debt for --change openspec/changes/read-only-subtasks` and `openspec validate read-only-subtasks --strict`.
