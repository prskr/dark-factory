# Proposal

## Why

An agent that only has to look at another task's work, for example a reviewer, gets a writable workspace, a task branch and a prompt that says "don't commit". The rule is only in the prompt: the QA persona (Grace Hopper) asked several times for "exceptions to the no-commit rule". With a read-only subtask, the platform enforces it: the gateway rejects every push, and every run starts from a fresh checkout of the base task's branch.

Reviews are the first use, not the only one: a read-only subtask can also research, analyse or test another task's work. Nothing in this change ties it to reviews.

This change builds on `read-only-workspace-emptydir`. That change adds the task property `read_only_workspace`, runs such tasks on an `emptyDir` with a restored harness session, and lets the gateway, `Assign` and the volume choice follow the property. Today only chats set it. This change lets `create_task` set it for subtasks and reuses that mechanism unchanged.

## What Changes

- **`create_task` argument `read_only`** (optional boolean, default false). `read_only: true` requires `base_task`; without it the call fails. The new task has kind `task` and the read-only workspace property set. Only agents create read-only subtasks; the new-task composer has no read-only option.
- **Base task rules**: a read-only subtask can't be the base task of another task (same rule as for chats). A read-only subtask can have writable children, as a chat can.
- **Checkout**: the run checks out the base task's branch, detached, freshly fetched at every run start. Only when the base task is Done through a merged PR does it check out the branch the work was merged into. A base task marked Done without a merge keeps its own branch, unlike the `task-tree` rule for writable tasks. No shallow clone: the blobless clone of `read-only-workspace-emptydir` stays, so `git diff <base>...HEAD`, `merge-base`, `log` and `blame` work; older file contents are fetched on demand through the gateway. `Assign.workspace` gets a new field `diff_base_branch` (the base task's own base branch). With it the runtime writes a notice `workspace.read_only_checkout` into the transcript: checked-out branch, commit SHA, diff base and merge base.
- **Gateway**: rejects every push of a read-only subtask through the read-only property. No gateway code change.
- **No branch, no PR of its own**: a read-only subtask holds no task branch and no WIP branch, and the control plane never opens a PR for it. It reports through `comment_on_pull_request` and `read_pull_request_feedback` on the **base task's** PR, through artifacts and through `complete_task`.
- **Lifecycle**: a run of a read-only subtask that ends `completed` makes the task Done (`completed`), not `in_review`. The run end counts as both Completion and Done, so dependents of both kinds start. Its parent receives one `task.child_ended` message; the existing exclusions (finished child, final parent) stay. A message (for example "please look again" through `send_message`) reopens it as for any Done task, and the next run checks out the new head.
- **Run slots**: read-only subtasks are tasks: they count against `runs.maxConcurrent` and use the task keep-alive window, not the chat slots. A message within the keep-alive window continues the run on its old checkout; the instructions tell the agent to fetch again.
- **Tools**: the full task tool set minus `update_pull_request` and `merge_subtask_pr`. A call to one of them returns a tool error.
- **Instructions**: the control plane appends fixed read-only instructions to the persona's system prompt: the checkout is read-only, the checked-out branch and the diff base, how to report. They don't assume a purpose; the task's prompt says what to do.
- **Reset workspace**: `POST /tasks/{key}/reset-workspace` answers 409 for a task with a read-only workspace (`read-only-workspace-emptydir` hides the action; read-only subtasks are served by the task pages, chats are not).
- **Task page**: the Overview tab shows a "Read-only subtask" marker next to the base task link.
- **Docs**: delegation how-to, factory tools reference, task lifecycle, Git proxy security page.

Out of scope:
- **Persona default** ("this persona's tasks are always read-only"): DF-29 ("Full permission model"), as part of per-persona permissions.
- **Read-only option in the new-task composer** (decided 2026-12-11: not in this change): backlog (proposed at archive).
- **Read-only tasks without a base task** (decided 2026-12-11: not for now; a chat covers analysis on the project's base branch): backlog (proposed at archive).
- **Fresh checkout for a message within the keep-alive window** (decided 2026-12-11: accepted as is): rejected.
- **Automatic PR comment with the completion summary on the base task's PR**: rejected; the agent posts its own comments, the summary goes to the parent.
- **Fetching only the checked-out branch and its base**: rejected for now (design D4); revisit with the large-repository measurement of `read-only-workspace-emptydir`.
- **A file-system write block** in the checkout: rejected, as in `read-only-workspace-emptydir`; the gateway and the fresh checkout keep it read-only.

Tech debt (`cargo xtask tech-debt for --change`, and the files the tasks touch):
- TD-3 (diverged workspace pushes on every turn, `crates/factory-agent/src/workspace.rs`): out of scope. It concerns writable workspaces; a read-only workspace never pushes.
- TD-49 (flow reasons as string literals, `crates/df-gateway-control/src/snapshot.rs`): out of scope. This change adds a test there, no reason or scope.
- TD-84 (`request_approval` copies `ask_question`, `crates/df-agent-channel/src/tools.rs`): out of scope. This change touches only the tool filter.
- TD-116 (`tasks.rs` and `task_events.rs` depend on each other, `crates/df-db/src/tasks.rs`): out of scope. This change touches task creation, not the event applier.
- TD-141 (unknown persona model hangs the run, `crates/df-agent-channel/src/assign.rs`): out of scope. This change adds fields to `build_assign`, not model resolution.

## Capabilities

### New Capabilities
None.

### Modified Capabilities
- `factory-tools`: `create_task` takes `read_only`; tools of a read-only subtask; the PR tools act on the base task's PR.
- `task-tree`: a read-only subtask needs a base task and can't be one.
- `task-branches`: a read-only subtask holds no branch.
- `task-management`: the read-only workspace property is also true for read-only subtasks (modifies the requirement of `read-only-workspace-emptydir`); reset workspace rejected for them.
- `workspace-lifecycle`: the read-only subtask checkout and the `workspace.read_only_checkout` notice.
- `pull-request-lifecycle`: no automatic PR actions for a read-only subtask; its own comments on the base task's PR stay allowed.
- `run-orchestration`: Assign of a read-only subtask (tools, instructions, `diff_base_branch`); run end `completed` → Done.
- `task-delegation`: one child-ended message when a read-only child completes.
- `task-ui`: read-only marker on the task page.

`git-proxy` and `chats` are unchanged: "Read-only runs can't push" and the chat requirements of `read-only-workspace-emptydir` already cover read-only subtasks.

## Impact

- Depends on `read-only-workspace-emptydir`. Implement after it is merged; its `task-management` delta must be archived before this one.
- Glossary (`product/GLOSSARY.md`): new term **Read-only subtask**; **Done** and **Completion** change (a read-only subtask is Done at its Completion and doesn't wait for review). No ADR changes.
- `contract/mcp/factory-tools.v2.json`: `read_only` on `create_task`; descriptions of `create_task`, `comment_on_pull_request`, `read_pull_request_feedback`.
- `contract/proto` (`agent.proto`): `Workspace.diff_base_branch = <n1>` (final number set at implementation).
- `crates/df-db`: migration relaxing the `CHECK` on `tasks.read_only_workspace`; `create_task_on` sets it; base task check rejects read-only tasks; run end maps `completed` → `completed` for read-only subtasks; `.sqlx/`.
- `crates/df-agent-channel`: `create_task` argument, tool filter, read-only instructions, `diff_base_branch` in `Assign`, PR tools resolve the base task's PR.
- `crates/df-orchestrator`: no PR job for read-only subtasks; the effective base branch of the base task for `diff_base_branch`.
- `crates/factory-agent`: the `workspace.read_only_checkout` notice.
- `crates/df-web`: 409 on reset workspace; read-only marker in the Overview tab.
- `crates/df-e2e`: one test per new behavior (see `tasks.md`).
