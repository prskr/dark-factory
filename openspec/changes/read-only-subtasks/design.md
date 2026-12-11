# Design

## Context

State after `read-only-workspace-emptydir`, which this change requires:

- **Read-only property**: `tasks.read_only_workspace` with `CHECK (read_only_workspace = (kind = 'chat'))`; its design D1 says the follow-up relaxes it. The gateway route (`crates/df-gateway-control/src/snapshot.rs`, `GitRoute.read_only` from `ActiveRun.read_only`), `Assign.workspace.read_only`, the `emptyDir` data volume and the session state restore follow the property. Chat-only behavior (tool subset `CHAT_TOOLS`, `CHAT_INSTRUCTIONS`, archiving, chat slots, chat keep-alive) stays on the kind.
- **Read-only prepare** (`prepare_read_only`, `crates/factory-agent/src/workspace.rs`): blobless clone (`--filter=blob:none --no-checkout`, all branches) or `git fetch origin`, then `checkout --force --detach origin/<base_branch>`, `reset --hard`, `clean -fdx`, hidden paths. It pushes nothing. On an `emptyDir` every new pod clones.
- **Base task** (`task-tree`): `create_task` takes `base_task`; `tasks.base_task_id`. A task's effective base branch is its base task's task branch, or the base task's own effective base branch once the base task is Done (`RunContext::base_branch()`). `Assign.workspace.base_branch` and the Git route use it. Before a run of a task whose base task is not Done, the control plane creates the base task's branch from its own base if it is missing. Chats can't be base tasks (`DbError::InvalidBaseTask`).
- So a read-only task with a base task already checks out the base task's branch with today's `prepare_read_only`: `origin/<base_branch>` **is** that branch. No checkout code changes.
- **Tools**: `crates/df-agent-channel/src/tools.rs` filters by `rc.is_chat()` against `CHAT_TOOLS`; tasks get all of `factory-tools.v2.json`. `read_pull_request_feedback` and `comment_on_pull_request` act on "the task's pull request" and fail with "no pull request opened yet" without one.
- **Run end** (`record_run_report`): `completed` → `in_review`; the PR job posts the summary and marks the PR ready if the task has a PR. Push reports with commits ahead open a draft PR.
- **Forge webhooks** drop reviews and comments of the bot account (`forge-webhooks`, "Bot authored events dropped"). A comment of a read-only subtask on the base task's PR therefore never wakes the base task; the parent relays with `send_message`, as today.
- **Notices**: the runtime writes transcript notices (`workspace.diverged`, `workspace.hidden_paths_removed`), shown in the task's transcript.

## Goals / Non-Goals

**Goals:**
- An agent that must not change another task's work can't push or open a PR, enforced by the platform.
- Every run of a read-only subtask sees the current head of the base task's branch, with full history for diff, merge base, log and blame.
- The transcript records which commit each run checked out.
- No built-in purpose: reviews, research, analysis or tests all use the same mechanism; the task's prompt says what to do.
- Reuse `read-only-workspace-emptydir` unchanged: one property, set at creation.

**Non-Goals:**
- Persona default for read-only tasks: DF-29 ("Full permission model"), as per-persona permissions.
- Read-only option in the new-task composer: backlog (proposed at archive).
- Read-only tasks without a base task: backlog (proposed at archive).
- A fresh checkout for a message within the keep-alive window: rejected (D8).
- Automatic summary comment on the base task's PR: rejected (D6).
- Fetching only two branches: rejected for now (D4).
- A file-system write block: rejected, as in `read-only-workspace-emptydir`.
- Tech debt in the touched files (TD-3, TD-49, TD-84, TD-116, TD-141): out of scope; reasons in the proposal.

## Decisions

### D1 — `read_only` on `create_task`, only with `base_task`

`create_task` gets `read_only: boolean` (default false). With `read_only: true`:
- `base_task` is required. Without it the result is an error: "`read_only` needs `base_task`: a read-only subtask works on the branch of its base task". A read-only task without a base task would work on the project's base branch, like a chat; decided not for now (2026-12-11).
- `branch` stays incompatible with `base_task` (existing rule), so `branch` + `read_only` fails with the existing error.
- The base task must be a task with a writable workspace. A chat (existing check) or a read-only task (new) gives the existing "invalid base_task" error. The base task may be the caller's own task (an agent asks another persona to look at its own branch).
- The new task has kind `task`, `read_only_workspace = true`, task branch `''` (holds nothing, as a chat) and parent and creator as for every `create_task`.
- Only agents create read-only subtasks. The new-task composer gets no option (decided 2026-12-11); a board member asks a chat or task agent to delegate one.

Migration: replace the `CHECK (read_only_workspace = (kind = 'chat'))` of `read-only-workspace-emptydir` with:
- `CHECK (kind <> 'chat' OR read_only_workspace)` — every chat is read-only;
- `CHECK (kind = 'chat' OR NOT read_only_workspace OR base_task_id IS NOT NULL)` — a read-only task has a base task;
- `CHECK (NOT read_only_workspace OR task_branch = '')` — a read-only task holds no branch.

`NewTask` (or `TaskPlacement`) gets `read_only: bool`; `create_task_on` writes it and checks the base task in the same statement that checks it today.

### D2 — Checkout and the diff base

The checkout needs no runtime change: `Assign.workspace.base_branch` is the read-only subtask's effective base branch, which is the base task's task branch (`factory/task/DF-20`, or an existing branch such as `renovate/serde-1.x`). `prepare_read_only` fetches and checks out `origin/<that branch>` at every run start; a new pod clones it fresh. A message after completion starts a new run (D5), so it sees the new commits.

The agent also needs the branch to compare against. The control plane knows it: the effective base branch of the base task (`main`, or the branch of the base task's own base task). New field:

```proto
message Workspace {
  // ...
  // A read-only subtask: the branch the checked-out branch (`base_branch`) is compared
  // against, the base task's own base branch. Empty for chats and writable workspaces.
  string diff_base_branch = <n1>; // final number assigned at implementation
}
```

When `read_only` is true and `diff_base_branch` is non-empty, the runtime after prepare:
- resolves `HEAD` and `git merge-base HEAD origin/<diff_base_branch>` (empty if the ref is missing or there is no merge base);
- writes one info notice `workspace.read_only_checkout` naming the checked-out branch, the HEAD SHA, the diff base and the merge-base SHA, for example "Checked out `factory/task/DF-20` at `3f2a9c1…`, compared against `main` (merge base `9b0e4d2…`)".

The notice is a runtime transcript event, so the board member sees which commit each run looked at. Chats send an empty `diff_base_branch` and get no notice.

Base task Done before the subtask runs again. Done has two causes, and the checkout differs:
- **Merged** (`tasks.pr_merged_at` set): the base task's work is in the branch it was merged into, and the forge may have deleted its branch. The subtask uses the effective base branch rule of `task-tree` unchanged: it checks out where the work was merged, so the checked-out branch and `diff_base_branch` are the same and the notice shows the same branch twice.
- **Marked Done without a merge** (`pr_merged_at` null): the work is only on the base task's branch. The `task-tree` rule would skip that branch and check out `main` without the work. For a read-only subtask the control plane therefore keeps the base task's own task branch as `base_branch`; `diff_base_branch` stays the base task's effective base branch. If the branch was deleted meanwhile, prepare fails with the existing "fetch/checkout failed" reason and the run fails.

So for a read-only subtask the control plane computes `base_branch` as: the base task's task branch, unless the base task is Done **and** merged; then the base task's effective base branch. Writable tasks keep the `task-tree` rule unchanged; this change doesn't touch it. The read-only instructions (D7) tell the agent when the base task is Done, and whether it was merged.

Base task never pushed: the control plane creates its branch from its base before the run (`task-tree`, existing). The checkout has no commits ahead. The tool description of `create_task` recommends `depends_on: [{task, kind: completion}]` when the subtask needs the base task's result, as today.

Alternative: the control plane resolves the head SHA through the forge when building `Assign`. Rejected: a push between `Assign` and the fetch would make the recorded SHA wrong; only the runtime knows what it checked out.

### D3 — Gateway

No code change. `read-only-workspace-emptydir` builds `GitRoute.read_only` from the property; a read-only subtask's route has no task and no WIP branch and every ref update is rejected with `df:read-only`. A test pins it for a task of kind `task` (task 3.2).

### D4 — Clone scope: all branches, blobless, not shallow

Kept as today: `clone --filter=blob:none --no-checkout` of all branches, no `--depth`. Commits and trees of the whole history are local, so `log` and `merge-base` work without the network. Only the blobs of the checked-out commit are local: `diff <base>...HEAD`, `blame` and `log -p` fetch the older blobs they need on demand through the gateway. That works for the whole run, because the run always reaches the gateway.

Evaluated: `--single-branch --branch <checked-out branch>` plus a fetch of `diff_base_branch`. It saves the commits and trees of other branches. For most repositories these share most of their history with the base branch, so the saving is small; the agent also loses other branches (for example to compare with an earlier attempt). Rejected for now; the risk "Clone on every new pod" of `read-only-workspace-emptydir` asks for a measurement with a large repository, which decides whether to revisit it.

### D5 — No PR, Done on completion (decided 2026-12-11)

- The control plane never opens a PR for a read-only subtask: the PR job skips push reports of such a task. None can arrive anyway (no task branch, gateway rejects); the check is the second line.
- Run end `completed` → task `completed` (Done) instead of `in_review`, with the same rules for undelivered messages (`queued`) and for cancelled tasks as today. `in_review` means "a PR waits for review"; there is none. The task stops counting as an open subtask.
- When the task actually becomes Done at run end, the transition records both firsts: `First::Completion` (as today) and `First::Done`, and notifies the dependents once. So `depends_on` of kind `completion` and of kind `done` are both satisfied by this run end. Today's run-end path records only `First::Completion` (`crates/df-core/src/task_transition.rs`); `done` dependencies read `first_done_at`. When an undelivered message makes the task `queued` instead, only `First::Completion` is recorded, as today.
- `task.child_ended`: when completion and Done happen in the same transition, one message, "completed". The task-delegation rule "Completion, then merge" (two messages) doesn't apply there: there is no merge. A later, separate Done event (for example a board member marks the task Done after a run that ended `waiting`) sends its "done" message as today. The existing exclusions stay: no message when the child was already cancelled or Done when the run ended, and none to a parent that is Done, `cancelled` or `failed`.
- No summary comment on any PR (D6) and no ready update.
- `complete_task` stores the summary; the parent gets it in the child-ended message.
- Mark done and cancel work as for any task (no PR, so the forge is not called).
- A message reopens the Done task (`queued`); the next run is a new run with a fresh checkout and the restored session.

### D6 — Pull request tools act on the base task's PR

For a read-only subtask "the task's pull request" is its base task's PR:
- `read_pull_request_feedback` reads it; only the PR changes, the `since`/`next_since` contract stays as it is (the caller keeps the cursor, the control plane stores nothing);
- `comment_on_pull_request` comments on it or replies in its threads;
- both fail with "no pull request opened yet" when the base task has none. There is no extra check for a closed or merged PR: the forge still takes comments there, and any forge error is passed on as a tool error (`Integration failures are tool errors`).

An attached base task PR (Renovate) takes comments, as for the task that holds it. Comments go through the bot account; the forge webhook drops them, so the base task is not woken by them (existing rule). The parent relays.

The control plane does not post the completion summary on the base task's PR: the agent writes its own comments when its purpose needs them, and a second copy would be noise.

### D7 — Tools and instructions

Offered to a read-only subtask: every tool of `factory-tools.v2.json` except:
- `update_pull_request` — the task has no PR of its own; the base task's PR belongs to the base task;
- `merge_subtask_pr` — only the base task of a subtask may merge; a read-only task is never a base task (D1).

Kept, with notes: `complete_task` (Done, D5), `comment_on_pull_request` and `read_pull_request_feedback` (base task's PR, D6), `read_ci_status`, `read_ci_log`, `list_pull_requests`, `comment_on_issue` (fails without a linked issue, as for any agent-created task), `ask_question`, `request_approval`, `create_task` (children may be writable), `send_message`, the artifact tools, `set_task_title`, `report_progress`, `list_personas`.

Implementation: a `ToolSet` choice in `assign.rs` from kind and property: `Chat` → `CHAT_TOOLS`; `ReadOnlyTask` → all minus `READ_ONLY_EXCLUDED_TOOLS`; `Task` → all. `tools.rs` uses the same choice for the "not available" error ("`update_pull_request` is not available in a read-only subtask").

Read-only instructions (`READ_ONLY_TASK_INSTRUCTIONS`, appended after the persona's system prompt, as for chats), filled with the branch names. They state facts and don't assume a purpose (no "review"):
- the checkout is a detached, read-only copy of `<checked-out branch>` at the start of the run; pushes are rejected;
- the base task's changes are `git diff origin/<diff_base_branch>...HEAD`;
- a later message in the same run doesn't refresh the checkout: run `git fetch origin` and `git checkout --detach origin/<checked-out branch>` first;
- results go to comments on the base task's PR (`comment_on_pull_request`), artifacts (`write_artifact`) and the summary of `complete_task`; work that needs commits goes into a task created with `create_task`;
- if the base task is Done, say so.

### D8 — Slots, keep-alive, volume (decided 2026-12-11)

Read-only subtasks have kind `task`: they count against `runs.maxConcurrent`, use `runs.keepAliveSeconds` (keep-alive follows the kind) and are never released by `release_idle_chat_run`. The data volume is the `emptyDir` of `read-only-workspace-emptydir`; volume retention skips them.

A message in the keep-alive window continues the same run and checkout. Accepted: `complete_task` ends the run, so a message after completion always starts a new run with a fresh checkout; the instructions (D7) cover messages within the window. Ending every run after its turn (keep-alive 0) was rejected: it costs a pod start, clone and session restore for every answer to a question.

### D9 — Reset workspace and task page

- `POST /tasks/{key}/reset-workspace` returns 409 for a task with a read-only workspace, without an audit entry (design D8 of `read-only-workspace-emptydir` leaves this to the follow-up). The action is already hidden there.
- The Overview tab shows a "Read-only subtask" marker next to the base task link (decided 2026-12-11: generic, no purpose such as "review" in the text).

## Risks / Trade-offs

- **Stale checkout within a run**: a message in the keep-alive window works on the old checkout unless the agent fetches again. Accepted (D8); the instructions say how.
- **Comments don't wake the base task**: by design of the webhook filter. The parent relays. Unchanged from today's review flow.
- **Empty checkout**: a subtask started before the base task pushed sees no commits ahead. Mitigation: `depends_on` of kind `completion` in the tool description, as today.
- **Lazy blob fetches** for `blame` and `log -p` on large histories go through the gateway and can be slow. Accepted; same as chats.
- **The agent writes a fix anyway**: commits stay local and are lost at run end; the push is rejected with `df:read-only`, which the agent sees. The instructions point to `create_task`.

## Migration Plan

One migration after the one of `read-only-workspace-emptydir`: drop its `CHECK` and add the three of D1. Existing rows satisfy them (only chats are read-only). No data change.

Rollback: an older version can't create read-only subtasks, and existing ones would violate the old `CHECK`. The rollback migration therefore cancels every read-only subtask, sets its task branch to `factory/task/<KEY>` and only then sets the property to false. An empty branch must not stay: the runtime would treat it as an existing branch and fail every later prepare with "branch missing". A message that reopens a converted task then starts a writable task whose branch is created from its base, as for a new task. The rollback test reopens a converted task and checks that its run prepares.

## Resolved Questions

Decided by Peter Kurfer on 2026-12-11:

1. **New-task composer**: no read-only option in this change (D1); backlog (proposed at archive).
2. **Read-only without a base task**: not for now (D1); backlog (proposed at archive).
3. **Status after completion**: Done (D5).
4. **Fresh checkout within a kept-alive run**: accepted as is (D8).
5. **Marker and wording**: generic "Read-only subtask", no built-in purpose. The change was renamed from `read-only-review-subtasks` to `read-only-subtasks`; the `Assign` field is `diff_base_branch`, the notice `workspace.read_only_checkout` (D2, D7, D9).

## Open Questions

None.
