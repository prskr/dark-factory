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
- **`create_task` and `send_message` push the agent's commits first.** A subtask whose `base_task` is the task that creates it, and a message to such a subtask, for example for a second review round, find every commit made before the call. The subtask starts at once. If the push fails, the agent gets an error that names the reason, and nothing is created or sent. Calls for other subtasks are not affected by a failed push. Commits made later in the same turn are not in the first checkout. Peter Kurfer decided this on 2026-12-23.
- **An accepted push discards a `push.rejected` message** that the agent did not get yet, so it is not told about findings it has already fixed.
- **Agents are taught the new way, not only refused the wrong one.** The base skill, the playbook and the `create_task` description get the same recipe for a review of the agent's own work: commit, create a read-only subtask on the own branch without `depends_on` (the call pushes the commits), end the turn, fix the findings, ask for the next round, and complete when none are left (design D10). The rule in the base skill that allows subtasks on the own branch only for iterations is corrected. The `create_task` description also names the refused dependencies and no longer leads into the deadlock.
- **Unchanged:** `complete_task` still fails while subtasks are open (`task-tree` "Completion blocked by open subtasks", ADR-0034). Archiving a chat still leaves its subtasks alone.

## Out of Scope

- **`complete_task` when a subtask's pull request was merged or closed without a webhook:** backlog (proposed at archive). Without webhooks, a merged subtask on the parent's branch blocks the parent's `complete_task` until a board member marks it done. Peter Kurfer knows about this.
- **A tool with which a parent's agent closes its own subtasks:** DF-110. Part of it can reuse the closing function of this change (design D5).
- **Dependencies on `failed` or `cancelled` tasks:** rejected here; they leave the dependent waiting and the parent decides (ADR-0052).
- **Storing that a pull request was closed without a merge:** rejected; the forge is asked when the answer is needed.
- **Refreshing the checkout of an open run when a message arrives:** rejected; the agent fetches, as today.
- **Closing subtasks when a chat is archived:** rejected; a chat's subtasks are top-level tasks.
- **Repairing existing data** (tasks that are deadlocked, or left open below a Done parent): rejected; pre-MVP, a board member cancels them or marks them done.

Tech debt (`cargo xtask tech-debt for --change openspec/changes/subtask-closing-and-deadlocks`, run on 2026-12-23; every entry stays, TD-7 gets shorter):

- TD-7 (behaviors without a test, `crates/factory-agent/src/tests/`): fixed in part. This change moves the last pushed commit into one owner, so task 5.2 writes the two missing tests about it and removes their lines from the entry. The other behaviors are out of scope.
- TD-68 (keep-alive tests wait on real deadlines, `crates/factory-agent/src/tests/runner_idle.rs`): out of scope. The new runtime tests use a paused clock and don't touch the keep-alive tests.
- TD-89 (the check enum exists three times, `crates/df-db/src/push_checks.rs`): out of scope. This change adds no check; it only discards a message there.
- TD-147 (the base-branch rule exists twice in SQL, `crates/df-db/src/tasks/tree.rs`): out of scope. This change edits the subtree query and the locks in that file, not the base-branch rule.
- TD-115 (a failed webhook delivery is lost, `crates/dark-factory/src/forge.rs`): out of scope. The time budget of design D7 limits how much closing can delay a delivery; the periodic reconcile that the entry proposes stays open.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `task-dependencies`: dependencies that can never be satisfied are refused; what "waits for" means; a `done` dependency is satisfied however its target became Done.
- `task-tree`: closing subtasks with their parent; subtasks on the parent's branch see its commits; the scenario "Board member marks done".
- `task-management`: "Mark a task done" and "Merged PR completes the task" close the subtasks.
- `factory-mcp-server`: the runtime pushes before `create_task` and `send_message`; one push at a time; time limit, interrupt and turn end.
- `agent-channel`: "Runtime timings" also covers the push before a tool call.
- `workspace-lifecycle`: a push before a tool call is no retry of a rejected push.
- `push-checks`: an accepted push discards an obsolete `push.rejected` message.
- `factory-tools`: errors, results and descriptions of `create_task` and `send_message`.
- `task-delegation`: a message to a child on the agent's branch is refused if the agent's commits are not pushed.
- `task-ui`: the confirmation of "Mark done"; the scenario "Done parent with a waiting subtask".

## Impact

- **Code:** `crates/df-core/src/task_transition.rs`, `crates/df-core/src/forge.rs`, a new module `crates/df-core/src/task_waits.rs`; `crates/df-db/src/tasks.rs`, `crates/df-db/src/tasks/tree.rs`, `crates/df-db/src/task_events.rs`, `crates/df-db/src/push_checks.rs`, `crates/df-db/src/pool.rs`; `crates/df-orchestrator/src/webhooks.rs`; `crates/df-agent-channel/src/tools/delegation.rs`, `crates/df-agent-channel/src/tools/delegation/merge.rs`; `crates/df-web/src/task_pages.rs`, `crates/df-web/src/task_pages/view.rs`; `crates/factory-agent/src/runtime_handler.rs`, `crates/factory-agent/src/workspace.rs`, `crates/factory-agent/src/runner.rs`, `crates/factory-agent/src/runner/turns.rs`; `contract/mcp/factory-tools.v2.json` (descriptions only).
- **Protocol:** `contract/proto/darkfactory/agent/v1/agent.proto`: new message `TaskBranchCheck` as `ToolCallRequest.task_branch = <n1>`. Additive; the final number is assigned when the change is implemented.
- **Database:** no migration. No configuration key, no new dependency.
- **Domain model:** glossary terms **Done** and **Cancel** changed. ADR-0034 (subtasks close with their parent), ADR-0041 (delegating pushes the parent's commits first), ADR-0052 (dependency cycles through the completion gate; one read is not polling) and ADR-0055 (order of effects for a list of events) amended. No new ADR: each extends an existing decision.
- **Docs:** `docs/content/using/delegation.md`, `docs/content/using/build-a-feature.md`, `docs/content/using/tasks.md`, `docs/content/architecture/agent-runs.md`; `product/agent-playbook.md` and its runtime form `crates/df-core/skills/dark-factory-basics/SKILL.md`; `crates/df-core/docs/task-transitions.md`; `design/agent-run.md`.

### Relation to other changes

- **`subtask-without-pr-done`** (branch `openspec/subtask-without-pr-done`, PR #651, not merged when this was written) makes a subtask that never pushed Done when it completes. The two changes work in either merge order and share no requirement:
  - That change acts at the subtask's own Completion, this one when the parent becomes Done. With both, this change finds fewer subtasks `in_review` without a pull request.
  - **It closes a gap that this change leaves open.** Example: a parent creates A, and B with a `done` dependency on A. A completes without a pull request and stays `in_review`. B never starts, and the parent can't complete until a board member marks A done. With `subtask-without-pr-done`, A becomes Done if it never pushed. The gap stays until that change is built.
  - A subtask that pushed but never got a pull request stays `in_review` at its Completion there, and becomes Done here once a human accepted the parent. These are two moments, not a contradiction.
  - Its proposal rejects "Completing a parent's subtasks when the parent becomes Done", because that would close subtasks whose own pull request is not merged. Subtasks with an open pull request stay open here, so that reason no longer applies; its author should drop the item.
  - Both change the glossary entry **Done**. The second to merge keeps both additions.
- **`project-links-delegation`** excludes delegated tasks from cancelling a subtree. Closing must exclude them too, together with everything below them. Both walks use one query (design D5), so the exclusion is written once. A delegated task also must not count as something its parent waits for (design D1). Task 3.8 covers the order in which this change comes second. Both changes modify `task-ui` "Top-level tasks in the task list", `task-delegation` "Messages from a parent to its children" and `factory-tools` "send_message"; the one archived second merges the texts.
- **`run-job-tool`** edits the same places: `crates/factory-agent/src/runtime_handler.rs` (it runs `run_job` and `cancel_job` there instead of forwarding them), the turn loop (`crates/factory-agent/src/runner/turns.rs`), the skill `dark-factory-basics` and the playbook. No requirement contradicts the other change; the second to merge rebases.
- **`task-retention`** is built. Its closed time is set for every status change, so closed subtasks count from the moment their parent became Done. A subtask that stays open keeps its tree from being deleted, which is wanted. Deleted tasks are final, so closing does not change them and does not ask the forge about them.
