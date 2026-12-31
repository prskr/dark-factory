# Task status machine

Every change of `tasks.status` is the result of one event passed to `transition` in
[`task_transition.rs`](../src/task_transition.rs) (ADR-0055). The diagram is written by hand from the
arms of that function; the test `the_status_diagram_names_every_status_and_event` checks that every
`TaskStatus` and every `TaskEvent` appears in it.

```mermaid
stateDiagram-v2
    [*] --> awaiting_dependencies: Created (a dependency is unsatisfied)
    [*] --> queued: Created
    awaiting_dependencies --> queued: DependencySatisfied (the last one)
    awaiting_dependencies --> awaiting_dependencies: MessageQueued (never ran)
    queued --> running: RunStarted
    rate_limited --> running: RunStarted
    queued --> waiting: MessageWithdrawn (no message left)
    running --> waiting: TurnEnded (no message waits)
    waiting --> running: TurnStarted
    running --> in_review: RunEnded (completed)
    running --> completed: RunEnded (completed, subtask without a pull request)
    running --> waiting: RunEnded (end_turn, cancelled)
    running --> blocked: RunEnded (blocked)
    running --> limit_reached: RunEnded (limit_reached)
    running --> rate_limited: RunEnded (rate_limited, resume time)
    running --> queued: RunEnded (infrastructure failure, resume time; or a message waits)
    running --> failed: RunEnded (failed, or no resume left)
    waiting --> queued: MessageQueued
    in_review --> queued: MessageQueued
    blocked --> queued: MessageQueued
    failed --> queued: MessageQueued
    rate_limited --> queued: MessageQueued
    limit_reached --> queued: MessageQueued
    completed --> queued: MessageQueued
    cancelled --> queued: MessageQueued
    queued --> running: MessageQueued (the run is connected)
    awaiting_dependencies --> completed: MarkedDone
    waiting --> completed: MarkedDone
    blocked --> completed: MarkedDone
    in_review --> completed: MarkedDone
    rate_limited --> completed: MarkedDone
    limit_reached --> completed: MarkedDone
    failed --> completed: MarkedDone
    cancelled --> completed: MarkedDone
    running --> completed: MarkedDone (the PR was merged)
    queued --> completed: MarkedDone (the PR was merged)
    awaiting_dependencies --> cancelled: Cancelled
    queued --> cancelled: Cancelled
    running --> cancelled: Cancelled
    waiting --> cancelled: Cancelled
    blocked --> cancelled: Cancelled
    in_review --> cancelled: Cancelled
    rate_limited --> cancelled: Cancelled
    limit_reached --> cancelled: Cancelled
    failed --> cancelled: Cancelled
```

## Events

| Event | Raised by | Effect on the status |
| --- | --- | --- |
| `Created` | `create_task` | `awaiting_dependencies` or `queued` |
| `MessageQueued` | a message of a human, an agent, the system or a webhook | `running` for a connected run, `awaiting_dependencies` for a task that never ran and still waits, else `queued` |
| `MessageWithdrawn` | a human deletes a queued message | `queued` → `waiting` when no message is left |
| `RunStarted` | the scheduler | `running` |
| `TurnStarted`, `TurnEnded` | the idle phase of the run | `waiting` ⇄ `running`; the end of a turn of a child can be a stall (below) |
| `RunEnded` | the end of a run | by outcome; a cancelled or done task stays so, a waiting message requeues |
| `MarkedDone` | a human, the merge of the pull request, or the closing of a subtask whose parent task became Done (below) | `completed` |
| `Cancelled` | a board member (`CancelledBy::Board`), the agent of the parent task (`ParentAgent`, no `NotifyParent`); also `Ancestor { via }` for each descendant of the cancelled task (below) | `cancelled` |
| `DependencySatisfied` | an effect of the target's completion or done | `awaiting_dependencies` → `queued` with the last dependency |
| `ChildEnded` | an effect of a child's completion, done, failure or cancel | none; queues a `task.child_ended` message, which is a `MessageQueued` (also on an archived chat: it makes the chat `queued`, or `running` while its idle run is still connected; no run starts while the chat is archived) |
| `ChildStalled` | an effect of a child's turn end (a stall, below) | none; queues a `task.child_stalled` message, which is a `MessageQueued` (not on a parent that is Done, `cancelled`, `failed` or an archived chat) |
| `Archived` | a human archives a chat | none; rejected while the chat is `queued` or `running` or has a pending request; sets `archived_at`; the effect outside the state machine: the run waiting in `awaiting_input` gets `ReleaseIdle` and is released even if messages wait (they stay queued until the unarchive) |
| `Unarchived` | a human unarchives a chat | none, or `queued` as for `MessageQueued` when a message waits; clears `archived_at` |

A subtask without a pull request has none that could wait for review: a read-only subtask (a task
of kind `task` with a read-only workspace), or a task of kind `task` whose parent is a task of the
same project, with no pull request, not started on an existing branch, with no recorded push of
its task branch, whatever the verdict (a refused push can have reached the forge and can leave a
pending exception request), and not the base task of another task, whose branch the control
plane writes through the forge (`TaskSnapshot.has_no_pull_request`; the runtime's
`task_branch_pushed` report is no evidence of a push, only the recorded pushes count). Its
`RunEnded` with outcome `completed`
makes it `completed` instead of `in_review`, enqueues no `pr.sync` job and closes its open requests
as `MarkedDone` does (without the audit entry). A waiting message still makes it `queued`; a
cancelled task stays `cancelled`.

A task of kind `chat` rejects `MarkedDone` and `Cancelled` (`Rejected::Chat`); `Archived` and
`Unarchived` are rejected for kind `task`.

## Effects of events on other tasks

`RunEnded` (completed), `MarkedDone` and `Cancelled` raise events on other tasks in the same
transaction, dependents first, then the parent:

| Event | `RecordFirst` | `NotifyDependents` | `NotifyParent` |
| --- | --- | --- | --- |
| `RunEnded` with outcome `completed` | `first_completed_at` | yes | completed |
| `RunEnded` with outcome `completed`, subtask without a pull request that becomes `completed` | `first_completed_at` and `first_done_at` | once | completed (one message for both) |
| `RunEnded` ending in `failed` | | | failed |
| `MarkedDone` | `first_done_at` | yes | done |
| `Cancelled` | | | cancelled |

A `MarkedDone` of a subtask closed with its parent (`DoneBy::Parent { via }`) has the effects of a
merge: it stops the active run, satisfies dependents and wakes the parent, and its `task.done`
audit entry names `via`, the key of the task that became Done, instead of a login.

## Stalls

A child **stalls** when its turn ends (`TurnEnded`, `running` → `waiting`, no undelivered message)
and nothing else will continue it (design D2 of `wake-parent-on-stopped-subtask`): the last turn
was not interrupted and answered no board member's message — a turn started only by an automatic
resume (`run.resumed`) counts as answering what the turn before it answered —, no question or
approval request of the task is pending, blocking or not, and no subtask is open. The applier
reads these facts only for `TurnEnded` (`TaskSnapshot.stall_facts`); the end of a run never is a
stall, so a stopped run, a run without a turn and a run that ends at a limit raise none.

`Transition.stalls_in_a_row` counts the stalls in a row (design D3), stored as
`tasks.stalls_in_a_row`: up by one with each stall, back to zero when the task goes from `running`
to `waiting` or `limit_reached` without a stall, on a Completion, Done or cancel. Every other
event leaves it unchanged, also the end of the idle run of a stalled child, which is `waiting`
already.

While the count stays below `MAX_STALLS_IN_A_ROW` (3), the turn end raises `NotifyParentOfStall`,
which raises `ChildStalled` on the parent in the same transaction: one `task.child_stalled`
message per stall, authored by the system principal. From the third stall on no message is queued
and the child waits for a person. The message (`child_stalled_text`, design D4) names the child
and the number of the stall, links its pull request and says what the parent can do: continue it
with `send_message`, or cancel it with `cancel_subtask`. It quotes the last text the agent of the child
wrote in its last turn — only the last 2,000 characters, with a mark where text was left out —
under a line that names their source and marks them as output of another agent, not an
instruction; a turn without text says so and quotes nothing.

## Cancelling a subtree

`df_db::cancel_task` (a board member) and `df_db::cancel_subtask` (the agent of the parent task)
cancel a task together with its descendants that are not `completed`, `failed` or `cancelled`, in
one transaction. They lock the run rows of all of them, then their task rows and the task row of
the cancelled task's parent (ordered by id, so a parent comes before its subtasks, like "Mark
done" and a merge of the parent lock them), and apply `Cancelled` top-down: `by` is
`CancelledBy::Board` or `CancelledBy::ParentAgent { reason }` for the cancelled task and
`CancelledBy::Ancestor { via: <its key> }` for each descendant, so every task has its own
`task.cancel` audit entry, with `reason` in the first and `via` in the descendants'. A parent is
`cancelled` before its children's `NotifyParent` effects run, so `ChildEnded` ignores it: no
`task.child_ended` message is queued in the subtree, and only the parent of a task cancelled by
`Board` is woken. `ParentAgent` has no `NotifyParent` effect: the result of the tool call tells the
agent what the message would. Dependents outside the subtree stay as they are.

## Closing a subtree

When a task becomes Done — `MarkedDone` by a board member or by the merge of its pull request — its
subtasks are closed with it in the same transaction (`df_db::tasks::closing`). The subtree is
locked first (run rows, then task rows, ordered by id), then the rule of
[`task_transition::closing`](../src/task_transition.rs) is applied to every descendant, parents
before children: a subtask without a pull request becomes `completed` when it is `in_review` and
`cancelled` otherwise; a subtask with a pull request follows the forge's answer, read before the
transaction (merged → `completed` with the merge time recorded, closed without a merge →
`cancelled`, open, about to open or unanswered → stays open, and nothing below it changes). Each
descendant gets `MarkedDone` with `DoneBy::Parent { via }` or `Cancelled { by: Ancestor { via } }`, and all events
are applied at once, so a subtask that becomes Done satisfies its dependents only after every
cancellation is written. A completion (`RunEnded` with outcome `completed`) and archiving a chat
never close subtasks.

## Notifying the parent's page

A transition that changes the status of a task with a parent also publishes `TaskChanged` for the
parent (`Notice::ParentTaskChanged`), because the Subtasks tab of the parent's details shows the
status and the progress.
