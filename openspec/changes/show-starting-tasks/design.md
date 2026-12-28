# Design

## Context

Motivation: see `proposal.md`. How it works today (checked on `main`, 29609b3c):

- **Status:** `start_queued_runs` (`crates/df-db/src/runs.rs`) inserts the run as `pending` and applies `TaskEvent::RunStarted`, which sets the task to `running`. The task stays `running` until the run ends or its first turn ends.
- **Transcript:** `interrupt_at_run_end` (`crates/df-db/src/transcript.rs`) writes the `run.ended` notice only if the run had open items. A run that never connected has none.
- **Status line:** `report_progress` writes `tasks.status_line`. Nothing clears it except the purge of a deleted task. "Now" prefers it to the status name (`details_region` in `crates/df-web/src/task_pages/view.rs`, `overview_region` in `crates/df-web/src/chat_pages/view.rs`).
- **Resume time:** `ResumeNote` (`crates/df-web/src/task_pages/resume.rs`) gives the task page the time, the reason and the count. The chat page does not use it.

A task whose new pods never start, with the default settings:

| Minutes | Task | Page today | Page with this change |
|---|---|---|---|
| 0-2 | `queued` | Resumes at … · sandbox lost | the same, now also for a chat |
| 2-12 | `running`, run 2 not connected | running | Starting again · sandbox lost · attempt 2 of 4 |
| 12-16 | `queued` | Resumes at … · sandbox did not connect | the same |
| 16-26 | `running`, run 3 not connected | running | Starting again · sandbox did not connect · attempt 3 of 4 |
| 26-32 | `queued` | Resumes at … | the same |
| 32-42 | `running`, run 4 not connected | running | Starting again · sandbox did not connect · attempt 4 of 4 |
| 42 | `failed` | the old status line, if there is one | failed; the transcript ends with the fourth notice |

## Goals / Non-Goals

**Goals:** the page never says that the agent works while there is no agent. The transcript shows every failed attempt.

**Non-Goals:**

- Recovering faster from a lost node: backlog (proposed at archive), see "Finding: what a lost node does to the retry".
- A notice for runs that end `failed` without open items, for example because the base branch was refused: rejected. The status `failed` is correct there, and the run list has the reason.
- Other words where a rule names the status, for example "A running chat cannot be archived" while the chat shows "starting": rejected. The rule does not change.

## Decisions

### D1: "starting" is derived, not a new task status

A task is starting when its status is `running` and its active run is `pending`, `provisioning`, `connecting` or `preparing`.

*Alternative:* a new `TaskStatus::Starting`. Rejected:

- It stores a fact that `runs.state` already holds, so the two could disagree.
- It needs a migration of the status check, new arms in the state machine, and a decision in every list of statuses: filters, counters, "Mark done", archiving, "needs you", closing of subtasks.
- Nothing would use it except the display.

### D2: `preparing` counts as starting

The task that led to this change suggested `RunState::is_unconnected`, which leaves `preparing` out. I recommend to include it:

- In `preparing` the runtime clones the repository and starts the harness. The agent does not work yet.
- The run badge already gives exactly these four states the look of `queued` (`Tone::of_run` in `crates/df-web/src/components/badges.rs`).
- The live update comes almost for free (D4). The step from `connecting` to `preparing` would need a new event.

`crates/df-core/src/domain.rs` gets `RunState::STARTING` for SQL and `RunState::is_starting`, pinned against each other like `RUNTIME_UP` and `is_runtime_up`. `Tone::of_run` stays as it is.

### D3: The read models carry a flag, one type picks the words

These queries get one more column, `starting`:

```sql
t.status = 'running' AND EXISTS (
    SELECT 1 FROM runs r WHERE r.task_id = t.id AND r.state = ANY($n)) AS "starting!"
```

- `crates/df-db/src/task_views.rs`: `list_task_items`, `get_task_detail_by_key`, `get_task_detail`, `list_subtasks`, `list_dependencies` ("Needed by")
- `crates/df-db/src/chat_views.rs`: `list_chats`

`ShownStatus` in `crates/df-web/src/components/badges.rs` is built from the status and the flag. It gives the name, the tone and the badge. The views use it instead of `status_name(status)`, `Tone::of_status(status)` and `status_badge(status)`. Rules such as "can be marked done" keep using `TaskStatus`.

**Cost of the task list query:** small. The subquery runs only for `running` tasks, normally at most `runs.maxConcurrent` (default 4) of them. `runs` has two indexes that start with `task_id`: `runs_task_number_unique`, and `runs_one_active_per_task_idx` for the active run. No new index. This follows from the schema; it was not measured.

*Alternative:* take the state from the runs that the detail page loads anyway. Rejected: the lists and the Subtasks tab have no runs, so there would be two ways to find out the same thing.

### D4: One live update is missing today

| Change | Published today | Enough? |
|---|---|---|
| Run is created | `TaskChanged` for the task and its parent | yes |
| `pending` → `provisioning` → `connecting` → `preparing` | `RunChanged` only | yes, the text stays "starting" |
| First turn begins | `RunChanged`, and `TaskChanged` for the task | **not for the parent** |
| Run ends | `TaskChanged` for the task and its parent | yes |

The lists react to `TaskChanged` and not to `RunChanged` (`crates/df-web/src/sse.rs`). The page of a task reacts to both, but only for its own task. So with D2 the lists and the header are up to date without new code. The Subtasks tab of the parent is not: `transition` publishes the parent only when the stored status changes, and here it stays `running`.

**Fix:** `turn_started` (`crates/df-core/src/task_transition.rs`) also publishes `ParentTaskChanged` when the task has a parent and is `running` already. The cost is one more notification per turn of a subtask that starts in this state.

The stored status does not change when the first turn begins, so the row keeps its place in the list and its time of the last update.

### D5: The status line is cleared at two points

A new `Effect::ClearStatusLine`, returned by

- `run_started`, always, and
- `run_ended`, when `task_status_for(outcome)` is `failed`. These are the outcomes `failed`, `sandbox_lost`, `connect_timeout` and `provisioning_failed`.

The first point removes the line of the run before. The second one is for a task that ends `failed`, or that waits in the queue after a failure without a resume time.

A task in `waiting`, `in_review` or another status after a normal end keeps its line: "tests pass" is still true then. The transcript keeps every `report_progress` call.

*Alternative:* hide an old line in the views. Rejected: it would come back when the next run connects, and every view would need the rule.

*Alternative:* store which run wrote the line. Rejected: a new column for the same result.

### D6: Which run ends write a notice

`interrupt_at_run_end` writes the notice if it interrupted an item, or if the run ended by an infrastructure failure. The rule exists as the private `is_infrastructure_failure` in `crates/df-core/src/task_transition.rs`. It becomes a method of `RunOutcome` in `crates/df-core/src/domain.rs`.

**`capacity` writes no notice.** The task is queued again without counting a resume, so this can repeat every two minutes without a limit. "Now" already says "Resumes at 14:32 · no capacity". For all other failures `runs.maxAutoResumes` limits the number of notices: at most four in a row by default.

*Alternative:* one notice for the first `capacity` in a row. Rejected: it needs a look at earlier runs, and the line would soon be old.

`outcome_label` gets "Provisioning failed" for `provisioning_failed`. Today that outcome falls under "Run ended".

Side effects, all wanted:

- The transcript shows the divider "Run #2 started" above the notice, because the run now has an item.
- A chat moves up in the list with each failed attempt, because the last activity counts transcript items.
- Agents don't see the notice: the continuation summary reads only messages and tool calls (`summary_kinds`).

### D7: One function for "Now"

The task page and the chat page share one function next to `ResumeNote`. It returns the first match: resume time, starting, status line, status name. `ResumeNote::new` must take the reason from the newest *ended* run. Today it takes the newest run, which is the new one while the task is starting. `overview_region` of the chat page gets the `ResumeNote` from its three callers.

### D8: PenPot

PenPot is the master of the UI design (`docs/design-workflow.md`), so it changes first. The change is small:

- `Status badge`: a variant `Starting`, with the look of `Queued`.
- "Tasks - Details Overview": one partial board (details only) with "Starting again · sandbox lost · attempt 2 of 4" in "Now" and "starting" in the status select.

The chat page uses the same text in the same place and needs no board of its own.

## Finding: what a lost node does to the retry

No change here, only the answer to the question.

- **Our side does not block.** We end the run as soon as Kubernetes marks the pod for deletion (`map_pod_event` in `crates/df-k8s/src/provider.rs`), not when the pod is gone. So "pod deleted" can mean that the old pod still exists. Our teardown sends a normal delete, which a lost node cannot confirm. The scheduler does not wait for it.
- **The volume can block.** Kubernetes marks the pods of an unreachable node for deletion after about 5 minutes. They then stay until the node returns, the node object is deleted, or somebody deletes them by force. Until then the volume can stay attached to the old node, and it is `ReadWriteOnce`.
- **For how long:** Kubernetes detaches the volume by force if a pod deletion has not succeeded for 6 minutes and the node is unhealthy, unless this is turned off. Run 2 starts after 2 minutes and waits 10, so it should be able to succeed. If the forced detach is off, or the volume is on the disk of the lost node, all three restarts fail while the node is away. Which case applies to Peter's cluster is (unverified).
- **Chats and read-only subtasks** have no such volume, so it cannot block them. If a chat is affected too, there is another cause.

Sources: Kubernetes documentation, ["Node Shutdowns"](https://kubernetes.io/docs/concepts/cluster-administration/node-shutdown/), ["Nodes"](https://kubernetes.io/docs/concepts/architecture/nodes/) and ["Force Delete StatefulSet Pods"](https://kubernetes.io/docs/tasks/run-application/force-delete-stateful-set-pod/), read on 2026-12-27.

**Follow-up**, backlog (proposed at archive): "Retry after a lost node: say that the volume is still attached to the old node, and wait for it without using up the attempts". A forced delete by the control plane is a risk: if the node is only cut off, two pods could write to the same volume.

## Risks / Trade-offs

- [Every normal start now shows "starting" for some seconds, also in the list] → Wanted: it is true, and a slow start becomes visible.
- [A new view shows the plain status and forgets "starting"] → `ShownStatus` is the only type with a badge for a task status. `status_badge(TaskStatus)` becomes private to its module.
- [A stop during `preparing` moves the run to `finalizing`; the lists say "starting" until the run ends, the page "running"] → Accepted. It lasts seconds and corrects itself.
- [A message sent while the task is starting sets the resume count to 0, so "attempt 3 of 4" becomes "starting"] → Correct: the message gives the task its full number of attempts again.
