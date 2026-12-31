# Proposal

## Why

An agent that delegates can't end a subtask it doesn't need any more. It can only send it messages or merge its pull request. Until a board member cancels the subtask, the parent's `complete_task` fails (`task-tree`, "Completion blocked by open subtasks").

Peter Kurfer suggested on 2026-12-22 that a parent's agent can end its own subtasks, and decided on 2026-12-23 that it can only cancel them.

## What Changes

- **New factory tool `cancel_subtask`** with the key of the subtask and a reason. It cancels a subtask that the calling agent's own task created.
- **Same effects as a board member's cancel:** the run stops, the subtasks below are cancelled too, pull requests stay open on the forge, and tasks that depend on the subtask don't start. A message reopens it.
- **The reason goes into the audit log**, in the entry `task.cancel` with the agent as actor.
- **The parent gets no message about its own cancel.** The result of the call holds what that message would say, for example which tasks still wait for the cancelled one.
- **Chats and read-only subtasks have the tool too.**
- **Agents are told about it:** the tool description, the error of `complete_task` about open subtasks, the base skill and the playbook. The sentence of `wake-parent-on-stopped-subtask` that a parent must ask a person to cancel a subtask is replaced.
- **A possible deadlock is fixed.** A cancel of a subtask that never ran and a change of its parent ("Mark done", a merge, a cancel) can block each other today (design D6).

## Out of Scope

- **Completing a subtask (marking it done) by the parent's agent:** rejected for now by Peter Kurfer on 2026-12-23. It is the part of DF-110 that stays open, see below.
- **Cancelling delegated tasks in other projects:** rejected (design D4).
- **A permission that can forbid the tool:** DF-29 decides whether there is one (design D5).

**Backlog task DF-110** ("Parent task's agent marks subtasks done") can't be closed at archive:

| Part of DF-110 | Where |
|---|---|
| The parent can complete although it has a subtask it doesn't need | this change |
| A subtask without changes and without a pull request becomes done by itself | `subtask-without-pr-done` (#651) |
| The parent's agent marks a subtask done, for example one that pushed but has no pull request, so that tasks with a `done` dependency on it start | stays open |

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `task-delegation`: a parent cancels its own subtask; no wake-up for it; the message about a stalled subtask names the tool.
- `factory-tools`: the tool `cancel_subtask`, its description and the error of `complete_task`; the two requirements that list the tools acting on other tasks.
- `chats`: a chat run is offered `cancel_subtask`.
- `task-management`: who can cancel a task.

`task-tree` "Cancelling a subtree" and `audit-log` apply as they are.

## Impact

- **Code:** `crates/df-core/src/task_transition.rs`, `crates/df-db/src/tasks.rs`, `crates/df-db/src/tasks/tree.rs`, `crates/df-db/src/task_events.rs`, `crates/df-agent-channel/src/tools.rs`, `crates/df-agent-channel/src/tools/delegation.rs`, a new module `crates/df-agent-channel/src/tools/delegation/cancel.rs`, `crates/df-agent-channel/src/assign.rs`, `contract/mcp/factory-tools.v2.json`.
- **No** migration, protocol change, configuration key or new dependency.
- **Domain model:** glossary terms **Cancel** and **Parent task** changed. ADR-0034 and ADR-0043 amended. No new ADR: the change extends both decisions.
- **Docs:** `docs/content/using/delegation.md`, `docs/content/using/tasks.md`, `docs/content/using/chats.md`, `docs/content/architecture/agent-runs.md`; `crates/df-agent-channel/docs/configuration.md`, `crates/df-core/docs/task-transitions.md`; `product/agent-playbook.md` and its runtime form `crates/df-core/skills/dark-factory-basics/SKILL.md`.
- **Tech debt** (`cargo xtask tech-debt for --change openspec/changes/cancel-subtask-tool`, run on 2026-12-24): TD-147 (the base-branch rule exists twice in SQL, `crates/df-db/src/tasks/tree.rs`) stays, out of scope. This change edits only the cancel and the locks of a subtree in that file. TD-159 (the job tool names are copied across crates, `crates/df-agent-channel/src/assign.rs` and `tools.rs`) stays, out of scope: this change adds `cancel_subtask` to `CHAT_TOOLS` and a line to `run_handler`, and does not touch the job tools.

### Relation to other changes

Build this change after the first two: it extends `lock_subtree` of the first and replaces a sentence of the second.

- **`subtask-closing-and-deadlocks`** (merged as a proposal, not built): reworks `cancel_subtree`, which this change calls, and also uses the event `Cancelled`. This change adds the parent's row to its `lock_subtree` (design D6). It also edits "Delegating" in the base skill and the playbook, in other sentences.
- **`wake-parent-on-stopped-subtask`** (merged as a proposal, not built): this change replaces its sentence about asking a person, in the message, the base skill and the playbook. Its count of stalls and its metric `df.agent.stalls` stay as they are: a cancel is no stall.
- **`project-links-delegation`** (not built): modifies the requirements "merge_subtask_pr" and "Tools acting beyond the run's task" too; the one archived second merges the texts. It also removes the project filter in `child_task_id`, which `cancel_subtask` therefore doesn't use (design D4). The one built second adds the scenario "a delegated task is refused" to `factory-tools` "cancel_subtask", with its test (task 1.2).
- **`run-job-tool`** (built): offers its job tools in a separate requirement, `chats` "Job tools in a chat run". This change does the same with "Cancel tool in a chat run", so "Tools of a chat run" stays as it is.
- **`iter4-permissions`** (PR #662, not merged): no common requirement.
