# Design

## Context

- `cancel_task` (`crates/df-db/src/tasks.rs`) cancels a task and everything unfinished below it through `cancel_subtree` (`crates/df-db/src/tasks/tree.rs`). Only `df-web` calls it, for a board member.
- The rule is `cancelled` in `crates/df-core/src/task_transition.rs`, with the event `Cancelled { via }`. `via` names the task whose cancel took this one along. The rule always returns `NotifyParent`, which queues the `task.child_ended` message.
- `child_task_id` (`crates/df-db/src/tasks.rs`) finds a task by key only if it is in the run's project and the run's task is its parent. `send_message` uses it.

## Goals / Non-Goals

**Goals:**
- A parent's agent can cancel a subtask and call `complete_task` in the same turn.
- One code path for both kinds of cancel.

**Non-Goals:**
- Completing a subtask: rejected for now by Peter Kurfer on 2026-12-23; that part of DF-110 stays open (proposal, "Out of Scope").
- Showing the reason in the task view: rejected; it is in the audit log and in the call in the parent's transcript.
- A permission for the tool: DF-29 (D5).

## Decisions

Peter Kurfer decided D1 on 2026-12-23. The others are decisions of this proposal.

### D1: One tool, and it only cancels

`cancel_subtask(task, reason)`. There is no action argument, because there is only one action. If completing is added later, it gets its own tool: it has other conditions, and a separate tool can be allowed separately.

The statuses are those of a board member's cancel: every status except `completed` and `cancelled`. This includes `in_review`, because a subtask on the parent's branch with an unmerged pull request also blocks the parent.

### D2: The cause of a cancel is part of the event

`Cancelled { via }` becomes `Cancelled { by }`, in the style of `DoneBy`:

| `CancelledBy` | Audit details | Wakes the parent |
|---|---|---|
| `Board` | as today | yes |
| `ParentAgent { reason }` | plus `reason` | no |
| `Ancestor { via }` | plus `via`, as today | as today: the parent is final, so nobody is woken |

`cancel_subtree` gets the cause of the root as an argument; everything below gets `Ancestor`. A new `df_db::cancel_subtask` runs in one transaction: `cancel_subtree` with the agent as actor, then `load_child_ended` for the result (D3).

The reason is text of an agent and the audit log must not hold secrets (`audit-log`, "Audit entries never contain secret values"). It is masked there with `builtin_rules().mask_text`. Only the audit entry is masked: the raw reason stays in the stored tool call and in the transcript, like the text of `send_message`. Masking instead of refusing keeps the call simple: the cancel is what matters.

### D3: No wake-up, the result says it instead

A cancel by the parent's own agent queues no `task.child_ended` message.

- **It would do harm.** `run_ended` makes a task `queued` again if a message is undelivered when a completed run ends. An agent that cancels its last subtask and calls `complete_task` would get a new run only to read about its own cancel.
- **Nothing is lost.** The result of the call is the text of that message (`child_ended_text`): the pull request, the artifacts, the last summary and the tasks that still wait for the subtask. The last point matters, because those tasks never start and still block the parent.

`merge_subtask_pr` still wakes its caller; this change leaves that alone.

### D4: Which runs have the tool, and for which tasks

- **Chats:** yes. A chat is a parent, and a board member can say "cancel DF-40" there. The tool goes into `CHAT_TOOLS`.
- **Read-only subtasks:** yes. They can create subtasks and get every tool that `READ_ONLY_EXCLUDED_TOOLS` doesn't name.
- **Delegated tasks** (`project-links-delegation`): no. A delegated task never blocks its parent, a board member approved it, and Peter Kurfer decided there that a cancel stops at the project boundary. That change removes the project filter inside `child_task_id`, so that `send_message` reaches delegated tasks. `df_db::cancel_subtask` therefore doesn't use `child_task_id`. It has its own condition: the task is in the project of the run, and its parent is the run's task.

### D5: Permissions

The fixed rule, own subtasks only, always applies. No permission widens it. The tool doesn't wait for agent permissions; DF-29 decides whether one can forbid it.

### D6: The parent's row is locked together with the subtree

**The problem.** A cancel also locks the task row of the parent, but after the rows of the subtree: closing the subtask's requests calls `lock_parent` (`crates/df-db/src/requests/addressee.rs`). "Mark done", a merge and a cancel of the parent lock the parent first, because task rows are locked by id and a parent is older than its subtasks. If the subtask has a run, its run row keeps the two apart. If it never ran, there is no such row, and they can deadlock. A board member's cancel has the same problem today.

**The fix.** The statement that locks the task rows of the subtree (`ORDER BY id FOR UPDATE`) also takes the row of the root's parent. The run rows still come first, and the parent's run rows are not locked (ADR-0055).

**Fit with `subtask-closing-and-deadlocks`, D7.** Its `lock_subtree` holds this statement, so the parent goes in there. "Mark done", merges and cancels then all lock in the same order. The fix must not be in `cancel_subtree` alone: a cancel would then lock parent before subtask, and "Mark done" of the same subtask the other way round. The other paths that lock a subtask and then its parent (the end of a run or turn, `complete_task`, a question to the parent, an accepted push) hold the subtask's run row first, so they stay apart from it as today.

### D7: What agents are told

**`cancel_subtask`** (`contract/mcp/factory-tools.v2.json`, `destructiveHint: true`):

> Cancel one of your own subtasks (a task you created) whose work is not needed any more. Its run stops, and unfinished subtasks below it are cancelled too. Pull requests stay open. Tasks that wait for it do not start. The result names them; you get no message about this cancel. To change what a subtask does, use send_message instead; it also reopens a cancelled subtask.

**Error of `complete_task`** about open subtasks, after the part about `merge_subtask_pr`: "or cancel those you don't need any more with cancel_subtask".

**Base skill and playbook**, new bullet in "Delegating":

> - Cancel a subtask you don't need any more with `cancel_subtask` and a reason; you can't complete while it is open. Its pull request stays open, tasks still waiting for it don't start, and you get no message about it. If only the instructions changed, use `send_message`. If a subtask you cancelled is open again and you didn't write to it, a person reopened it: leave it open.

**Texts of `wake-parent-on-stopped-subtask`:**

| Where | Today | New |
|---|---|---|
| message about a stalled subtask | "or ask a person to cancel it if its work is not needed any more" | "or cancel it with cancel_subtask if its work is not needed any more" |
| base skill and playbook, "Escalating" | "If you don't need it any more, ask a person to cancel it: you can't complete while it is open." | "If you don't need it any more, cancel it with `cancel_subtask`." |

## Risks / Trade-offs

- [An agent cancels a subtask whose work was useful] → Pushed commits and the pull request stay on the forge, the audit log names the agent and the reason, and a message reopens the subtask.
- [A board member was talking to the subtask, and undelivered messages are discarded] → Accepted; the same happens when another board member cancels it.
- [A person reopens a subtask that the agent cancelled, and the agent cancels it again] → No rule in the code prevents it. The base skill and the playbook tell the agent to leave such a subtask open. While it is open, the parent can't complete, as with any open subtask.
- [Tasks that depend on the cancelled subtask wait for good] → The result names them, and the parent can cancel them too if it created them.
