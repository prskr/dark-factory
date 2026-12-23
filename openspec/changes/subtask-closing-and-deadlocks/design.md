# Design

## Context

- **Creation:** `create_task_on_tx` (`crates/df-db/src/tasks.rs`) locks the project row first (`allocate_task_key`), so creations in one project run one after the other. `resolve_dependencies` then reads the targets `FOR SHARE` and counts the unsatisfied ones with `df_core::is_satisfied`. It knows the parent (`NewTask.parent_id`) but does not use it. Only `create_task` passes dependencies; the UI, routines and chats pass none.
- **Done:** two paths raise `TaskEvent::MarkedDone`: `mark_task_done` (board member) and `complete_on_merge_as_tx` (merge webhook, and `merge_subtask_pr` through `record_merge`). A read-only subtask becomes `completed` in `run_ended`, without that event.
- **Cancelling a subtree:** `cancel_subtree` (`crates/df-db/src/tasks/tree.rs`) locks the run rows of all descendants that are not final, then their task rows, reads the statuses again, and applies `Cancelled` parent before child. Because a parent is final before its child reports to it, nobody inside the subtree is woken (ADR-0055).
- **Pull requests:** `tasks` stores the number, the URL and the merge time. It does not store that a pull request was closed, and without webhooks it does not learn of a merge. `ForgeClient::get_pull_request` (`crates/df-core/src/seams.rs`) returns `Open`, `Closed` or `Merged`. A plugin call may take up to `plugins.<name>.callTimeoutSeconds`.
- **UI:** "Mark done" posts at once. `df-web` has the forge client (`WebState.forge`) but may not depend on `df-orchestrator` (`docs/architecture.md`). The details pane is a live region: every change of the task or of a direct subtask renders it again.
- **Pushes of the runtime:** the turn loop pushes new commits after each turn (`push_new_commits` in `crates/factory-agent/src/runner/turns.rs`), and finalize pushes once more. A subtask created during a turn starts at once, so it can check out the branch before that push.
- **Tool calls in the runtime:** a call gets a `call_id`, waits in `OpenToolCalls` and is sent through the durable outbox. An interrupt answers every waiting call as cancelled.

## Goals / Non-Goals

**Goals:**
- `create_task` creates no task whose own dependencies form a deadlock with the open subtasks of the tasks above it.
- After a parent becomes Done, its subtasks have a true status, and no open pull request loses its task.
- One walk and one lock order for cancelling and closing a subtree.
- An agent can have its own work reviewed with one simple call: the subtask sees every commit made before the call that created or messaged it.

**Non-Goals:**
- Every case in which a parent waits for good. Example: P creates A, and B with a `done` dependency on A. A completes without a pull request and stays `in_review`, so B never starts and P can't complete until a board member marks A done. No edge is wrong when B is created. `subtask-without-pr-done` (proposal on `main`, not built yet) solves it when A never pushed.
- `complete_task` with a subtask whose pull request was merged or closed without a webhook: backlog (proposed at archive). See Risks.
- A tool for the parent's agent to close subtasks: DF-110. D5 keeps the function reusable for it.
- Finding deadlocks that exist already: rejected (pre-MVP).
- Undoing a closing: rejected. A message reopens each subtask, as for any cancelled or Done task.

## Decisions

### D1: The full transitive check, as a search over two edge lists

The full check is not complicated, so no simpler rule is needed. "A waits for B" has two sources:

1. A is `awaiting_dependencies` and has an unsatisfied dependency on B.
2. B is a subtask of A and is not `in_review`, `completed`, `failed` or `cancelled`: B holds back A's Completion. An `in_review` subtask with an unmerged pull request holds it back too, but it waits for a merge, not for another task, so it adds no edge.

A new task C with parent P adds the edges P → C and C → each unsatisfied target. Nothing else waits for C yet, so a new cycle must go through P. It is enough to search from each target and refuse it if the search meets P or a task above P.

```text
refuse(target, parent, edges):              # df-core, pure
  if target is a chat            -> Chat
  if target == parent            -> OwnTask
  if target is above parent      -> Above
  breadth-first from target over edges, each task once:
     if it meets parent or a task above it -> WaitsForCaller
  otherwise                      -> fine
```

`resolve_dependencies` runs it only for unsatisfied dependencies. `df-db` loads three small lists of the project, each with a checked query: the parent and the tasks above it, the unsatisfied dependencies of tasks in `awaiting_dependencies`, and the pairs (parent, subtask) of unfinished subtasks. The rule itself is a pure function in a new module `crates/df-core/src/task_waits.rs`, so every case is a unit test without PostgreSQL. It reuses `is_satisfied` instead of a copy in SQL.

- The project row lock serializes creations, so two concurrent creations can't each miss the other's edge.
- Without a parent (a task of a board member) nothing waits for the new task; only the chat rule can apply.
- Existing cycles don't make the search endless, because it visits each task once.
- A task above P is always refused, also when a finished task between them means that it does not strictly wait for P. Such a dependency is of no use: when the task above becomes Done, closing (D3) cancels the waiting subtask.
- **Delegated tasks are no edge.** `project-links-delegation` stops a delegated task from holding back its parent's Completion, so its pair (parent, subtask) must not count, or `create_task` would refuse valid dependencies. The query for the pairs therefore takes only pairs with both tasks in the project of the new task. Today that is every pair, so it can be written that way now.

Alternatives:
- **Refuse only the own task and the tasks above it:** about 20 lines less, but it misses the example "P creates A, and B that awaits A; A creates C that awaits B". Rejected.
- **A recursive SQL query:** one round trip less, but a second copy of `is_satisfied` and tests only with PostgreSQL. Rejected.
- **Check when `complete_task` fails:** too late, the agent already waits. Rejected.

### D2: A typed error and an advice per reason

`DbError::InvalidDependency(String)` becomes `InvalidDependency { key, problem }` with the problems `Unknown`, `Twice`, `Chat`, `OwnTask`, `Above` and `WaitsForCaller`. `crates/df-agent-channel/src/tools/delegation.rs` turns each into a text:

| Problem | Text after "invalid dependency `<key>`: " |
|---|---|
| `Unknown`, `Twice` | as today |
| `OwnTask` | "it is your own task. You can't complete while the new task is open, so it would never start. Leave this dependency out." For a `create_task` caller that has the tool, also: "If the new task needs your commits, use `create_subtask_on_my_branch` instead." |
| `Above` | "it is a task above yours and can't complete before your subtasks have finished, so the new task would never start. Create it without this dependency, or leave the work to your parent and say so in your completion summary." |
| `WaitsForCaller` | "it waits, directly or through other tasks, for your task or a task above it, so both would wait forever. Create the new task without this dependency, or leave the work to your parent and say so in your completion summary." |
| `Chat` | "a chat never completes. Create the task without this dependency." |

Both creating tools use these texts (D11). In the description of `create_task` in `contract/mcp/factory-tools.v2.json` these parts change:
- The general text says when to use the tool and names the other one (D10). It explains kind `done` as "that task is done: its pull request merged, marked done by a board member, or closed with its parent task". Today it leaves the last case out.
- `depends_on` states what is refused.
- `base_task` no longer offers the caller's own key.
- `read_only` stays. Its advice to add the base task to `depends_on` is right again, because the base task is always another task.

### D3: Status and pull request decide, in one walk

A pure function in `crates/df-core/src/task_transition.rs` holds the rules:

```text
closing(status, pull_request) -> Unchanged | StaysOpen | Done { merged } | Cancelled
  completed, failed, cancelled           -> Unchanged
  otherwise, by pull request:
    opening (job pending)                -> StaysOpen
    not recorded as merged, forge says
      open, or gave no answer            -> StaysOpen
      merged                             -> Done, and the merge is recorded
      closed                             -> Cancelled
    none, or recorded as merged:
      in_review                          -> Done
      anything else                      -> Cancelled
```

The walk goes from parents to children. Below `StaysOpen` it stops. Below every other result it goes on with the same rules.

### D4: Cases beyond the board's table

Peter Kurfer decided the table on 2026-12-22, and on 2026-12-23 that the forge is asked for the state of a pull request. He confirmed the rows marked "confirmed".

| Case | This change | Why |
|---|---|---|
| Below a subtask that is cancelled | the same rules (confirmed) | "At every depth"; an open pull request must not lose its task only because it lies one level deeper. |
| Branch pushed, pull request never opened (`pr.sync` gave up, or no commits ahead of the base) | no pull request (confirmed) | It matches "Open subtasks". The branch stays on the forge and the failed job is logged. |
| Closed without a merge | cancelled, also `in_review` (confirmed) | The work was not accepted. Cancelling does not satisfy a `done` dependency, so tasks that wait for it don't start. |
| No answer from the forge | stays open; the dialog names it as unknown | It is the safe side: an open task can still be closed by hand. Every error counts as no answer, also "not found", because a wrong repository setting or token looks the same. |
| Open pull request and running | stays open, its run goes on | The pull request wins over the status. |
| Merged and running | Done, its run is stopped | Same as a reported merge (`task-management` "Merged while running"). |
| Pending job that opens the pull request | counts as open; the forge is not asked | There is no number to ask for yet. |
| Pull request into any branch | counts | "Open subtasks" counts only pull requests into the parent's branch, because only those hold back the parent. Here every open one must keep its task. |
| Attached pull request (a subtask on an existing branch) | the same rules, no exception | The task is Done when the attached pull request is merged (glossary), and has nothing to work on once its author closed it. While it is open, the subtask stays open even before its first run; if its dependency becomes Done with the parent, it starts. |
| Recorded merge, then reopened by a message | counts as no pull request | Its work is in; new unfinished work is cancelled like any other. |
| Below a subtask that was `completed`, `failed` or `cancelled` before | the walk goes on | `cancel_subtree` walks through them too. It also closes what a Completion left (next row). |
| Read-only subtask that becomes Done by its Completion | does not close subtasks | `complete_task` is refused while a subtask is open, so nothing unfinished is left. A subtask left `in_review` without a pull request is harmless and is closed when the next task above becomes Done. Closing here would make every run end lock a whole subtree first. |
| Merge on a task that is already `completed` or `cancelled` | does not close | The task does not *become* Done. |
| Chats | unchanged | Archiving a chat does not raise `MarkedDone`. |

### D5: One function closes a subtree, and cancelling shares its parts

New module `crates/df-db/src/tasks/closing.rs`:

```text
close_subtree(tx, root, event, states, actor):   # event: MarkedDone by the board or by a merge
  tree = lock_subtree(tx, root)                   # runs, then tasks; statuses read again under the locks
  events = [(root, event)]
  for task in tree below root, parents first:
     skip it if a task between root and it stays open
     Done      -> (task, MarkedDone(DoneBy::Parent { via: root key })), and set the merge time if merged
     Cancelled -> (task, Cancelled { via: root key })
  apply_task_events(tx, events, actor)
```

- **Callers:** `mark_task_done` and `complete_on_merge_as_tx`. The second calls it only if the task is not `completed` or `cancelled` under the lock; otherwise it only records the merge time, as today.
- **`states`** holds the forge's answers by task and pull request number (D7).
- **`DoneBy::Parent { via }`** is a new variant next to `Board` and `Merge`. It has the effects of `Merge`, also for a running task, and writes `via` instead of the login into the audit entry. The forge's answer names no login.
- **`subtree`** returns every descendant with its parent, status, pull request number and merge time. Today it leaves out final tasks, but the walk needs them to know what lies below a subtask that stays open. `cancel_subtree` filters them itself. A pending job is asked per task without a pull request with the existing `has_unfinished_pr_open_job`, so the condition gets no third copy in SQL.
- **Exclusion of delegated tasks:** the walk is in `subtree` alone. `project-links-delegation` adds its condition there once, for both.
- **Reuse for DF-110:** the function takes any root event and any actor, so a tool can mark one subtask done or cancel it with everything below.

### D6: Statuses first, then effects on other tasks

`apply_task_event` applies one event and then its follow-ups (release dependents, wake the parent). `apply_task_events` does the same for a list: it applies **all** events first and then works through all follow-ups. `apply_task_event` becomes the call with one event, and `cancel_subtree` uses the list as well.

- A subtask that becomes Done releases its dependents only after every cancellation is written. A cancelled sibling ignores `DependencySatisfied`, so it is never `queued`, not even for a moment inside the transaction. Its audit entry shows the true old status.
- A parent inside the tree is final before any child reports to it, so nobody in the tree is woken. This no longer depends on the order of the list.
- Dependents outside the tree and the parent of the root get their events as before.

Alternative: rely on "the scheduler only sees committed rows" and cancel the released sibling later in the same transaction. The end state is the same, but the audit entry would say `queued`, and a message-queued notification would go out for a cancelled task. Rejected.

### D7: Ask the forge first, then lock

```text
1. numbers = df-db: subtasks at any depth that are not final and have a pull request without a recorded merge
2. states  = ask the forge for all of them in parallel, within a time budget        (no transaction open)
3. transaction: lock the subtree, read statuses and pull requests again, close with the states
```

- **What changed in between:** the database wins. A recorded merge or a final status is taken from the row. A subtask or pull request that is new, or whose number is not in `states`, has no answer and stays open. If a new subtask has no pull request, its status decides as usual. A pull request that was closed, reopened or merged on the forge in the seconds between steps 2 and 3 is closed by the older answer; accepted, and a message reopens the task.
- **All three paths ask:** "Mark done", the merge webhook and `merge_subtask_pr`. The webhook must ask too: with webhooks, merges are recorded, but a closing is not. A different rule per path would also give different results for the same tree. `merge_subtask_pr` asks after the forge merged and before `record_merge` opens its transaction.
- **Time budget**, not the plugin's timeout:
  - "Mark done" and `merge_subtask_pr`: 3 seconds per closing. A board member or an agent waits for the answer.
  - Merge webhook: 2 seconds **per delivery**. The delivery is answered only after it is applied, and `WebhookApplier::apply` handles the matching projects and tasks one after the other, so one budget covers all of them. When it is used up, the remaining closings get no answer and their subtasks with a pull request stay open.
  - Why 2 seconds: Forgejo waits 5 seconds for an answer (`[webhook] DELIVER_TIMEOUT`, default 5, [configuration cheat sheet](https://forgejo.org/docs/latest/admin/config-cheat-sheet/)), GitHub 10 seconds ([best practices for webhooks](https://docs.github.com/en/webhooks/using-webhooks/best-practices-for-using-webhooks)); both checked on 2026-12-23. A delivery that takes longer counts as failed and can lose the merge itself (TD-115), which is worse than a subtask that stays open.
  - A closing without any pull request to ask for makes no call.
- **Where it lives:** `df-web`, `df-orchestrator` and `df-agent-channel` all need step 2, and `df-web` may not depend on `df-orchestrator`. It is a function over the `ForgeClient` trait in `crates/df-core/src/forge.rs`; step 1 is in `df-db`.
- **Not polling:** this is one read at the moment of closing. ADR-0052 rejects a loop that asks the forge again and again to replace webhooks; the amendment there says so.

`lock_subtree` is the first half of today's `cancel_subtree`: all run rows of the root and its descendants that are not final, ordered by id, then their task rows, ordered by id (ADR-0055). Every path that closes takes these locks before any other task or run row:

- `mark_task_done` and the webhook path start with it.
- **`record_merge` must change.** It calls `lock_task_status`, which locks the subtask's own run and task rows, before `complete_on_merge_as_tx`. Locking run rows of tasks below afterwards would break the order and could deadlock with a run end. `lock_task_status` therefore locks the subtree.
- **`create_task` locks in the same order.** Today `create_task_on_tx` locks the parent, later the dependency targets, and at the insert the base task (`tasks.base_task_id` is a foreign key, so PostgreSQL takes `FOR KEY SHARE` on it). If a target or the base task is older than the parent, a concurrent closing or cancelling, which locks tasks by id, can deadlock, and PostgreSQL aborts one side. One statement now locks the parent, the base task and the targets together (`ORDER BY id FOR SHARE`), at the place where the parent is locked today. These are all the existing task rows that a creation locks, so the same deadlock between a creation and a cancelling, which is possible today, goes away as well.
- A concurrent `pr.sync` job can't slip through: `record_pr` updates the task row and waits for the lock, and until it has written the number its job is still pending.

### D8: "Mark done" asks when it cancels something or does not know

The button stays "Mark done", because the page can't know the answer without the forge. The work happens on the click, never while the pane is rendered. A task that can't be marked done (`queued`, `running`, already `completed`, deleted) is refused first, as today: no forge call and no confirmation. The status is checked again under the locks. Then:

1. `POST /tasks/{key}/done` reads the states (D7, steps 1 and 2) and computes the result of the walk under the locks. If nothing would be cancelled and no state is unknown, it marks done.
2. Otherwise it writes nothing (`mark_task_done` returns `DbError::ConfirmClosing` with the four lists) and answers 409 with `confirm_dialog`, already open. The button is disabled and shows that it works until the answer arrives.
3. The dialog posts the same URL with the keys it showed as cancelled and as unknown. The server reads the forge and the tree again. It goes on only if every subtask it would cancel was shown as cancelled and every unknown state was shown as unknown. Otherwise step 2 again, with the current lists. A subtask that turned out to be merged needs no new question.

- The dialog goes into its own container next to the details pane (`hx-partial`), outside the live region, so a live update can't remove it.
- Text: title "Mark DF-30 done?". One line per list, only if it is not empty: "Cancels DF-33 (unfinished) and DF-34 (its pull request was closed without a merge). Runs stop and queued messages are discarded.", "Becomes done: DF-32.", "Stays open, its pull request is open: DF-31.", "Stays open, the forge did not answer: DF-35. Try again later, or mark it done by hand.". At most five keys per line, then "and 3 more". Buttons: "Keep task" and "Mark done".
- **Why it also asks for an unknown state:** after the parent is Done nothing closes that subtask later. The board member can wait until the forge answers.
- A merge in the forge can't be confirmed. The docs say what it does.

Alternatives: a preview rendered with the pane (rejected: a forge call per live update); a separate endpoint that loads the preview (rejected: the first POST does the same and needs no second route); always ask (rejected: people learn to click it away); never ask (rejected: a coordinator that is `waiting` usually has running subtasks).

### D9: `create_subtask_on_my_branch` and `send_message` push first

Before the runtime forwards a `create_subtask_on_my_branch` (D11) or `send_message` call, it pushes the commits of the task branch. The subtask then starts, or gets its message, at once, and finds every commit that was made before the call. If the push fails, the control plane refuses the calls that need the commits. Commits made later in the same turn are not in the first checkout; accepted (decided on 2026-12-23).

The code allows it: `DriverRuntimeHandler::handle_mcp_call_tool` (`crates/factory-agent/src/runtime_handler.rs`) already prepares `write_artifact` before it sends the request, and `push_after_turn` (`crates/factory-agent/src/workspace.rs`) does nothing without new commits. Two things are missing: the handler can't reach the pushed state, which is a field of the turn loop, and it registers a call only after its preparation.

**The runtime reports, the control plane decides.** The runtime does not read the arguments. It pushes before these two tools and adds what it found to the request:

```text
ToolCallRequest.task_branch = <n1>          # the final number is assigned when the change is implemented
TaskBranchCheck { string push_failure = 1; bool uncommitted_changes = 2; bool diverged = 3; }
```

- `push_failure` is empty if HEAD is the last pushed commit, else the reason. `diverged` says that the reason is a diverged workspace.
- If `push_failure` is set, `create_subtask_on_my_branch` is always refused, because its subtask always needs the commits.
- `send_message` is refused only if the base task of the target is the caller's task. The runtime can't know that; the control plane can. So an agent with a diverged workspace can still message an unrelated subtask.
- A `send_message` without `task_branch` (read-only workspace, chat, a run that started before the upgrade) is never refused for this reason.

The control plane decides for both tools, although the runtime could refuse the first one itself: the error texts are then in one place, and a refused call is stored and audited like any other. No other tool pushes: not `create_task`, whose task never needs the caller's commits, and not `answer_question`, which the decision does not cover.

**One owner of the push.** A new `BranchPusher` in `crates/factory-agent/src/workspace.rs` holds `last_pushed_sha` and `diverged` behind one async lock, which is held during a push. The turn end, the tool handler and finalize all push through it. So two pushes never run at the same time, and the second one finds the commit already pushed. It also sends the `PushReport` and the timing and stores `last_pushed_sha` in the outbox state, as `push_new_commits` does today. A diverged workspace is not pushed and gives a `push_failure`.

**Order in the handler:**

```text
1. register the call with a new call_id as "not sent", or answer "cancelled" if the turn is interrupted
2. push through BranchPusher, until the first of:
     the push has finished
     30 seconds are over           -> end the push, push_failure = "the push did not finish within 30 seconds"
     the call was dropped          -> end the push, answer the call, send nothing
3. mark the call as "sent" if it is still registered, else answer it and send nothing
4. send ToolCallRequest with task_branch
```

- **Order on the wire:** the `PushReport` goes into the outbox before the request, so the control plane has stored the push when it executes the call. The draft pull request can open earlier than today, which helps the reviewer.
- **Reconnect:** only step 4 creates the request. It is sent again from the outbox with the same `call_id`, and the control plane executes a `call_id` once. The push is not repeated and no second task is created.
- **Time: 30 seconds**, including the wait for another push. The harness must still be waiting when the result comes, or the agent sees an error for a call that is executed, calls again and creates a duplicate. The shortest limit of a supported harness is 60 seconds per tool call: Mistral Vibe, `tool_timeout_sec` in `vibe/core/config/models.py`, default 60, checked in the source of 3.2.8, the pinned version. That leaves 30 seconds for the control plane. A push normally takes seconds. The retries after connection errors (1, 5 and 15 seconds) may not all fit; the push after the turn has them again.
- **Ending a push:** dropping the future ends the git process, because every git command of the runtime has `kill_on_drop` (`crates/factory-agent/src/git.rs`). Only the git command is ended. If it has finished, `BranchPusher` always completes the bookkeeping (last pushed commit, `PushReport`, timing). An ended push sends a timing with `ok = false` and no `PushReport`, as a git command over its time limit does today. The lock is free at once, so no later push waits for it. If the ended push reached the forge after all, the next push of the same commit reports "up to date" and counts as pushed.
- **Dropped calls:** an interrupt answers every open call at once, as today, with "Interrupted by …". A stop of the run (`Cancel`) and every other end of the turn (wall-clock budget, harness crash) drop the calls that are not sent yet and answer them with "the turn has ended; nothing was sent". Calls that were sent stay as today. Step 3 checks and marks under one lock, so a call is either dropped or sent, never both.
- **Stop:** the push is ended when the `Cancel` arrives, so finalize does not wait for it. A stop takes as long as today and stays within `STOP_TIMEOUT_SECONDS` (120 seconds, `crates/df-core/src/run_transition.rs`) in the same cases as today.

**Error texts** (`crates/df-agent-channel/src/tools/delegation.rs`): "Nothing was created" or "Nothing was sent", then that the latest commits are not on the forge and the subtask would not see them, then the reason, then what to do. The prefix `df:` alone does not mean a finding, so the advice depends on the code, the first word of the reason (`crates/df-proto/src/push_reasons.rs`):

| Reason | What to do |
|---|---|
| a push check: `PushCheck::from_reason_code` knows the code | "Fix the findings in your unpushed commits (amend or rebase) and call again. If a human was asked to approve them, end your turn and call again after the approval." |
| `df:non-fast-forward` | "The forge has commits that your branch does not have, or you rewrote commits that are already pushed. Run `git fetch origin`, go back to the pushed commits (`origin/<branch>`), add your changes as new commits and call again." |
| `df:audit-unavailable`, `df:check-failed` | "This is no finding in your commits: the push could not be checked. Call again in a moment." |
| `df:push-too-large` | "Make the push smaller: remove large files from your unpushed commits, or push fewer commits at a time, and call again." |
| `diverged` is set | "The workspace diverged from the forge before this run started, and this run can't push any more. A push is possible again only in a new run. Ask a human with `ask_question`." |
| not finished within 30 seconds | "Call again. If it happens again, push by hand with `git push origin HEAD:<branch>` and then call again." |
| anything else, for example the forge is down | "Call again in a moment. If it still fails, ask a human with `ask_question`." |

The runtime uses the code `df:non-fast-forward` also when git itself rejects the push for this reason (`PushStatus::RejectedNonFastForward`), so the control plane does not read git's output.

**`push.rejected`:** for a rejection by a push check the control plane also queues this message, and the agent gets it at the start of its next turn. Both texts carry the same `df:` findings; the message adds whether a human was asked. If the agent fixes the commits in the same turn, the message would report a problem that no longer exists. So an accepted push of the task branch also discards a `push.rejected` message that was not forwarded yet, where it closes the exception requests today (`push_accepted` in `crates/df-db/src/push_checks.rs`). If the push at the turn end is rejected again, no second message is queued while the first is undelivered, as today.

**Uncommitted changes:** a successful call that concerns a subtask on the caller's branch gets one more sentence if `git --no-optional-locks status --porcelain` is not empty (without the option, the check could take the index lock and disturb a `git add` of the agent): "Your workspace has uncommitted changes; DF-21 does not see them." It is a note and not an error, because leftover files are common. New files that Git does not ignore count too, because a forgotten `git add` is the likely mistake.

**Open run of the subtask (keep-alive):** as today, the message reaches the open run and the agent fetches by itself (`run-orchestration` "Read-only subtask instructions"). The commits are on the forge when the message arrives.

Alternatives:
- **The subtask waits until the creator's turn has ended and its commits are pushed** (the design before 2026-12-23: a signal from the runtime, two columns, a rule in the scheduler). It would also include commits made after the call. Rejected after the review:
  - A push can fail without a message to the parent's agent: non-fast-forward, forge failure, or after the third rejection message. Parent and subtask then wait for each other.
  - One flag per task also holds back answers to questions.
  - A tool call that overlaps the end of the parent's run can set a wait that nothing ends.
- **The runtime refuses the calls itself:** for `send_message` it would have to know the base task of every subtask, also of those from earlier runs. Rejected.
- **`send_message` always goes through, with a warning:** the reviewer would start on old commits and waste the round. Rejected.
- **The agent pushes by hand before the call:** it can forget it. Rejected.

### D10: Agents are taught the new way, in three texts that say the same

A rule that only forbids the dependency on the own task leaves the agent without a way to get a review. So the recipe for it stands where an agent looks: in the base skill, in the playbook the skill comes from, and in the tool descriptions, which the agent sees at the moment of the call. All of them change in one task of the same group as D9 and D11 (task 5.7), because they describe behavior that exists only with them.

**Base skill and playbook, section "Delegating".** The rule "Base subtasks on your own branch (`base_task`: your own key) only when their work belongs into it (iterations of a feature)" names an argument value that is gone, and it forbids the review if it is read literally. It becomes:

> - Use `create_task` for work that does not need the commits on your branch.
> - Use `create_subtask_on_my_branch` when the new task needs your commits: a review of your own work, or, with `writable: true`, an iteration of your feature, whose PR goes into your branch.

The recipe follows it:

> To have your own work reviewed:
> 1. Commit your work.
> 2. Call `create_subtask_on_my_branch` with a reviewer persona. The call pushes your commits and the review starts. If it returns an error because the push failed, nothing was created: fix the cause and call again.
> 3. End your turn. You are woken when the review completes.
> 4. If there are findings, fix them, commit, ask for the next round with `send_message` (it pushes your commits as well), and end your turn.
> 5. Call `complete_task` when no findings are left, not before the review: it fails while the review is open.

Pattern 2.3 of the playbook (iterations) uses the new tool with `writable: true` and `depends_on` for the order. Pattern 2.2 points to the recipe for an agent without a coordinator.

**`create_subtask_on_my_branch` description:**

> Create a subtask that works from the commits on your own branch. Use it when the new task needs your commits: a review of your own work (read-only, the default), or, with writable true, an iteration of your feature, whose pull request goes into your branch. For any other work use create_task. Commit first: the call pushes your commits and the subtask starts from them. If the push fails, nothing is created and the error says what to do. Then end your turn: you are woken when the subtask ends. After a review, fix the findings, commit, ask for the next round with send_message and end your turn. Call complete_task when no findings are left: it fails while the review is open. Returns the new task's key and status.

**`create_task` description**, new sentence at the start of the general text:

> Use it for work that does not need the commits on your branch. If you have the tool create_subtask_on_my_branch, use that one for a review of your own work or an iteration on your branch.

"If you have the tool" is there because chats and read-only subtasks get the same text without the tool.

The `send_message` description says that the call pushes the caller's commits first, and that a message to a subtask on the caller's own branch is not sent if the push fails.

### D11: A separate tool for subtasks on the own branch

Decided by Peter Kurfer on 2026-12-23. For a review of its own work, an agent had to combine three things in `create_task`: its own key as `base_task`, `read_only: true`, and no `depends_on`. Weaker models get one of them wrong. The new tool needs none of them.

**Name: `create_subtask_on_my_branch`.** The working name was `delegate_on_my_branch`. The glossary uses "delegated task" for a task in another project, and this tool never creates one; it creates a **subtask**, the word that `merge_subtask_pr` uses as well. The verb is the one of `create_task`, so an agent that looks for a way to create a task finds both.

**Arguments:**

| Argument | Meaning |
|---|---|
| `persona`, `title`, `prompt` (required) | as in `create_task` |
| `writable` (default `false`) | `false`: the subtask reads the branch and reports, for example a review. `true`: it gets its own branch from the caller's, and its pull request goes into the caller's branch. |
| `depends_on` | as in `create_task`, with the same checks. Iterations of a feature need it: the second waits until the first is done (`docs/content/using/build-a-feature.md`). The description says to leave it out otherwise. |

- `writable` is one positive word for the exception, so the safe case needs no argument. It is stored as the read-only property that exists today.
- **No `base_task`:** it is always the caller's task. A call with `base_task`, `read_only` or `branch` gets the schema error that names the unknown argument.
- **No `issue`:** no described flow links an iteration or a review to an issue. It can be added without a break.

**`create_task` refuses the caller's own key as `base_task`.** Text: "`base_task` can't be your own task. Use `create_subtask_on_my_branch` for a subtask on your branch: it is read-only for a review, or writable with `writable: true`." A chat and a read-only subtask don't have the tool. For them the error stays the invalid base task error of today. Another task as `base_task` works as before, with and without `read_only`. This breaks `create_task` for callers that pass their own key; there is no compatibility path (pre-MVP).

**Who gets it:** every task run with a writable workspace, also on an existing branch, because that branch is the task's own (glossary "Task branch"). `ToolSet::Task` offers every tool that is not chat-only, so nothing is needed there. The tool is added to `READ_ONLY_EXCLUDED_TOOLS` and not to `CHAT_TOOLS` (`crates/df-agent-channel/src/assign.rs`).

**One creation path.** In `crates/df-agent-channel/src/tools/delegation.rs` each tool only turns its arguments into the same request (persona, title, prompt, dependencies, issue, placement). One function then checks the persona, applies the limits, calls `df_db::create_task_on` and maps the errors. Exactly-once execution, the stored call and the audit entry `tool_call.execute` are done by the dispatcher (`crates/df-agent-channel/src/tools.rs`) for every tool by name, so they need no change. The order of checks in the new tool: arguments, then `push_failure`, then the shared path.

**Contract:** the tool set stays v2. It is sent with every run (`Assign.tools`), so no client keeps an old copy, and its file is the place where later changes add tools (`factory-tools` "Tool set v2"). `run-job-tool` modifies that requirement, so this change leaves its text alone. Places that list the tools: the JSON and its `$comment`, `contract/README.md` ("Factory tools"), the constants and tests of `assign.rs`, the dispatcher, the docs (tasks 5.4, 5.7 and 5.12), and the transcript row of `create_task` (`delegation_title` in `crates/df-web/src/transcript/mod.rs`), which must know the second tool.

**`project-links-delegation`** adds `project` to `create_task`. The new tool gets no `project`: a task in another repository can't use the caller's branch. With `project`, `create_task` refuses every `base_task`, so the two rules don't meet.

Alternatives:
- **Keep the own key in `create_task` and only teach it** (the design until this round): three arguments must be right together. Rejected by the decision.
- **Two tools, one for a review and one for an iteration:** the platform has no purpose "review"; a read-only subtask can also be research or a test run (glossary "Read-only subtask"). Rejected.
- **`handoff` as name:** the caller stays responsible for its task and is woken by the subtask, so nothing is handed off. Rejected.

## Risks / Trade-offs

- [An agent picks the wrong one of the two tools] → `create_task` with the own key names the right tool. `create_subtask_on_my_branch` for unrelated work gives a read-only subtask, whose push is rejected. Each description says in one sentence when to use the tool.

- [Merging a feature's pull request stops subtasks that still run, without a question] → Decided by the board. Audit entries name the parent, and a message reopens a cancelled subtask. The build guide says so.
- [Forge down while a parent is merged: subtasks with a pull request stay open below a Done parent, and nothing asks again] → They show up as "needs you" once they wait. A board member marks them done or cancels them.
- [Without webhooks, a merged pull request of a subtask on the parent's branch also blocks the parent's `complete_task`, until a board member marks the subtask done] → Known to Peter Kurfer; handled separately: backlog (proposed at archive). TD-115 describes the related reconcile for missed webhooks.
- [`create_task` in flight while the parent becomes Done] → The new subtask can appear right after the closing and then runs below a Done parent. The same gap exists for cancelling today. The parent's run is stopped or idle at that moment, so it is rare; a board member cancels the subtask.
- [Commits made after the call are missing in the first checkout] → Accepted. The descriptions say to commit first; a later `send_message` pushes and starts the next round.
- [A push now runs inside a tool call] → It normally takes seconds, and it is ended after 30 seconds.
- [An ended push reached the forge, and the agent then rewrites that commit] → The lease still expects the older commit, so the next push is rejected as `df:non-fast-forward`. The error tells the agent to go back to the pushed commits. Pushing the same or newer commits works.
- [An agent whose branch can't be pushed can't message its subtasks on that branch at all] → Intended: they would work on old commits. The error says what to do, and a board member can still message them.
- [A run that started before the upgrade sends no `task_branch`] → Its calls behave as today until the run ends.
- [A subtask that stays open has a Done parent] → As today for "Mark done": its end wakes nobody, its questions go to humans, and with `subtask_merge: parent-agent` it needs a human once in review ("Needs you", "Parent agent gone").
- [Pull request of a subtask into the branch of a merged parent] → It stays open and must be retargeted or closed by a human in the forge. This is not new; closing the subtask would hide it.
- [Long lock lists for a large tree] → Bounded in practice by `tasks.maxDepth` and `tasks.maxOpenSubtasks`; the same as cancelling.

## Migration Plan

No schema change and no backfill. Tasks that are deadlocked or were left open below a Done parent stay as they are; a board member cancels them or marks them done. Rollback: deploy the previous version; closed subtasks stay closed.
