# Proposal

## Why

A subtask whose agent ends its turn without `complete_task` becomes `waiting`. This happens with weaker models: the agent just stops, although its work is not finished. Its parent is not told (`task-delegation`, "Parent wakes when a child ends") and can't complete while the subtask is open (`task-tree`, "Completion blocked by open subtasks"). Both wait until a board member helps.

Peter Kurfer decided on 2026-12-23: if a sub-agent ends its turn without `complete_task` and nothing else will continue it, its parent gets a message with its last text. This applies to every subtask, however it was created. After three stops in a row, a person must look at it.

## What Changes

The glossary uses "Stop" for a human's request to end a run, so this change calls it a **stall**.

- **The parent hears of a stalled child.** When a child's turn ends without a Completion and nothing else will continue it, its parent, a task or a chat, gets a message with the new reason `task.child_stalled`. It arrives at the end of the turn, so the parent's answer continues the run that is still open.
- **No stall** while the child has a pending question or approval request or an open subtask, while a background job runs (`run-job-tool`), or when a board member stopped the run, interrupted the turn, or wrote a message that the last turn answered.
- **The message** names the child, the number of the stall and its pull request, says what the parent can do, and quotes the last text of the child's agent (at most 2,000 characters), marked as text of another agent.
- **The third stall in a row goes to a person.** The parent gets a message for the first and second only. The count starts again when the child waits for another reason, completes, becomes Done or is cancelled.
- **Agents are told what to do** in the base skill, the playbook and the descriptions of `create_task`, `complete_task` and `send_message`. A coordinator that wakes with no open subtask and nothing left to do now calls `complete_task`; today the skill tells it to end the turn, which would be a stall.
- **A metric counts stalls:** `df.agent.stalls` with the labels `project`, `persona` and `model`, for alerts and to see which models and prompts need work (Peter Kurfer, 2026-12-24). It counts every stall, also one that the parent is not told of.
- **Unchanged:** statuses and "needs you"; `failed` and `rate_limited`; `limit_reached` and a run ended for its budget, which wait for a person; a final parent and an archived chat get no message.

## Out of Scope

- **Reporting a coordinator that ignores its stalled subtask:** rejected; both need you, so a person sees them.
- **A tool with which a parent's agent closes its own subtasks:** DF-110. Until then the parent asks a person to cancel a subtask it doesn't need.
- **Telling the parent of a run that ended at a limit:** rejected by Peter Kurfer on 2026-12-23; the parent can't really help (design, Non-Goals).
- **A configurable number of stalls:** rejected.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `task-delegation`: what a stall is, the message to the parent and its content, the count of stalls in a row; the scenario "Child waits for a human".
- `telemetry`: the counter `df.agent.stalls`.
- `factory-tools`: the description of `complete_task` (design D5).

## Impact

- **Code:** `crates/df-core/src/task_transition.rs`, `crates/df-core/src/domain.rs` (`system_reason`), `crates/df-db/src/task_events.rs`, `crates/df-db/src/run_events.rs`, `crates/df-db/src/runs.rs`, `crates/df-db/src/tasks/tree.rs` (`lock_subtree`), `crates/df-db/src/tasks.rs` (`complete_on_merge_as_tx`); `crates/df-agent-channel/src/session.rs`, `crates/df-agent-channel/src/metrics.rs`, `crates/df-agent-channel/src/tools/delegation/merge.rs`, `crates/df-orchestrator/src/webhooks.rs` (the merge webhook path); `contract/mcp/factory-tools.v2.json` (description only).
- **Database:** one column, `tasks.stalls_in_a_row`. No configuration key, no protobuf change, no new dependency.
- **Docs:** `docs/content/using/delegation.md`, `docs/content/observability/telemetry.md`, `crates/df-agent-channel/docs/configuration.md`, `crates/df-core/docs/task-transitions.md`; `product/agent-playbook.md` and `crates/df-core/skills/dark-factory-basics/SKILL.md`.
- **Domain model:** new glossary term **Stall**; **Parent task** changed. ADR-0043 amended (a parent also wakes when a child stalls). ADR-0055 stays: the stall uses its function, applier and transaction.
- **Tech debt** (`cargo xtask tech-debt for --change openspec/changes/wake-parent-on-stopped-subtask`, run on 2026-12-24 and 2026-12-27; every entry but TD-158 stays):
  - TD-68 (keep-alive tests wait on real deadlines, `crates/df-agent-channel/src/session/tests.rs`): out of scope; this change adds no keep-alive test.
  - TD-89 (the check enum exists three times, `crates/df-db/src/push_checks.rs`): out of scope; the design names this file only as the pattern for the limit.
  - TD-122 (the live appearance of the Artifacts tab has no browser test, `crates/df-e2e/tests/delegation.rs`): out of scope; this change only adds its own test to that file.
  - TD-142 (a teardown aborted at shutdown leaves the sandbox, `crates/df-agent-channel/src/session.rs`): out of scope; this change only records a metric there.
  - TD-147 (the base-branch rule exists twice in SQL, `crates/df-db/src/tasks/tree.rs`): out of scope; this change only calls `open_subtasks`.
  - TD-157 (a queued parent and its subtask on the parent's branch can start in the same scheduler pass, `crates/df-db/src/runs.rs`): out of scope; this change doesn't touch the scheduler's admission, it only ends turns and queues messages.
  - TD-158 (closing a subtree locks runs only of descendants that were open at the first read, `crates/df-db/src/tasks/tree.rs`): fixed by task 3.3, which deletes the entry. A stall of a reopened child ("Reopened after a Completion") holds the child's run row and waits for the parent, so this change makes the deadlock common (design D1, "Locks").

### Relation to other changes

- **`subtask-closing-and-deadlocks`** (archived 2026-12-26 as a proposal, not built; its sentences were kept): no common requirement. Both edit the descriptions of `create_task` and `send_message` and the section "Delegating" of the base skill and the playbook. The sentences are different: this change edits the bullet "You wake on every child that ends", the other one the rule about the own branch and new bullets, and this change kept the other one's sentences in the shared texts.
- **`subtask-without-pr-done`** (not built): acts when `complete_task` was called, this change when it was not.
- **`run-job-tool`** (not built): a task that waits for its job stays `running`, so it doesn't stall. The second to be built adds a test for this.
- **`project-links-delegation`** (not built): a delegated task that stalls wakes its parent like a subtask. That change takes delegated tasks out of the open subtasks, so a parent that waits only for a delegated task would count as stalled. The second to be built has to decide this case. It also adds "Parent hears of a stalled child" to the requirement "Delegated task wakes its parent across projects", which lists by name what applies to delegated tasks.
