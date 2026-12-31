# Tasks

Write each test first and watch it fail (TDD). Scenario names refer to this change's specs. Tests that need PostgreSQL use `df-test-postgres` (skill `rust`); state in the report which ones could not run without a container socket. No e2e test: the tool adds no UI, and the tests below run the real tool call against PostgreSQL.

## 1. Preparation

- [ ] 1.1 Check that `subtask-closing-and-deadlocks` and `wake-parent-on-stopped-subtask` are built, and rebase the MODIFIED requirements on the current specs. Run `cargo xtask tech-debt for --change openspec/changes/cancel-subtask-tool` again and compare it with `proposal.md`. Verify: `openspec validate cancel-subtask-tool --strict --no-interactive` passes.
- [ ] 1.2 Delegated tasks (design D4). The change built second, this one or `project-links-delegation`, adds the scenario "a delegated task is refused" to `factory-tools` "cancel_subtask" with a test through the real tool call, and makes sure that the message about a stalled delegated task doesn't offer the tool. If `project-links-delegation` is built, do it here. If not, add it as a task to `openspec/changes/project-links-delegation/tasks.md`. Verify: `cargo nextest run -p df-agent-channel cancel`, or the new task is there.

## 2. Cancel by the parent's agent

- [ ] 2.1 Unit tests in `crates/df-core/src/task_transition/tests.rs`, then `CancelledBy` (design D2) in `crates/df-core/src/task_transition.rs`: `ParentAgent` has the effects of `Board` without `NotifyParent` and with the reason in the audit details; `Board` and `Ancestor` behave as today. Adjust the existing callers and `crates/df-core/docs/task-transitions.md`. Verify: `cargo nextest run -p df-core`.
- [ ] 2.2 `df-db` tests in `crates/df-db/src/tasks/tests/cancel_tree.rs`, then `cancel_subtask` in `crates/df-db/src/tasks.rs` and the cause as an argument of `cancel_subtree` (`crates/df-db/src/tasks/tree.rs`). `cancel_subtask` finds the subtask with its own condition on project and parent, not with `child_task_id` (design D4). `task-delegation` "Subtask not needed any more", "Pull request and descendants" (statuses and audit entries; no job for the forge is queued), "Dependent task does not start", "Subtask already ended", "Chat cancels a task". Lock order (design D6): one lock test with `df_test_postgres::wait_for_lock_wait` for a subtask without a run. A transaction holds the parent's task row, the cancel of the subtask waits for it, and the transaction then locks the subtask's row; this is a deadlock today. Then add the root's parent to the statement in `lock_subtree` that locks the task rows, and to the description of the locks in `crates/df-core/docs/task-transitions.md`. The existing tests in the file pass unchanged. Regenerate `.sqlx/`. Verify: `cargo nextest run -p df-db cancel_tree close_tree`.

## 3. The tool

- [ ] 3.1 Descriptor tests in `crates/df-agent-channel/src/assign/tests.rs`, then the entry in `contract/mcp/factory-tools.v2.json` (design D7) and `cancel_subtask` in `CHAT_TOOLS` (`crates/df-agent-channel/src/assign.rs`): `factory-tools` "Offered to every kind of run" and "Description". Verify: `cargo nextest run -p df-agent-channel assign`.
- [ ] 3.2 Tool tests in a new file `crates/df-agent-channel/src/tools/delegation/cancel_tests.rs`, all through `tools::execute`, then `crates/df-agent-channel/src/tools/delegation/cancel.rs` and its line in `run_handler` (`crates/df-agent-channel/src/tools.rs`). `factory-tools` "Result names what is left", "Not a subtask", "Already cancelled" (also for a deleted subtask: `DbError::TaskDeleted` is answered like an ended one, not as an internal error), "Missing reason"; `task-delegation` "Not an own subtask", "Secret in the reason", "Cancel, then complete" (both calls, then the end of the run: `in_review`, no message); `chats` "Cancel from a chat". Verify: `cargo nextest run -p df-agent-channel cancel`.
- [ ] 3.3 Test in `crates/df-agent-channel/src/tools/delegation/tree_tests.rs` for `factory-tools` "Completion with an open subtask", then the text in `open_subtasks_outcome` (`crates/df-agent-channel/src/tools/delegation.rs`). Verify: `cargo nextest run -p df-agent-channel tree`.

## 4. Texts and docs

- [ ] 4.1 Unit test for `task-delegation` "Stalled subtask", then the new sentence in the message of `wake-parent-on-stopped-subtask` (design D7). Verify: `cargo nextest run -p df-core`.
- [ ] 4.2 The bullets of design D7 in `product/agent-playbook.md` and `crates/df-core/skills/dark-factory-basics/SKILL.md`. Verify: both say the same, no text tells a parent to ask a person for a cancel, `cargo nextest run -p df-core`.
- [ ] 4.3 Docs: `docs/content/using/delegation.md` (tool table, "Completing with open subtasks", "The parent wakes when a child ends"), `docs/content/using/tasks.md` (status `cancelled`, row "Cancel task"), `docs/content/using/chats.md` (tools of a chat run), `docs/content/architecture/agent-runs.md` (tool table), `crates/df-agent-channel/docs/configuration.md` (four places say that only a board member cancels, or that every cancel wakes the parent: the run outcome `cancelled`, "stop requested", the end of a task that wakes its parent, and how a run is stopped). Verify: no text in `docs/content` tells a parent to ask a person for a cancel, `just docs-build`.

## 5. Integration checks

- [ ] 5.1 The existing tests for the unchanged scenarios of the MODIFIED requirements pass. Then `cargo clippy --all-targets --all-features -- -D warnings`, `cargo machete`, `cargo nextest run -p df-core -p df-db -p df-agent-channel -p df-web`, `openspec validate cancel-subtask-tool --strict --no-interactive`.

## Workflow follow-up

- At archive: DF-110 stays open. Propose to reduce its description to the part that is left (`proposal.md`, "Out of Scope"), or to close it if Peter Kurfer doesn't want that part (skill `backlog`).
