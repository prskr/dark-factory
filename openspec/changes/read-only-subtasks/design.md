# Design

## Context

State on `main`, after the archived change `read-only-workspace-emptydir`:

- **Read-only property**: `tasks.read_only_workspace` with the constraint `tasks_read_only_workspace_check` (`CHECK (read_only_workspace = (kind = 'chat'))`, migration `20261211000003_read_only_workspace.sql`), which the follow-up relaxes. The gateway route (`crates/df-gateway-control/src/snapshot.rs`, `GitRoute.read_only` from `ActiveRun.read_only`), `Assign.workspace.read_only`, the empty task and WIP branch in `Assign`, the `emptyDir` data volume and the session state restore follow the property (`RunContext::read_only_workspace()`). Chat-only behavior (tool subset `CHAT_TOOLS`, `CHAT_INSTRUCTIONS`, archiving, chat slots, chat keep-alive) stays on the kind.
- **Read-only prepare** (`prepare_read_only`, `crates/factory-agent/src/workspace.rs`): blobless clone (`--filter=blob:none --no-checkout`, all branches) or `git fetch origin`, then `checkout --force --detach origin/<base_branch>`, `reset --hard`, `clean -fdx`, hidden paths. It pushes nothing. On an `emptyDir` every new pod clones.
- **Base task** (`task-tree`): `create_task` takes `base_task`; `tasks.base_task_id`. A task's effective base branch is its base task's branch, or the base task's own effective base branch once the base task is Done. Two copies of this rule exist: `tasks::tree::base_branch` (`crates/df-db/src/tasks/tree.rs`, used by `RunContext` and `Assign`) and the lateral query in `crates/df-db/src/egress.rs` (`ActiveRun.base_branch`, used by the gateway route). Before a run of a task whose base task is not Done, `ensure_base_branch` (`crates/df-orchestrator/src/base_branch.rs`) creates the base task's branch from its own base if it is missing. Chats can't be base tasks (`DbError::InvalidBaseTask`).
- So a read-only task with a base task already checks out the base task's branch with today's `prepare_read_only`: `origin/<base_branch>` **is** that branch. No checkout code changes.
- **Branch column**: a task's branch is `tasks.branch`; chats store `''`, which the open-branch index and `open_branch_holder` skip.
- **Tools** (`crates/df-agent-channel/src/assign.rs`, `tool_descriptors_for`): a task run gets every tool except `CHAT_ONLY_TOOLS` (`list_issues`, `create_issue`); a chat run gets `CHAT_TOOLS`; `MEMORY_TOOLS` only when memory is on. `read_pull_request_feedback` and `comment_on_pull_request` act on "the task's pull request" and fail with `NO_PULL_REQUEST` ("… opened after your first commits are pushed", `tools/feedback.rs`) without one.
- **Run end** (`run_ended`, `crates/df-core/src/task_transition.rs`): `completed` → `in_review`, `EnqueuePrSync { ready: true }`, `RecordFirst(First::Completion)`, `NotifyDependents`, `NotifyParent(ChildEnd::Completed)` unless the task is already Done or cancelled. Mark-done (`marked_done`) additionally emits `CloseRequests { reason: "task-completed" }`, the audit `task.done` and, from the board, `FinalizeIdleRun`. `done` dependencies read `first_done_at`.
- **`merge_subtask_pr`** (`tools/delegation/merge.rs`) requires the caller to be the subtask's parent **and** its base task.
- **Forge webhooks** drop reviews and comments of the bot account (`forge-webhooks`, "Bot authored events dropped"). A comment of a read-only subtask on the base task's PR therefore never wakes the base task; the parent relays with `send_message`, as today.
- **Notices**: the runtime writes transcript notices (`workspace.diverged`, `workspace.hidden_paths_removed`), shown in the task's transcript.
- **Migrations** only go forward (`docs/content/operations/upgrades.md`, "Rolling back"): going back means restoring the backup.

## Goals / Non-Goals

**Goals:**
- An agent that must not change another task's work can't push from its own workspace or open a PR of its own, enforced by the platform. Its children are ordinary tasks (D7).
- Every run of a read-only subtask sees the current head of the base task's branch, with full history for diff, merge base, log and blame.
- The transcript records which commit each run checked out.
- No built-in purpose: reviews, research, analysis or tests all use the same mechanism; the task's prompt says what to do.
- Reuse `read-only-workspace-emptydir` unchanged: one property, set at creation.

**Non-Goals:**
- Persona default for read-only tasks: DF-29 ("Full permission model"), as per-persona permissions.
- Read-only option in the new-task composer: backlog (proposed at archive).
- Read-only tasks without a base task: backlog (proposed at archive).
- Read-only inherited by children: rejected; a chat's children aren't read-only either, and a read-only subtask may need someone to change code.
- A fresh checkout for a message within the keep-alive window: rejected (D8).
- Automatic summary comment on the base task's PR: rejected (D6).
- Fetching only two branches: rejected for now (D4).
- A file-system write block: rejected, as in `read-only-workspace-emptydir`.
- A rollback migration: rejected; migrations only go forward (Migration Plan).
- Tech debt in the touched files TD-49, TD-68, TD-84, TD-116, TD-117 and the other entries the proposal lists as out of scope; reasons in the proposal. The entries fixed along the way are in D11.

## Decisions

### D1 — `read_only` on `create_task`, only with `base_task`

`create_task` gets `read_only: boolean` (default false). With `read_only: true`:
- `base_task` is required. Without it the result is an error: "`read_only` needs `base_task`: a read-only subtask works on the branch of its base task". A read-only task without a base task would work on the project's base branch, like a chat; decided not for now (2026-12-11).
- `branch` stays incompatible with `base_task` (existing rule), so `branch` + `read_only` fails with the existing error.
- The base task must be a task with a writable workspace. A chat (existing check) or a read-only task (new) is refused. The error text gets the new reason: "invalid base_task `DF-21`: it is not a task of this project, it is done, failed or cancelled, or it has a read-only workspace". The base task may be the caller's own task (an agent asks another persona to look at its own branch).
- The new task has kind `task`, `read_only_workspace = true`, branch `''` (holds nothing, as a chat) and parent and creator as for every `create_task`.
- Only agents create read-only subtasks. The new-task composer gets no option (decided 2026-12-11); a board member asks a chat or task agent to delegate one.

Migration: drop `tasks_read_only_workspace_check` and add:
- `CHECK (kind <> 'chat' OR read_only_workspace)` — every chat is read-only;
- `CHECK (kind = 'chat' OR NOT read_only_workspace OR base_task_id IS NOT NULL)` — a read-only task has a base task;
- `CHECK (NOT read_only_workspace OR branch = '')` — a read-only task holds no branch.

`NewTask` (or `TaskPlacement`) gets `read_only: bool`; `create_task_on` writes it and checks the base task in the same statement that checks it today.

### D2 — Checkout and the diff base

The checkout needs no runtime change: `Assign.workspace.base_branch` is the read-only subtask's base branch, which is the base task's branch (`factory/task/DF-20`, or an existing branch such as `renovate/serde-1.x`). `prepare_read_only` fetches and checks out `origin/<that branch>` at every run start; a new pod clones it fresh. A message after completion starts a new run (D5), so it sees the new commits.

The agent also needs the branch to compare against. The control plane knows it: the effective base branch of the base task (`main`, or the branch of the base task's own base task). New field:

```proto
message Workspace {
  // ...
  // A read-only subtask: the branch the checked-out branch (`base_branch`) is compared
  // against, the base task's own base branch. Empty for chats and writable workspaces.
  string diff_base_branch = 13;
}
```

When `read_only` is true and `diff_base_branch` is non-empty, the runtime after prepare:
- resolves `HEAD`, `git merge-base HEAD origin/<diff_base_branch>` (empty if the ref is missing or there is no merge base) and the number of commits of `HEAD` ahead of the diff base;
- writes one info notice `workspace.read_only_checkout` naming the checked-out branch, the HEAD SHA, the diff base, the merge-base SHA and the commits ahead, for example "Checked out `factory/task/DF-20` at `3f2a9c1…`, 3 commits ahead of `main` (merge base `9b0e4d2…`)".

The notice is a runtime transcript event, so the board member sees which commit each run looked at, and a checkout with 0 commits ahead is visible at once. Chats send an empty `diff_base_branch` and get no notice.

**Base task Done.** Done has two causes, and the checkout differs:
- **Merged** (`tasks.pr_merged_at` set): the base task's work is in the branch it was merged into, and the forge may have deleted its branch. The subtask uses the base task's effective base branch, so the checked-out branch and `diff_base_branch` are the same, and the notice shows 0 commits ahead.
- **Marked Done without a merge** (`pr_merged_at` null): the work is only on the base task's branch. The writable rule of `task-tree` would skip that branch and check out `main` without the work. A read-only subtask keeps the base task's branch; `diff_base_branch` stays the base task's effective base branch. If the branch was deleted meanwhile, prepare fails with the existing "fetch/checkout failed" reason and the run fails.

One rule, one implementation: for a task with a read-only workspace, the recursion skips a Done task in the chain only when that task is also merged, at every step. Example: `DF-22` was merged into the branch of `DF-20`, and `DF-20` was then marked Done without a merge. A read-only subtask based on `DF-22` skips `DF-22` (merged) and stops at `factory/task/DF-20`, which contains the work of `DF-22`. Applying the merge condition only to the first step would skip `DF-20` too and check out `main`, without that work. Both copies of the rule (`tasks::tree::base_branch` and the lateral query in `egress.rs`) carry the read-only flag of the starting task through their recursion, so the Git route's base branch stays equal to `Assign.workspace.base_branch`, as `task-tree` requires. Tests pin the equality for a base task marked Done without a merge and for the nested case (task 2.4). Writable tasks keep the rule unchanged; that they lose the work of a nested merge into a task marked Done is existing behavior and out of scope.

**Merge recorded at once.** The rule depends on `pr_merged_at`. Today `merge_subtask_pr` sets it only when the subtask is not `completed` or `cancelled` when the merge is recorded (`record_merge` skips `complete_on_merge_as_tx`); the webhook sets it later. If a board member marks the base task Done while `merge_subtask_pr` waits for the forge, the merge stays unrecorded until the webhook arrives, or for good if the delivery is lost (TD-115). The read-only subtask then fetches the base task's branch, which the forge may have deleted. `record_merge` therefore sets `pr_merged_at` after every successful forge merge, independent of the task's status; the status handling stays as it is (task 2.5).

**Base task never pushed, or cancelled or failed with a deleted branch**: `ensure_base_branch` creates the branch from the base task's base before the run (`task-tree`, existing; it skips only Done base tasks). The checkout then has 0 commits ahead. This is kept: failing the run instead would add a second failure mode for a case the notice already shows. The notice says "0 commits ahead", and the read-only instructions (D7) name the base task's status (for example "`DF-20` is cancelled") and tell the agent to report it when the work its prompt needs is not in the checkout. The tool description of `create_task` recommends `depends_on: [{task, kind: completion}]` when the subtask needs the base task's result, as today.

Alternative: the control plane resolves the head SHA through the forge when building `Assign`. Rejected: a push between `Assign` and the fetch would make the recorded SHA wrong; only the runtime knows what it checked out.

### D3 — Gateway

No gateway code change: on `main` the route takes `read_only`, the task branch and the WIP branch from `ActiveRun.read_only`, so a read-only subtask's route has no task and no WIP branch and every ref update is rejected with `df:read-only`. A pinning test covers it for a task of kind `task` (task 3.2). The route's base branch follows D2 through the shared query condition.

### D4 — Clone scope: all branches, blobless, not shallow

Kept as today: `clone --filter=blob:none --no-checkout` of all branches, no `--depth`. Commits and trees of the whole history are local, so `log` and `merge-base` work without the network. Only the blobs of the checked-out commit are local: `diff <base>...HEAD`, `blame` and `log -p` fetch the older blobs they need on demand through the gateway. That works for the whole run, because the run always reaches the gateway.

Evaluated: `--single-branch --branch <checked-out branch>` plus a fetch of `diff_base_branch`. It saves the commits and trees of other branches. For most repositories these share most of their history with the base branch, so the saving is small; the agent also loses other branches (for example to compare with an earlier attempt). Rejected for now; the risk "Clone on every new pod" of `read-only-workspace-emptydir` asks for a measurement with a large repository, which decides whether to revisit it.

### D5 — No PR, Done on completion (decided 2026-12-11)

`TaskSnapshot` (`df-core`) gets `read_only_workspace`, loaded with the task in `df-db` (`task_events.rs`). `run_ended` uses it for a task of kind `task` with a read-only workspace:
- **No PR effects**: no `EnqueuePrSync`, neither on a push report nor on `completed`. The PR job also skips such tasks as a second line (no push can arrive: no branch, gateway rejects). Reopening by a message marks no PR as draft: "Back to draft when the task reopens" acts on the task's own PR, which doesn't exist; the base task's PR is never touched.
- **Status**: `completed` → `completed` (Done) instead of `in_review`, with the same rules for undelivered messages (`queued`) and for cancelled tasks as today. `in_review` means "a PR waits for review"; there is none. The task stops counting as an open subtask.
- **Done effects** when the task actually becomes Done at run end: `RecordFirst(First::Completion)` and `RecordFirst(First::Done)`, `NotifyDependents` once (both dependency kinds are satisfied), and `CloseRequests { reason: "task-completed" }`, as mark-done does: a question or approval the agent left open doesn't stay in the inbox. No `task.done` audit entry: no human or merge made it Done; the run report is the record. When an undelivered message makes the task `queued` instead, only `First::Completion` is recorded and requests stay open, as today.
- **Parent message**: when completion and Done happen in the same transition, one `task.child_ended` message, "completed". A later, separate Done event (for example a board member marks the task Done after a run that ended `waiting`) sends its own message as today. The existing exclusions stay: no message when the child was already cancelled or Done when the run ended, and none to a parent that is Done, `cancelled` or `failed`.
- `complete_task` stores the summary; the parent gets it in the child-ended message.
- Mark done and cancel work as for any task (no PR, so the forge is not called).
- A message reopens the Done task (`queued`); the next run is a new run with a fresh checkout and the restored session.

### D6 — Pull request tools act on the base task's PR

For a read-only subtask "the task's pull request" is its base task's PR:
- `read_pull_request_feedback` reads it; only the PR changes, the `since`/`next_since` contract stays as it is (the caller keeps the cursor, the control plane stores nothing);
- `comment_on_pull_request` comments on it or replies in its threads;
- both fail when the base task has no PR, with a read-only variant of the error: "base task `DF-20` has no pull request yet" (the existing text, "opened after your first commits are pushed", is wrong for a task whose pushes are rejected). There is no extra check for a closed or merged PR: the forge still takes comments there, and any forge error is passed on as a tool error (`Integration failures are tool errors`).

An attached base task PR (Renovate) takes comments, as for the task that holds it. Comments go through the bot account; the forge webhook drops them, so the base task is not woken by them (existing rule). The parent relays.

The control plane does not post the completion summary on the base task's PR: the agent writes its own comments when its purpose needs them, and a second copy would be noise.

### D7 — Tools, instructions and children

Offered to a read-only subtask: the tools of a task run (all but `CHAT_ONLY_TOOLS`, `MEMORY_TOOLS` only when memory is on), except:
- `update_pull_request` — the task has no PR of its own; the base task's PR belongs to the base task;
- `merge_subtask_pr` — only the base task of a subtask may merge; a read-only task is never a base task (D1).

Kept, with notes: `complete_task` (Done, D5), `comment_on_pull_request` and `read_pull_request_feedback` (base task's PR, D6), `read_ci_status`, `read_ci_log`, `list_pull_requests`, `comment_on_issue` (fails without a linked issue, as for any agent-created task), `ask_question`, `request_approval`, `create_task`, `send_message`, the artifact tools, `set_task_title`, `report_progress`, `list_personas`, the memory tools when on, `search_history`.

Implementation: a `ToolSet` choice in `assign.rs` from kind and property: `Chat` → `CHAT_TOOLS`; `ReadOnlySubtask` → the task set minus `READ_ONLY_EXCLUDED_TOOLS`; `Task` → the task set. `tools.rs` uses the same choice for the "not available" error ("`update_pull_request` is not available in a read-only subtask").

Read-only instructions (`read_only_subtask_instructions`, appended after the persona's system prompt, as for chats), filled with the branch names and the base task's key and status. They state facts and don't assume a purpose (no "review"):
- the checkout is a detached, read-only copy of `<checked-out branch>` at the start of the run; pushes are rejected;
- the base task's changes are `git diff origin/<diff_base_branch>...HEAD`;
- a later message in the same run doesn't refresh the checkout: run `git fetch origin` and `git checkout --detach origin/<checked-out branch>` first;
- results go to comments on the base task's PR (`comment_on_pull_request`), artifacts (`write_artifact`) and the summary of `complete_task`;
- changes the base task needs are reported there, not made: the parent decides who makes them;
- the base task's status when it is not active (Done and merged, Done without a merge, cancelled, failed). 0 commits ahead alone is no reason to stop: after a merge the checkout is the merged code, which the prompt may ask to research or test. The agent reports a missing base task change only when its prompt needs that change and the checkout doesn't have it.

**Children.** A read-only subtask can create tasks (Peter Kurfer's scope: children may be writable, as for chats); they are ordinary tasks and the read-only property is not inherited. The instructions don't suggest fix tasks: a writable child based on the base task would open a PR into the base task's branch that no agent may merge (`merge_subtask_pr` needs parent and base task in one) and that the base task never hears of. Who handles that case: a human merges the PR; the read-only subtask, as the child's parent, is woken when the child ends and reports it in its summary. The recommended flow is the parent's: it reads the report and creates the fix task itself (based on its own branch) or relays to the base task with `send_message`.

### D8 — Slots, keep-alive, volume (decided 2026-12-11)

Read-only subtasks have kind `task`: they count against `runs.maxConcurrent`, use `runs.keepAliveSeconds` (keep-alive follows the kind, `session.rs`) and are never released by `release_idle_chat_run`. The data volume is the `emptyDir` of `read-only-workspace-emptydir`; volume retention skips them.

A message in the keep-alive window continues the same run and checkout. Accepted: `complete_task` ends the run, so a message after completion always starts a new run with a fresh checkout; the instructions (D7) cover messages within the window. Ending every run after its turn (keep-alive 0) was rejected: it costs a pod start, clone and session restore for every answer to a question.

### D9 — Reset workspace and task page

- `POST /tasks/{key}/reset-workspace` returns 409 for a task with a read-only workspace, without an audit entry (design D8 of `read-only-workspace-emptydir` leaves this to the follow-up). The action is already hidden there.
- The Overview shows a "Read-only" chip in its Now section, right-aligned on the "Now" label row, and no Branch row (decided 2026-12-11: generic, no purpose such as "review" in the text; placement and label decided 2026-12-16 with the design board).

### D10 — Changed requirements

The new behavior contradicts five existing requirements; each gets an exception for tasks with a read-only workspace in the spec deltas (MODIFIED), so the archived specs hold one rule each:
- `run-orchestration` "Run end maps to task status": `completed` → Done for read-only subtasks;
- `task-delegation` "Parent wakes when a child ends": one message when completion and Done coincide;
- `factory-tools` "Tools acting beyond the run's task": the PR tools of a read-only subtask act on its base task's PR;
- `factory-tools` "Pull request feedback needs an opened pull request": the base task's PR, with its own error text;
- `task-tree` "Effective base branch": the merged-only skip of D2.

### D11 — Tech debt fixed along the way (decided 2026-12-16)

The user accepted a larger diff to reduce tech debt in and near the code this change touches. Each fix follows `docs/tech-debt/README.md`: a test that fails without the fix where behavior changes, and the entry file deleted in the same task. Pure moves and splits keep the existing tests as their check.

- **TD-1, git time limits.** `factory-agent` gives network git commands (clone, fetch, push, and a checkout or diff that fetches blobs of a blobless clone) their own limit, and local commands keep the fixed 5 minutes (`GIT_TIMEOUT`). The network limit is the Helm value `sandbox.gitNetworkTimeoutSeconds` (default 1800), rendered as `sandbox.gitNetworkTimeoutSeconds` in the instance config (`df-core` sandbox config, required there, no crate default: TD-34) and passed into the sandbox pod by `df-k8s` as `DF_GIT_NETWORK_TIMEOUT_SECONDS`, the same path as `sandbox.landlock`. The runtime reads the variable at startup; a missing variable means the default, an invalid or zero value fails startup with a message naming the variable. The timeout error names the limit that expired.
- **TD-34, chart-owned defaults.** `sandbox.readOnlyDataSizeLimit`, `runs.chatKeepAliveSeconds` and the new `sandbox.gitNetworkTimeoutSeconds` have their default only in `values.yaml`; `df-core` requires them, as it does `sandbox.runtimeImage`. Breaking for a hand-written instance config that leaves them out; the chart always renders them. Pre-MVP, so accepted.
- **TD-87, `Running` on the first turn.** The runner sends `RunPhase::Running` when the first prompt starts, not only when it wakes from the idle wait.
- **TD-55, timing helper.** One `timed(tx, op, fut)` in the runner (workspace prepare and finalize) sends the timing and returns the result; harness start (measured from the process spawn through `setup_session`, two functions) and turn (`await_prompt` returns a tuple) keep `send_timing`; the explicit calls stay only where the result needs extra handling (push).
- **TD-22, `pod_ip`.** `mark_started` stores `pod_ip` with `COALESCE` for any non-terminal run and changes the state only from `pending`/`provisioning`.
- **TD-66, `start_finalizing`.** Split into `finalize_if_idle` and `finalize_unless_ending` around a shared lock-and-publish part.
- **TD-107, merge completion.** `complete_on_merge_tx` and `complete_on_merge_as_tx` move from `df-db/src/webhooks.rs` into the tasks module (`tasks.rs`, or `tasks/merge.rs` if `tasks.rs` would pass the file-length limit); `lock_runs_then_task`, `StopScope`, `request_stop_tx` and `text_block` become private again. Done first in task 2.5, before `record_merge` changes.
- **TD-143, decision inputs.** `decide`, `decide_addressed` and `decide_for` take one `DecisionInput` struct instead of six parameters.
- **TD-144, labelled question row.** `raise_question` labels its row (`addressee`, `decider_task`) before returning it; `ask_question` drops its reload.
- **TD-93, e2e review comment.** The follow-up e2e test submits its line comment with `World::reviewer`, and the agent's tool result shows role `member`.

## Risks / Trade-offs

- **Stale checkout within a run**: a message in the keep-alive window works on the old checkout unless the agent fetches again. Accepted (D8); the instructions say how.
- **Comments don't wake the base task**: by design of the webhook filter. The parent relays. Unchanged from today's review flow.
- **Empty checkout**: a subtask started before the base task pushed, or after its branch was deleted and re-created, sees no commits ahead. Mitigation: the notice and the instructions (D2, D7); `depends_on` of kind `completion` in the tool description.
- **Writable children**: a read-only subtask can still cause pushes through children it creates (D7). The guarantee covers its own workspace only; the docs say so.
- **Lazy blob fetches** for `blame` and `log -p` on large histories go through the gateway and can be slow. Accepted; same as chats.
- **The agent writes a fix anyway**: commits stay local and are lost at run end; the push is rejected with `df:read-only`, which the agent sees. The instructions say to report needed changes.

## Migration Plan

One forward migration: drop `tasks_read_only_workspace_check` and add the three constraints of D1. Existing rows satisfy them (only chats are read-only). No data change.

Rollback: as for every release, restore the database backup taken before the upgrade, then roll back the release (`docs/content/operations/upgrades.md`). There is no down migration; read-only subtasks created since the upgrade are lost with the restore.

## Resolved Questions

Decided by Peter Kurfer on 2026-12-11:

1. **New-task composer**: no read-only option in this change (D1); backlog (proposed at archive).
2. **Read-only without a base task**: not for now (D1); backlog (proposed at archive).
3. **Status after completion**: Done (D5).
4. **Fresh checkout within a kept-alive run**: accepted as is (D8).
5. **Marker and wording**: generic "Read-only", no built-in purpose. The change was renamed from `read-only-review-subtasks` to `read-only-subtasks`; the `Assign` field is `diff_base_branch`, the notice `workspace.read_only_checkout` (D2, D7, D9).

Review DF-68 (Grace Hopper, 2026-12-13), applied: contradicting requirements are MODIFIED (D10); no fix-task suggestion, children stay allowed and their merge path is stated (D7); one base-branch rule for `Assign` and the Git route (D2); column `branch` and the constraint name (D1); the task tool set without chat-only tools and with memory gating (D7); run-end Done closes requests and has no PR effects (D5); no rollback migration; empty checkout shown, not failed (D2); goal scoped to the own workspace; glossary updated in this change.

## Open Questions

None.
