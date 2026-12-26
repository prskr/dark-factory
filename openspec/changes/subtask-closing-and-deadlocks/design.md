# Design

## Context

- **Creation:** `create_task_on_tx` (`crates/df-db/src/tasks.rs`) locks the project row first (`allocate_task_key`), so creations in one project run one after the other. `resolve_dependencies` then reads the targets `FOR SHARE` and counts the unsatisfied ones with `df_core::is_satisfied`. It knows the parent (`NewTask.parent_id`) but does not use it. Only `create_task` passes dependencies; the UI, routines and chats pass none.
- **Done:** two paths raise `TaskEvent::MarkedDone`: `mark_task_done` (board member) and `complete_on_merge_as_tx` (merge webhook, and `merge_subtask_pr` through `record_merge`). A read-only subtask becomes `completed` in `run_ended`, without that event.
- **Cancelling a subtree:** `cancel_subtree` (`crates/df-db/src/tasks/tree.rs`) locks the run rows of all descendants that are not final, then their task rows, reads the statuses again, and applies `Cancelled` parent before child. Because a parent is final before its child reports to it, nobody inside the subtree is woken (ADR-0055).
- **Pull requests:** `tasks` stores the number, the URL and the merge time. It does not store that a pull request was closed, and without webhooks it does not learn of a merge. `ForgeClient::get_pull_request` (`crates/df-core/src/seams.rs`) returns `Open`, `Closed` or `Merged`. A plugin call may take up to `plugins.<name>.callTimeoutSeconds`.
- **UI:** "Mark done" posts at once. `df-web` has the forge client (`WebState.forge`) but may not depend on `df-orchestrator` (`docs/architecture.md`). The details pane is a live region: every change of the task or of a direct subtask renders it again.
- **Starts:** `due_tasks` (`crates/df-db/src/runs.rs`) selects the tasks to start, at every scheduler tick and after a notification. A subtask created during a turn is due at once, but the runtime pushes only at the end of the turn, before it reports `RUN_PHASE_AWAITING_INPUT` (`crates/factory-agent/src/runner/turns.rs`), and in finalize.
- **Messages:** `claim_held_back_messages` (`crates/df-db/src/tasks.rs`) hands the waiting messages to the runtime when a run starts and between turns. Every message stores its author; for an agent that includes the id of its task.

## Goals / Non-Goals

**Goals:**
- `create_task` creates no task whose own dependencies form a deadlock with the open subtasks of the tasks above it.
- After a parent becomes Done, its subtasks have a true status, and no open pull request loses its task.
- One walk and one lock order for cancelling and closing a subtree.
- A subtask on its parent's branch does not start while its parent is still at work.

**Non-Goals:**
- Every case in which a parent waits for good. Example: P creates A, and B with a `done` dependency on A. A completes without a pull request and stays `in_review`, so B never starts and P can't complete until a board member marks A done. No edge is wrong when B is created. `subtask-without-pr-done` (proposal on `main`, not built yet) solves it when A never pushed.
- `complete_task` with a subtask whose pull request was merged or closed without a webhook: backlog (proposed at archive). See Risks.
- A tool for the parent's agent to close subtasks: DF-110.
- A separate tool for subtasks on the own branch: rejected for now by Peter Kurfer on 2026-12-23; it can follow if agents forget `base_task`.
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
- Waiting for the parent's turn (D9) is no edge: a turn ends by itself.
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
| `OwnTask` | "it is your own task. You can't complete while the new task is open, so it would never start. Leave this dependency out. If the new task needs your commits, set `base_task` to your own key: it then starts after your turn." |
| `Above` | "it is a task above yours and can't complete before your subtasks have finished, so the new task would never start. Create it without this dependency, or leave the work to your parent and say so in your completion summary." |
| `WaitsForCaller` | "it waits, directly or through other tasks, for your task or a task above it, so both would wait forever. Create the new task without this dependency, or leave the work to your parent and say so in your completion summary." |
| `Chat` | "a chat never completes. Create the task without this dependency." |

In the description of `create_task` in `contract/mcp/factory-tools.v2.json` these parts change, next to the recipe of D10:
- Kind `done` means "that task is done: its pull request merged, marked done by a board member, or closed with its parent task". Today it leaves the last case out.
- `depends_on` states what is refused.
- `read_only` advises to add the base task to `depends_on`. This leads into the deadlock when the base task is the caller's own task, so the sentence gets "unless it is your own task".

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
- **DF-110** will only cancel a subtask, so `cancel_subtree` is enough for it.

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

### D8: "Mark done" asks once when it cancels something or does not know

The button stays "Mark done", because the page can't know the answer without the forge. The work happens on the click, never while the pane is rendered. A task that can't be marked done (`queued`, `running`, already `completed`, deleted) is refused first, as today: no forge call and no confirmation. The status is checked again under the locks. Then:

1. `POST /tasks/{key}/done` reads the states (D7, steps 1 and 2) and computes the result of the walk under the locks. If nothing would be cancelled and no state is unknown, it marks done.
2. Otherwise it writes nothing (`mark_task_done` returns `DbError::ConfirmClosing` with the cancelled and the unknown subtasks) and answers 409 with `confirm_dialog`, already open. The button is disabled and shows that it works until the answer arrives.
3. The dialog posts the same URL with `confirmed`, and nothing else. The server reads the forge and the tree again and closes by the current state. It never asks a second time.

- The dialog goes into its own container next to the details pane (`hx-partial`), outside the live region, so a live update can't remove it.
- Text: title "Mark DF-30 done?". One line per list, only if it is not empty: "Cancels DF-33 (unfinished) and DF-34 (its pull request was closed without a merge). Runs stop and queued messages are discarded." and "DF-35 stays open, the forge did not answer. Try again later, or mark it done by hand." (several: "DF-35 and DF-36 stay open, … mark them done by hand."). Buttons: "Keep task" and "Mark done".
- **Why it also asks for an unknown state:** after the parent is Done nothing closes that subtask later. The board member can wait until the forge answers.
- A merge in the forge can't be confirmed. The docs say what it does.

Alternatives: the confirmation carries what the dialog showed, and the server asks again after a change (rejected by Peter Kurfer on 2026-12-23: too much for a rare case, see Risks); a preview rendered with the pane (rejected: a forge call per live update); always ask (rejected: people learn to click it away); never ask (rejected: a coordinator that is `waiting` usually has running subtasks).

### D9: A subtask on its parent's branch waits for the parent's turn

Decided by Peter Kurfer on 2026-12-23. A subtask whose base task is its parent starts only when the parent is not at work. A message of the parent's agent to such a subtask waits in the same way. The rule is derived from rows that exist: no column, no protocol message, no dependence on the result of the push.

**When the parent is at work.** One SQL function answers it for both queries below, as `project_image_usable` does for images:

| Run of the parent | Holds back | Why |
|---|---|---|
| `pending`, `provisioning`, `connecting`, `preparing` | yes | a turn is about to start |
| `running` | yes | in a turn, or pushing after it |
| `awaiting_input` with an undelivered message | yes | the next turn is about to start |
| `awaiting_input` | no | the runtime has pushed before it reports this state |
| `awaiting_job` (`run-job-tool`) | no | the turn has ended and its commits are pushed; the function lists the states that hold back, so this one needs no change |
| `finalizing` | yes | the last push runs here |
| no run, or a final one | no | no turn is open; a later run of the parent can still push (see Risks) |

- **A parent that gets its next turn at once:** if the runtime already has the message, the run stays `running`. If not, the run is `awaiting_input` with an undelivered message until the next turn starts. The row for this case is necessary: a `push.rejected` message is queued while the runtime pushes, just before it reports `awaiting_input`. Without the row, the subtask could start in that gap.
- **Nothing holds the subtask back for good.** A turn ends by itself, by a stop, by the wall-clock budget or with a lost sandbox. A run that never connects ends at the connect timeout, and a stopped or finalizing run at its hard stop (`list_overdue_runs`). An undelivered message in `awaiting_input` starts a turn, or the run ends. If the parent is itself held back by its own parent, the same holds one level up, and the tree has an end. The subtask is also free when the parent becomes final, because its run ends.

**First start.** `due_tasks` gets one more condition: a task is not due while its parent is its base task and at work, if it has undelivered messages and each of them is its assignment (`task.assigned`) or a message of the parent's agent. This covers the first start and a later round without an open run. The scheduler tick finds the task when the parent's turn is over; the start needs no notification.

**Open run.** `claim_held_back_messages` leaves out the messages of the parent's agent while the parent is at work, unless the run of the subtask is still `preparing`. Other messages pass. Sessions have no tick, so the session of the subtask must hear that the parent's turn or run has ended. This event exists: every change of a run's state publishes `RunChanged` with the id of its task. The session treats a `RunChanged` of its parent like a message queued for its own task, if the parent is its base task. It must subscribe before it looks for messages the first time; today it subscribes afterwards, so it could miss the event during a reconnect. The idle deadline does not end the run meanwhile, because it never ends a run with an undelivered message.

**Who does not wait:**
- **A board member's message, and an answer to a question.** Their authors are a human and `request.decided`. The author decides; there is no flag.
- **A run that starts gets all messages.** If a board member writes to a subtask that waits for its first start, the run starts at once, with the assignment and the message. Without this rule the agent would get the message without its assignment. A run also keeps its messages if the parent starts a new turn while the sandbox of the subtask starts; otherwise that run would end without a turn.
- **A resume** after a rate limit or an infrastructure failure, if all messages were delivered.
- **Subtasks with another base task or none:** they start at once, as today.

**Iterations** follow the same rule. An iteration that waits for the merge of the one before it becomes `queued` in the turn in which the parent merges, and starts after that turn.

**Status:** the waiting subtask is `queued`. With an open run the task is `running` and its run `awaiting_input`, as today for a message that is on its way. No new text on the page.

Alternatives:
- **Push at the call** (the design before): the runtime pushes before it forwards the call, and the subtask starts at once. Rejected: an agent often creates the review while it is still at work, so the review would check unfinished work. It also needed a protocol field, a time limit and error texts for each push failure.
- **A stored wait that the end of the turn clears** (an earlier design): a tool call that overlaps the end of the run could set a wait that nothing clears. A rule that is derived at every start can't go stale. Rejected.

### D10: Agents are taught the review of their own work

The base skill, the playbook and the description of `create_task` say the same. The rule "Base subtasks on your own branch (`base_task`: your own key) only when their work belongs into it (iterations of a feature)" forbids the review if it is read literally. In "Delegating" it becomes:

> - Base a subtask on your own branch (`base_task`: your own key) only when it needs your commits: a review of your own work, or an iteration of your feature. It starts after your turn has ended.
> - To have your own work reviewed, create the review as the **last step**, when all work is finished and committed: `create_task` with a reviewer persona, `base_task`: your own key and `read_only: true`. Then end your turn; the review starts after it. If it has findings, fix them, commit, ask for the next round with `send_message` and end your turn. Call `complete_task` when no findings are left.

**`create_task` description:** "Without depends_on it starts at once" gets "unless base_task is your own key: then it starts after your turn". The recipe follows in the words of the second bullet. The `base_task` argument names both uses of the own key. **`send_message` description:** "A message to a subtask on your own branch is delivered after your turn has ended, so commit first."

`wake-parent-on-stopped-subtask` edits other sentences of the same texts; they stay. The rules fit together: a parent that ends its turn with an open review has an open subtask, so it does not stall.

**No changes to check.** The read-only instructions (`read_only_subtask_instructions` in `crates/df-agent-channel/src/assign.rs`) say "Few or no commits ahead of `<branch>` are no reason to stop". The sentence was added by `read-only-subtasks` (its design D7) for a base task that is already merged: nothing is ahead then, but the prompt may ask to research or test the merged code. It stays right for such prompts and is wrong for a check of changes. It becomes: "If your prompt asks you to check changes and there are none, say so in the summary and complete. For any other work, few or no commits ahead of `<branch>` are no reason to stop." This names no purpose, as `run-orchestration` "Read-only subtask instructions" demands.

## Risks / Trade-offs

- [A push fails and the parent gets no new turn: the forge is down, the push is no fast-forward, or it is the fourth rejection in a row] → Accepted. The subtask starts on older commits. If they contain no changes, it reports that (D10). After a turn, a finding of a push check gives the parent `push.rejected` and a new turn, so the subtask still waits.
- [The parent's run has ended and the parent gets a new run, for example after a lost sandbox or a rejection of the last push] → Accepted. The subtask can start before that run and then works on older commits. A `queued` parent does not hold it back.
- [An agent waits for its subtask inside the same turn] → The subtask can't start before the turn ends, at the latest by the budget. The description of `create_task` already says to end the turn and not to poll.
- [An agent forgets `base_task` or `read_only` for a review] → The reviewer gets a checkout without the commits. The three texts say what to set; a separate tool can follow.
- [A subtask changes between the dialog and the confirmation of "Mark done"] → It can be cancelled although the dialog did not show it. The time is short, and a message reopens it.
- [Merging a feature's pull request stops subtasks that still run, without a question] → Decided by the board. Audit entries name the parent, and a message reopens a cancelled subtask. The build guide says so.
- [Forge down while a parent is merged: subtasks with a pull request stay open below a Done parent, and nothing asks again] → They show up as "needs you" once they wait. A board member marks them done or cancels them.
- [Without webhooks, a merged pull request of a subtask on the parent's branch also blocks the parent's `complete_task`, until a board member marks the subtask done] → Known to Peter Kurfer; handled separately: backlog (proposed at archive). TD-115 describes the related reconcile for missed webhooks.
- [`create_task` in flight while the parent becomes Done] → The new subtask can appear right after the closing and then runs below a Done parent. The same gap exists for cancelling today. The parent's run is stopped or idle at that moment, so it is rare; a board member cancels the subtask.
- [A subtask that stays open has a Done parent] → As today for "Mark done": its end wakes nobody, its questions go to humans, and with `subtask_merge: parent-agent` it needs a human once in review ("Needs you", "Parent agent gone").
- [Pull request of a subtask into the branch of a merged parent] → It stays open and must be retargeted or closed by a human in the forge. This is not new; closing the subtask would hide it.
- [Long lock lists for a large tree] → Bounded in practice by `tasks.maxDepth` and `tasks.maxOpenSubtasks`; the same as cancelling.

## Migration Plan

One migration creates the SQL function of D9. No table changes and no backfill. Tasks that are deadlocked or were left open below a Done parent stay as they are; a board member cancels them or marks them done. Rollback: deploy the previous version, which ignores the function; closed subtasks stay closed.
