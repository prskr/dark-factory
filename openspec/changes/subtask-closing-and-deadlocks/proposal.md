# Proposal

## Why

Agents that delegate can block themselves for good, their subtasks can stay open for good, and a review of their own work can start too early:

- **A subtask can depend on its own parent.** The parent can't complete while the subtask is open, and the subtask doesn't start until the parent completes. `task-dependencies` allows any existing task of the project as a target, and `resolve_dependencies` (`crates/df-db/src/tasks.rs`) checks nothing more. ADR-0052 says that cycles can't form; it overlooks that open subtasks hold back their parent's Completion (ADR-0034). The `create_task` description even leads there: it tells the agent to add the base task of a read-only subtask to `depends_on`, also when the base task is the agent's own task. Found by reading specs, code and tests; the deadlock was not reproduced in a running system.
- **Subtasks stay open when their parent becomes Done.** A finished review stays `in_review`, and a running subtask goes on for a parent that nobody works on any more.
- **A review of the agent's own work starts while the agent still works.** The runtime pushes at the end of a turn, but a subtask created during the turn starts at once. So it sees old commits, or none.

## What Changes

- **`create_task` refuses dependencies that can never be satisfied.** An unsatisfied dependency on one of these is an error, and nothing is created:
  - the caller's own task or a task above it;
  - a task that waits, directly or through other tasks, for one of those. A task waits for its unsatisfied dependencies and for its unfinished subtasks;
  - a chat, which never completes and can't be marked done.

  The error names the target, says why it can't be satisfied and what to do instead. A dependency that is already satisfied stays allowed.
- **BREAKING: subtasks are closed with their parent.** When a board member marks a task done, or its pull request is merged (reported by the forge or through `merge_subtask_pr`), its subtasks at every depth are closed in the same transaction. Before that, the control plane asks the forge for the state of each subtask pull request that is not recorded as merged:

  | Subtask | Result |
  |---|---|
  | pull request merged | Done, and the merge is recorded |
  | pull request open, or a job that opens one is pending | stays open, with everything below it |
  | pull request closed without a merge, also `in_review` | cancelled |
  | pull request, but the forge gives no answer | stays open, with everything below it |
  | no pull request, `in_review` | Done |
  | no pull request, unfinished: `running`, `queued`, `waiting`, `blocked`, `awaiting_dependencies`, `rate_limited`, `limit_reached` | cancelled |
  | `completed`, `cancelled`, `failed` | unchanged |

  Peter Kurfer decided this on 2026-12-22 ("Close by state") and 2026-12-23 (ask the forge). Design D4 lists the cases beyond the table.
- **"Mark done" asks once** when it would cancel subtasks, or when the forge gives no answer about a subtask's pull request. The dialog lists these subtasks. After the confirmation, the subtasks are closed by their state at that moment. Otherwise "Mark done" works at once, as today.
- **BREAKING: a subtask on its parent's branch waits for the parent's turn.** It starts when the parent is not in a turn, about to start one, or finalizing; then the runtime has pushed. A message of the parent's agent to such a subtask waits in the same way, also when the subtask has an open run. A board member's message and an answer to a question don't wait. The rule is derived from the runs and messages that exist; nothing is stored. Subtasks with another base task or none start at once, as today. Peter Kurfer decided this on 2026-12-23 (design D9).
- **Agents are taught the review of their own work** in the base skill, the playbook and the `create_task` description: create it as the last step, when all work is finished and committed, and end the turn; it starts after the turn. The rule in the base skill that allows subtasks on the own branch only for iterations is corrected. The `create_task` description also names the refused dependencies and no longer leads into the deadlock.
- **A read-only subtask that is asked to check changes and finds none reports that and completes.** Today its instructions say only that few or no commits are no reason to stop.
- **Unchanged:** `complete_task` still fails while subtasks are open (`task-tree` "Completion blocked by open subtasks", ADR-0034). Archiving a chat still leaves its subtasks alone.

## Out of Scope

- **A separate tool for subtasks on the own branch:** rejected for now by Peter Kurfer on 2026-12-23; it can follow if agents forget `base_task`.
- **`complete_task` when a subtask's pull request was merged or closed without a webhook:** backlog (proposed at archive). Without webhooks, a merged subtask on the parent's branch blocks the parent's `complete_task` until a board member marks it done. Peter Kurfer knows about this.
- **A tool with which a parent's agent closes its own subtasks:** DF-110. It will only cancel.
- **Dependencies on `failed` or `cancelled` tasks:** rejected here; they leave the dependent waiting and the parent decides (ADR-0052).
- **Storing that a pull request was closed without a merge:** rejected; the forge is asked when the answer is needed.
- **Refreshing the checkout of an open run when a message arrives:** rejected; the agent fetches, as today.
- **Closing subtasks when a chat is archived:** rejected; a chat's subtasks are top-level tasks.
- **Repairing existing data** (tasks that are deadlocked, or left open below a Done parent): rejected; pre-MVP, a board member cancels them or marks them done.

Tech debt (`cargo xtask tech-debt for --change openspec/changes/subtask-closing-and-deadlocks`, run on 2026-12-23; every entry stays):

- TD-142 (a teardown aborted at shutdown leaves the sandbox, `crates/df-agent-channel/src/session.rs`): out of scope. This change edits how the session reacts to notifications, not the teardown.
- TD-147 (the base-branch rule exists twice in SQL, `crates/df-db/src/tasks/tree.rs`): out of scope. This change edits the subtree query and the locks in that file, not the base-branch rule.
- TD-115 (a failed webhook delivery is lost, `crates/dark-factory/src/forge.rs`): out of scope. The time budget of design D7 limits how much closing can delay a delivery; the periodic reconcile that the entry proposes stays open.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `task-dependencies`: dependencies that can never be satisfied are refused; what "waits for" means; a `done` dependency is satisfied however its target became Done.
- `task-tree`: closing subtasks with their parent; the scenario "Board member marks done".
- `task-management`: "Mark a task done" and "Merged PR completes the task" close the subtasks.
- `run-orchestration`: a subtask on its parent's branch, and a message of the parent's agent to it, wait for the parent's turn; read-only instructions when there is nothing to check.
- `task-delegation`: when a child on the agent's own branch gets a message.
- `factory-tools`: errors of `create_task`; descriptions of `create_task` and `send_message`.
- `task-ui`: the confirmation of "Mark done"; the scenario "Done parent with a waiting subtask".

## Impact

- **Code:** `crates/df-core/src/task_transition.rs`, `crates/df-core/src/forge.rs`, a new module `crates/df-core/src/task_waits.rs`; `crates/df-db/src/tasks.rs`, `crates/df-db/src/tasks/tree.rs`, a new module `crates/df-db/src/tasks/closing.rs`, `crates/df-db/src/task_events.rs`, `crates/df-db/src/runs.rs`, `crates/df-db/src/pool.rs`; `crates/df-orchestrator/src/webhooks.rs`; `crates/df-agent-channel/src/tools/delegation.rs`, `crates/df-agent-channel/src/tools/delegation/merge.rs`, `crates/df-agent-channel/src/session.rs`, `crates/df-agent-channel/src/assign.rs`; `crates/df-web/src/task_pages.rs`, `crates/df-web/src/task_pages/view.rs`; `contract/mcp/factory-tools.v2.json` (descriptions only).
- **Database:** one migration with an SQL function; no table changes. No protocol change, no configuration key, no new dependency, no change of the runtime.
- **Domain model:** glossary terms **Done** and **Cancel** changed. ADR-0034 (subtasks close with their parent), ADR-0041 (a subtask on its parent's branch waits for the parent's turn), ADR-0052 (dependency cycles through the completion gate; one read is not polling) and ADR-0055 (order of effects for a list of events) amended. No new ADR: each extends an existing decision.
- **Docs:** `docs/content/using/delegation.md`, `docs/content/using/build-a-feature.md`, `docs/content/using/tasks.md`; `product/agent-playbook.md` and its runtime form `crates/df-core/skills/dark-factory-basics/SKILL.md`; `crates/df-core/docs/task-transitions.md`; `design/agent-run.md`.

### Relation to other changes

- **`subtask-without-pr-done`** (proposal merged in PR #651, not built yet) makes a subtask that never pushed Done when it completes. The two changes can be built in either order and share no requirement:
  - That change acts at the subtask's own Completion, this one when the parent becomes Done. With both, this change finds fewer subtasks `in_review` without a pull request.
  - **It closes a gap that this change leaves open.** Example: a parent creates A, and B with a `done` dependency on A. A completes without a pull request and stays `in_review`. B never starts, and the parent can't complete until a board member marks A done. With `subtask-without-pr-done`, A becomes Done if it never pushed. The gap stays until that change is built.
  - A subtask that pushed but never got a pull request stays `in_review` at its Completion there, and becomes Done here once a human accepted the parent. These are two moments, not a contradiction.
  - Its proposal rejected "Completing a parent's subtasks when the parent becomes Done". The board decided differently on 2026-12-22, so this change corrects that line there and points here. Subtasks with an open pull request stay open, so the reason given there no longer applies.
  - The glossary entry **Done** holds the additions of both changes.
- **`wake-parent-on-stopped-subtask`** (PR #668, may merge first) tells a parent when a subtask stops without `complete_task`. No common requirement. Both edit "Delegating" in the base skill and the playbook and the descriptions of `create_task` and `send_message`, in different sentences; the second to merge keeps both. A parent that waits for a review has an open subtask, so it does not stall.
- **`project-links-delegation`** excludes delegated tasks from cancelling a subtree. Closing must exclude them too, together with everything below them. Both walks use one query (design D5), so the exclusion is written once. A delegated task also must not count as something its parent waits for (design D1). Task 3.8 covers the order in which this change comes second. Both changes modify `task-ui` "Top-level tasks in the task list" and `task-delegation` "Messages from a parent to its children"; the one archived second merges the texts. A delegated task has no base task, so it never waits for its parent's turn.
- **`run-job-tool`** also modifies `run-orchestration` "Prompts during a run"; the one archived second merges the texts. Its state `awaiting_job` does not hold a subtask back (design D9). Both edit the base skill and the playbook in different places.
- **`task-retention`** is built. Its closed time is set for every status change, so closed subtasks count from the moment their parent became Done. A subtask that stays open keeps its tree from being deleted, which is wanted. Deleted tasks are final, so closing does not change them and does not ask the forge about them.
