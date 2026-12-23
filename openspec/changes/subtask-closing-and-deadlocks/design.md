# Design

## Context

- **Creation:** `create_task_on_tx` (`crates/df-db/src/tasks.rs`) locks the project row first (`allocate_task_key`), so creations in one project run one after the other. `resolve_dependencies` then reads the targets `FOR SHARE` and counts the unsatisfied ones with `df_core::is_satisfied`. It knows the parent (`NewTask.parent_id`) but does not use it. Only `create_task` passes dependencies; the UI, routines and chats pass none.
- **Done:** two paths raise `TaskEvent::MarkedDone`: `mark_task_done` (board member) and `complete_on_merge_as_tx` (merge webhook, and `merge_subtask_pr` through `record_merge`). A read-only subtask becomes `completed` in `run_ended`, without that event.
- **Cancelling a subtree:** `cancel_subtree` (`crates/df-db/src/tasks/tree.rs`) locks the run rows of all descendants that are not final, then their task rows, reads the statuses again, and applies `Cancelled` parent before child. Because a parent is final before its child reports to it, nobody inside the subtree is woken (ADR-0055).
- **Pull requests:** `tasks` stores the number, the URL and the merge time. It does not store that a pull request was closed, and without webhooks it does not learn of a merge. `ForgeClient::get_pull_request` (`crates/df-core/src/seams.rs`) returns `Open`, `Closed` or `Merged`. A plugin call may take up to `plugins.<name>.callTimeoutSeconds`.
- **UI:** "Mark done" posts at once. `df-web` has the forge client (`WebState.forge`) but may not depend on `df-orchestrator` (`docs/architecture.md`). The details pane is a live region: every change of the task or of a direct subtask renders it again.
- **Turn end in the runtime** (`crates/factory-agent/src/runner/turns.rs`): `run_turn` sends `TurnEnded`, pushes new commits (`push_new_commits`, with a `PushReport` if it tried), and then either starts the next turn at once, if a prompt is queued, or reports `AwaitingInput`. At the end of the run, finalize pushes again and `RunReport.workspace.task_branch_pushed` says whether the branch is on the remote.
- **Queued messages:** a new run delivers the undelivered messages. A session with an open run takes them with `claim_held_back_messages` (`crates/df-db/src/tasks.rs`) between turns. Both react to the notification `TaskMessageQueued`.

## Goals / Non-Goals

**Goals:**
- `create_task` creates no task whose own dependencies form a deadlock with the open subtasks of the tasks above it.
- After a parent becomes Done, its subtasks have a true status, and no open pull request loses its task.
- One walk and one lock order for cancelling and closing a subtree.
- An agent can have its own work reviewed: the subtask sees the commits of the turn that created or messaged it.

**Non-Goals:**
- Every case in which a parent waits for good. Example: P creates A, and B with a `done` dependency on A. A completes without a pull request and stays `in_review`, so B never starts and P can't complete until a board member marks A done. No edge is wrong when B is created. `subtask-without-pr-done` solves it when A never pushed.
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
- The wait for the parent's push (D9) is no edge. It ends with a turn, not with a Completion.

Alternatives:
- **Refuse only the own task and the tasks above it:** about 20 lines less, but it misses the example "P creates A, and B that awaits A; A creates C that awaits B". Rejected.
- **A recursive SQL query:** one round trip less, but a second copy of `is_satisfied` and tests only with PostgreSQL. Rejected.
- **Check when `complete_task` fails:** too late, the agent already waits. Rejected.

### D2: A typed error and an advice per reason

`DbError::InvalidDependency(String)` becomes `InvalidDependency { key, problem }` with the problems `Unknown`, `Twice`, `Chat`, `OwnTask`, `Above` and `WaitsForCaller`. `crates/df-agent-channel/src/tools/delegation.rs` turns each into a text:

| Problem | Text after "invalid dependency `<key>`: " |
|---|---|
| `Unknown`, `Twice` | as today |
| `OwnTask` | "it is your own task. You can't complete while the new task is open, so it would never start. Leave this dependency out. If the new task needs your commits, set `base_task` to your own key: it then starts when your turn has ended and your commits are pushed." |
| `Above` | "it is a task above yours and can't complete before your subtasks have finished, so the new task would never start. Create it without this dependency, or leave the work to your parent and say so in your completion summary." |
| `WaitsForCaller` | "it waits, directly or through other tasks, for your task or a task above it, so both would wait forever. Create the new task without this dependency, or leave the work to your parent and say so in your completion summary." |
| `Chat` | "a chat never completes. Create the task without this dependency." |

The description of `create_task` in `contract/mcp/factory-tools.v2.json` gets the short recipe of D10, and three of its arguments change:
- `depends_on` states what is refused.
- `base_task` says: with your own key, commit first and end your turn; the task starts when the turn has ended and your commits are pushed. The general text "Without depends_on it starts at once" names this exception.
- `read_only` keeps "add the base task to `depends_on`" only for a base task that is another task.

The results of `create_task` and `send_message` name the wait when there is one, so the agent does not poll for a subtask that can't start before its turn ends.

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
2. states  = ask the forge for all of them in parallel, at most 3 s in total        (no transaction open)
3. transaction: lock the subtree, read statuses and pull requests again, close with the states
```

- **What changed in between:** the database wins. A recorded merge or a final status is taken from the row. A subtask or pull request that is new, or whose number is not in `states`, has no answer and stays open. If a new subtask has no pull request, its status decides as usual. A pull request that was closed, reopened or merged on the forge in the seconds between steps 2 and 3 is closed by the older answer; accepted, and a message reopens the task.
- **All three paths ask:** "Mark done", the merge webhook and `merge_subtask_pr`. The webhook must ask too: with webhooks, merges are recorded, but a closing is not. A different rule per path would also give different results for the same tree. `merge_subtask_pr` asks after the forge merged and before `record_merge` opens its transaction.
- **3 seconds in total**, not the plugin's timeout: the webhook is answered only after it is applied, so the forge waits for us, and so does a board member at the button. The delivery timeouts of the forges are (unverified); task 3.1 checks them. A webhook without any subtask to ask for makes no call.
- **Where it lives:** `df-web`, `df-orchestrator` and `df-agent-channel` all need step 2, and `df-web` may not depend on `df-orchestrator`. It is a function over the `ForgeClient` trait in `crates/df-core/src/forge.rs`; step 1 is in `df-db`.
- **Not polling:** this is one read at the moment of closing. ADR-0052 rejects a loop that asks the forge again and again to replace webhooks; the amendment there says so.

`lock_subtree` is the first half of today's `cancel_subtree`: all run rows of the root and its descendants that are not final, ordered by id, then their task rows, ordered by id (ADR-0055). Every path that closes takes these locks before any other task or run row:

- `mark_task_done` and the webhook path start with it.
- **`record_merge` must change.** It calls `lock_task_status`, which locks the subtask's own run and task rows, before `complete_on_merge_as_tx`. Locking run rows of tasks below afterwards would break the order and could deadlock with a run end. `lock_task_status` therefore locks the subtree.
- A concurrent `pr.sync` job can't slip through: `record_pr` updates the task row and waits for the lock, and until it has written the number its job is still pending.

### D8: "Mark done" asks when it cancels something or does not know

The button stays "Mark done", because the page can't know the answer without the forge. The work happens on the click, never while the pane is rendered:

1. `POST /tasks/{key}/done` reads the states (D7, steps 1 and 2) and computes the result of the walk under the locks. If nothing would be cancelled and no state is unknown, it marks done.
2. Otherwise it writes nothing (`mark_task_done` returns `DbError::ConfirmClosing` with the four lists) and answers 409 with `confirm_dialog`, already open. The button is disabled and shows that it works until the answer arrives.
3. The dialog posts the same URL with the keys it showed as cancelled and as unknown. The server reads the forge and the tree again. It goes on only if every subtask it would cancel was shown as cancelled and every unknown state was shown as unknown. Otherwise step 2 again, with the current lists. A subtask that turned out to be merged needs no new question.

- The dialog goes into its own container next to the details pane (`hx-partial`), outside the live region, so a live update can't remove it.
- Text: title "Mark DF-30 done?". One line per list, only if it is not empty: "Cancels DF-33 (unfinished) and DF-34 (its pull request was closed without a merge). Runs stop and queued messages are discarded.", "Becomes done: DF-32.", "Stays open, its pull request is open: DF-31.", "Stays open, the forge did not answer: DF-35. Try again later, or mark it done by hand.". At most five keys per line, then "and 3 more". Buttons: "Keep task" and "Mark done".
- **Why it also asks for an unknown state:** after the parent is Done nothing closes that subtask later. The board member can wait until the forge answers.
- A merge in the forge can't be confirmed. The docs say what it does.

Alternatives: a preview rendered with the pane (rejected: a forge call per live update); a separate endpoint that loads the preview (rejected: the first POST does the same and needs no second route); always ask (rejected: people learn to click it away); never ask (rejected: a coordinator that is `waiting` usually has running subtasks).

### D9: Subtasks on the parent's branch wait for its push

One wait per subtask covers the first start and the messages. It needs one message from the runtime, two columns and one SQL function.

**Signal.** After the push step of every turn the runtime sends a new message `TaskBranchState { bool pushed = 1; }` (`AgentMessage.task_branch_state = <n1>`; the final number is assigned when the change is implemented). `pushed` means that HEAD is the last pushed commit, the same comparison as `RunReport.workspace.task_branch_pushed`. `AwaitingInput` is not enough: the runtime skips it when a prompt is already queued, and it does not say whether the push worked. A missing `PushReport` is not enough either: it also happens in a diverged workspace.

**Columns on `tasks`.**
- `branch_pushed_at`: when the runtime last said that everything is pushed. Set from `TaskBranchState { pushed: true }` and from a run end with `task_branch_pushed`.
- `waits_for_push_since`: set on a subtask when its parent's agent creates it, or sends it a message, during a turn and `base_task_id = parent_id`. "During a turn" means that the calling run is not `awaiting_input` and has not ended, so a tool call that finishes after an interrupt does not set it. A board member's message clears it.

**Rule**, as the SQL function `waits_for_parent_push(task)`, like `project_image_usable`:

```text
waits_for_push_since is set
  and the base task is not completed, failed or cancelled
  and (branch_pushed_at of the base task is null or older than waits_for_push_since)
```

**Used in three places:** `due_tasks` (`crates/df-db/src/runs.rs`) starts no run, `claim_held_back_messages` gives an open run no message, and the task page shows the reason. When the signal or the end of the parent's run arrives, the control plane publishes `TaskMessageQueued` and `TaskChanged` for its waiting subtasks, so the scheduler, the open session and the page react at once.

- **No new lock:** the parent's session writes only the parent's row, and `create_task` and `send_message` write only the subtask's. The times come from one database clock. In the worst case of a race the subtask waits until the parent's next turn or run end, which is at most the keep-alive window away.
- **Status:** none is added. `queued` fits, as for "Runs wait for the project image"; a task that also awaits a dependency is `awaiting_dependencies` first. A message to a subtask with an open run makes it `running`, as today. The line in "Now" gives the reason.
- **Failed or rejected push:** the wait goes on. The runtime tries again after each turn and at the run end, and a rejection wakes the parent's agent with `push.rejected`.
- **Turn followed at once by another turn:** the subtask starts after the first one. The runtime sends the signal before the next turn starts. The commits of the turn that asked for the review are there; waiting longer could take many turns.
- **Run ends without a normal turn end:** finalize pushes also after a failed, stopped or limited run, so the wait normally ends with the run. If the sandbox is lost, the next run pushes what is left. If the parent becomes `failed` or another final status, nobody will push, and the subtask starts from what is on the forge.
- **Way out for the rest** (diverged workspace, push rejected for good): a board member's message to the subtask starts it at once, and the page says so. A board member can also fix the parent or cancel the subtask.
- **Keep-alive:** stays as it is. A message to an open run goes to the existing checkout, and the agent fetches it itself (`run-orchestration` "Read-only subtask instructions"). New is only that the message arrives after the push, so the fetch finds the commits. An open run with a waiting message is not released as idle, because it has an undelivered message.
- **Writable subtasks** follow the same rule. `docs/content/using/build-a-feature.md` and the scripts `crates/fake-acp-agent/scripts/task-tree.yaml` and `read-only.yaml` create their subtasks and then end the turn, so no described flow needs an immediate start. In `task-tree.yaml` the first iteration starts a little later.
- **Answers to questions** don't wait: a blocked subtask holds a run open, and the answer usually needs no new commit.

Alternatives:
- **A new dependency kind "pushed" or a parameter:** the agent must know and use it, and it does not cover messages. Rejected (decided on 2026-12-23).
- **Wait until the parent is idle** (read its run state, no signal): waits through every following turn and can't see a failed push. Rejected.
- **The parent's session clears a flag on each subtask:** locks parent and then child, against the order of a child that ends (child, then parent). Rejected.
- **Push inside `create_task`:** the tool runs in the control plane, which can't push, and commits made later in the turn would be missing. Rejected.

### D10: Agents are taught the new way, in three texts that say the same

A rule that only forbids the dependency on the own task leaves the agent without a way to get a review. So the recipe for it stands where an agent looks: in the base skill, in the playbook the skill comes from, and in short form in the `create_task` description, which the agent sees at the moment of the call. All three change in one task of the same group as D9 (task 5.9), because they describe behavior that exists only with D9.

**Base skill and playbook, section "Delegating".** The rule "Base subtasks on your own branch … only when their work belongs into it (iterations of a feature)" forbids the review if it is read literally. It becomes:

> Base a subtask on your own branch (`base_task`: your own key) only when it needs your commits: an iteration of a feature, whose PR goes into your branch, or a review of your own work. Other work targets the default branch.

The recipe follows it:

> To have your own work reviewed:
> 1. Commit your work.
> 2. Call `create_task` with a reviewer persona, `base_task` set to your own key and `read_only: true`. Leave `depends_on` out: a dependency on your own task is refused.
> 3. End your turn. The review starts when your commits are pushed, and you are woken when it completes.
> 4. If there are findings, fix them, commit, ask for the next round with `send_message`, and end your turn.
> 5. Call `complete_task` when no findings are left, not before the review: it fails while the review is open.

**`create_task` description**, added to the general text (the argument texts of D2 stay short):

> To have your own work reviewed: commit, create the review with base_task set to your own key and read_only true, without depends_on, and end your turn. It starts when your commits are pushed, and you are woken when it completes. Fix the findings, commit, ask for the next round with send_message and end your turn. Call complete_task when no findings are left: it fails while the review is open.

The `send_message` description says that a message to a subtask on the own branch is delivered after the turn, once the commits are pushed. Today it says "delivered between turns".

## Risks / Trade-offs

- [Merging a feature's pull request stops subtasks that still run, without a question] → Decided by the board. Audit entries name the parent, and a message reopens a cancelled subtask. The build guide says so.
- [Forge down while a parent is merged: subtasks with a pull request stay open below a Done parent, and nothing asks again] → They show up as "needs you" once they wait. A board member marks them done or cancels them.
- [Without webhooks, a merged pull request of a subtask on the parent's branch also blocks the parent's `complete_task`, until a board member marks the subtask done] → Known to Peter Kurfer; handled separately: backlog (proposed at archive). TD-115 describes the related reconcile for missed webhooks.
- [`create_task` in flight while the parent becomes Done] → The new subtask can appear right after the closing and then runs below a Done parent. The same gap exists for cancelling today. The parent's run is stopped or idle at that moment, so it is rare; a board member cancels the subtask.
- [An agent waits inside its turn for a subtask on its own branch] → The subtask can't start before the turn ends, so this lasts until the turn budget is used up. The tool result and the description say to end the turn.
- [A board member sends a note to a waiting subtask and starts it too early] → The page says that a message starts it now. A parent's later message brings the next round.
- [A subtask that stays open has a Done parent] → As today for "Mark done": its end wakes nobody, its questions go to humans, and with `subtask_merge: parent-agent` it needs a human once in review ("Needs you", "Parent agent gone").
- [Pull request of a subtask into the branch of a merged parent] → It stays open and must be retargeted or closed by a human in the forge. This is not new; closing the subtask would hide it.
- [Long lock lists for a large tree] → Bounded in practice by `tasks.maxDepth` and `tasks.maxOpenSubtasks`; the same as cancelling.

## Migration Plan

- One forward-only migration: the two nullable columns and the SQL function of D9. Existing subtasks have no wait. No backfill: tasks that are deadlocked or were left open below a Done parent stay as they are.
- A run that started before the upgrade has an old runtime that sends no `TaskBranchState`. Its subtasks start at the end of that run.
- Rollback: restore the database backup taken before the upgrade (`docs/content/operations/upgrades.md`); there are no down migrations.
