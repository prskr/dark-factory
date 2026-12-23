# Proposal

## Why

Agents that delegate can block themselves for good, their subtasks can stay open for good, and they can't get their own work reviewed reliably:

- **A subtask can depend on its own parent.** The parent can't complete while the subtask is open, and the subtask doesn't start until the parent completes. `task-dependencies` allows any existing task of the project as a target, and `resolve_dependencies` (`crates/df-db/src/tasks.rs`) checks nothing more. ADR-0052 says that cycles can't form; it overlooks that open subtasks hold back their parent's Completion (ADR-0034). The `create_task` description even leads there: it tells the agent to add the base task of a read-only subtask to `depends_on`, also when the base task is the agent's own task. Found by reading specs, code and tests; the deadlock was not reproduced in a running system.
- **Subtasks stay open when their parent becomes Done.** A finished review stays `in_review`, and a running subtask goes on for a parent that nobody works on any more.
- **A review of the agent's own work can see old commits.** The runtime pushes at the end of a turn, but a subtask created during the turn starts at once.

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
- **"Mark done" asks first** when it would cancel subtasks, or when the forge gives no answer about a subtask's pull request. The confirmation lists what is cancelled, what becomes done, what stays open and what is unknown. Otherwise "Mark done" works at once, as today.
- **BREAKING: subtasks on the creator's own branch start after the turn.** A subtask whose `base_task` is the task that creates it starts its first run when the creator's current turn has ended and its commits are pushed. A message from the parent to such a subtask, for example for a second review round, waits in the same way. There is no new parameter, dependency kind or status. The task page says what the subtask waits for, and a board member's message starts it at once. Subtasks that are not based on the creator's branch start at once, as today.
- **Agents are taught the new way, not only refused the wrong one.** The base skill, the playbook and the `create_task` description get the same recipe for a review of the agent's own work: commit, create a read-only subtask on the own branch without `depends_on`, end the turn, fix the findings, ask for the next round, and complete when none are left (design D10). The rule in the base skill that allows subtasks on the own branch only for iterations is corrected. The `create_task` description also names the refused dependencies and no longer leads into the deadlock.
- **Unchanged:** `complete_task` still fails while subtasks are open (`task-tree` "Completion blocked by open subtasks", ADR-0034). Archiving a chat still leaves its subtasks alone.

## Out of Scope

- **`complete_task` when a subtask's pull request was merged or closed without a webhook:** backlog (proposed at archive). Without webhooks, a merged subtask on the parent's branch blocks the parent's `complete_task` until a board member marks it done. Peter Kurfer knows about this.
- **A tool with which a parent's agent closes its own subtasks:** DF-110. Part of it can reuse the closing function of this change (design D5).
- **Dependencies on `failed` or `cancelled` tasks:** rejected here; they leave the dependent waiting and the parent decides (ADR-0052).
- **Storing that a pull request was closed without a merge:** rejected; the forge is asked when the answer is needed.
- **Refreshing the checkout of an open run when a message arrives:** rejected; the agent fetches, as today.
- **Closing subtasks when a chat is archived:** rejected; a chat's subtasks are top-level tasks.
- **Repairing existing data** (tasks that are deadlocked, or left open below a Done parent): rejected; pre-MVP, a board member cancels them or marks them done.

Tech debt (`cargo xtask tech-debt for --change openspec/changes/subtask-closing-and-deadlocks`, run on 2026-12-23; all entries stay):

- TD-68 (keep-alive tests wait on real deadlines, `crates/df-agent-channel/src/session/tests.rs`): out of scope. The new session tests wait on conditions or a paused clock and add no real deadline.
- TD-142 (a teardown aborted at shutdown leaves the sandbox, `crates/df-agent-channel/src/session.rs`): out of scope. This change only handles one more agent message there and doesn't touch the teardown.
- TD-147 (the base-branch rule exists twice in SQL, `crates/df-db/src/tasks/tree.rs`): out of scope. This change edits the subtree query and the locks in that file, not the base-branch rule.
- TD-115 (a failed webhook delivery is lost, `crates/dark-factory/src/forge.rs`): out of scope. Closing reads the state itself, so it does not depend on the lost delivery; the periodic reconcile that the entry proposes stays open.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `task-dependencies`: dependencies that can never be satisfied are refused; what "waits for" means; a `done` dependency is satisfied however its target became Done.
- `task-tree`: closing subtasks with their parent; subtasks on the parent's branch wait for its push; the scenario "Board member marks done".
- `task-management`: "Mark a task done" and "Merged PR completes the task" close the subtasks.
- `workspace-lifecycle`: the runtime reports after every turn whether the branch is pushed.
- `factory-tools`: errors, results and descriptions of `create_task` and `send_message`.
- `task-ui`: the confirmation of "Mark done"; the reason why a subtask waits; the scenario "Done parent with a waiting subtask".

Not changed:
- `task-delegation`: "Final parents are not woken" already covers a parent that is closed in the same transaction, and the message texts stay.
- `run-orchestration`: the wait is an exception to "Runs start for queued tasks" and "Prompts during a run", and `task-tree` states it, as "Runs wait for the project image" does for its case. `run-job-tool` modifies "Prompts during a run", so this change does not modify it as well.

## Impact

- **Code:** `crates/df-core/src/task_transition.rs`, `crates/df-core/src/forge.rs`, a new module `crates/df-core/src/task_waits.rs`; `crates/df-db/src/tasks.rs`, `crates/df-db/src/tasks/tree.rs`, `crates/df-db/src/task_events.rs`, `crates/df-db/src/runs.rs`, `crates/df-db/src/pool.rs`; `crates/df-orchestrator/src/webhooks.rs`; `crates/df-agent-channel/src/session.rs`, `crates/df-agent-channel/src/tools/delegation.rs`, `crates/df-agent-channel/src/tools/delegation/merge.rs`; `crates/df-web/src/task_pages.rs`, `crates/df-web/src/task_pages/view.rs`; `crates/factory-agent/src/runner/turns.rs`; `contract/mcp/factory-tools.v2.json` (descriptions only).
- **Protocol:** `contract/proto/darkfactory/agent/v1/agent.proto`: new message `TaskBranchState` as `AgentMessage.task_branch_state = <n1>`. Additive; the final number is assigned when the change is implemented.
- **Database:** two nullable columns on `tasks` and one SQL function (design D9). No configuration key, no new dependency.
- **Domain model:** glossary terms **Done** and **Cancel** changed. ADR-0034 (subtasks close with their parent), ADR-0041 (subtasks on the parent's branch start after its push) and ADR-0052 (dependency cycles through the completion gate; one read is not polling) amended. No new ADR: each extends an existing decision.
- **Docs:** `docs/content/using/delegation.md`, `docs/content/using/build-a-feature.md`, `docs/content/using/tasks.md`, `docs/content/architecture/agent-runs.md`; `product/agent-playbook.md` and its runtime form `crates/df-core/skills/dark-factory-basics/SKILL.md`; `crates/df-core/docs/task-transitions.md`; `design/agent-run.md`.

### Relation to other changes

- **`subtask-without-pr-done`** (branch `openspec/subtask-without-pr-done`, PR #651, not merged when this was written) makes a subtask that never pushed Done when it completes. The two changes work in either merge order and share no requirement:
  - That change acts at the subtask's own Completion, this one when the parent becomes Done. With both, this change finds fewer subtasks `in_review` without a pull request.
  - **It closes a gap that this change leaves open.** Example: a parent creates A, and B with a `done` dependency on A. A completes without a pull request and stays `in_review`. B never starts, and the parent can't complete until a board member marks A done. With `subtask-without-pr-done`, A becomes Done if it never pushed. The gap stays until that change is built.
  - A subtask that pushed but never got a pull request stays `in_review` at its Completion there, and becomes Done here once a human accepted the parent. These are two moments, not a contradiction.
  - Its proposal rejects "Completing a parent's subtasks when the parent becomes Done", because that would close subtasks whose own pull request is not merged. Subtasks with an open pull request stay open here, so that reason no longer applies; its author should drop the item.
  - Both change the glossary entry **Done**. The second to merge keeps both additions.
- **`project-links-delegation`** excludes delegated tasks from cancelling a subtree. Closing must exclude them too, together with everything below them. Both walks use one query (design D5), so the exclusion is written once; task 3.8 covers the order in which this change comes second. Both changes modify `task-ui` "Top-level tasks in the task list"; the one archived second merges the texts.
- **`task-retention`** is built. Its closed time is set for every status change, so closed subtasks count from the moment their parent became Done. A subtask that stays open keeps its tree from being deleted, which is wanted. Deleted tasks are final, so closing does not change them and does not ask the forge about them.
- **`run-job-tool`** keeps a run open after a turn while a job runs. The push state is reported after every turn, so a subtask does not wait for the job. Its run state `awaiting_job` counts as "not in a turn", like `awaiting_input`.
