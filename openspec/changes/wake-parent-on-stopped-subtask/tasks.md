# Tasks

Write each test first and watch it fail (TDD). Scenario names refer to this change's specs. Tests that need PostgreSQL use `df-test-postgres` (skill `rust`); state in the report which ones could not run without a container socket.

## 1. Preparation

- [ ] 1.1 Run `cargo xtask tech-debt for --change openspec/changes/wake-parent-on-stopped-subtask` again and compare it with `proposal.md`. Check which changes of "Relation to other changes" were built meanwhile: with `run-job-tool`, add a scenario and a test that a turn end with a running job is no stall; with `project-links-delegation`, ask the board about a parent that waits only for a delegated task, and add "Parent hears of a stalled child" to its requirement "Delegated task wakes its parent across projects". Verify: `openspec validate wake-parent-on-stopped-subtask --strict --no-interactive` passes.

## 2. Rule and message (df-core)

- [ ] 2.1 Unit tests in `crates/df-core/src/task_transition/stall_tests.rs`, then the count and the facts of design D2 in `TaskSnapshot`, the rule in `turn_ended`, the count (D3), and `TaskEvent::ChildStalled` with the effect that raises it. "Stalled child": "Agent just stops", "Message queued as the turn ends", "Pending request", "Open subtask", "Finished subtasks", "Interrupted turn", "Stopped run", "Board member talks to the child", "Run without a turn". "Stalls in a row", as sequences of events: "Third stall", "Parent sends a message after the third stall", "Board member's message", "Reopened after a Completion", "Run ends later". "Final or archived parent". Also: a task without a parent never stalls, and a run that ends `limit_reached` or for its budget is no stall. Update `crates/df-core/docs/task-transitions.md`. Verify: `cargo nextest run -p df-core`.
- [ ] 2.2 Unit tests, then the text of the message (design D4) and `system_reason::CHILD_STALLED` with the name "Subtask stalled" (`crates/df-core/src/domain.rs`): "Last text", "Long text" (also a cut next to a multi-byte character), "Turn without text".

## 3. Database and delivery (df-db)

- [ ] 3.1 Migration for `tasks.stalls_in_a_row`. `df-db` tests in a new file `crates/df-db/src/tasks/tests/stall.rs`, then load the facts and store the count in `crates/df-db/src/task_events.rs`. Test each fact against rows that the real events wrote: "Board member talks to the child", "Resumed after a rate limit", "Interrupted turn", "Pending request" (question and approval), "Open subtask", "Finished subtasks", "Third stall" (also that `list_task_items` reports the task as needing you). Regenerate `.sqlx/`.
- [ ] 3.2 `df-db` tests in the same file, then load the last text and queue the message: "Run ends later", "Chat as parent", "Two children while the parent is in a turn", "Final or archived parent", "Last text", "Turn without text". With two transactions (`df_test_postgres::wait_for_lock_wait`): "Message queued as the turn ends" in both orders, and a stall and a subtree cancel don't deadlock.
- [ ] 3.3 Session tests in a new file `crates/df-agent-channel/src/session/stall_tests.rs` with the metric probe, then `df.agent.stalls` (design D6): the transition reports a stall, `set_idle_tx` returns it, the session records it after the commit. "Stall counted", "Stall that the parent is not told of" (both cases), "Turn end without a stall"; also that a replayed phase message does not count again. Docs: the table in `docs/content/observability/telemetry.md`, with one example query for the share of stalls per persona. Verify: `cargo nextest run -p df-agent-channel`, `just docs-build`.

## 4. Agents, guide and e2e

- [ ] 4.1 The texts of design D5: descriptor tests in `crates/df-agent-channel/src/assign/tests.rs`, then the descriptions of `create_task`, `complete_task` and `send_message` in `contract/mcp/factory-tools.v2.json`; the bullet in "Delegating", the bullet in "Escalating" and the sentence in "Finishing" in `product/agent-playbook.md` and `crates/df-core/skills/dark-factory-basics/SKILL.md`. `subtask-closing-and-deadlocks` edits "Delegating", `create_task` and `send_message` too: keep its sentences if it was built first. Verify: skill and playbook say the same; `cargo nextest run -p df-core -p df-agent-channel`.
- [ ] 4.2 E2e test in `crates/df-e2e/tests/delegation.rs` (skill `e2e`) for "Continue in the open run": the child ends its turn without `complete_task`, the coordinator is woken and sends "continue", and the child completes in the same run. New markers in `crates/fake-acp-agent/scripts/delegation.yaml`.
- [ ] 4.3 Docs: `docs/content/using/delegation.md` (the message, the three stalls, what a parent can do; correct "The parent wakes when a child ends"), `crates/df-agent-channel/docs/configuration.md` (the message to the parent). Verify: `just docs-build`.

## 5. Integration checks

- [ ] 5.1 The test for "Child waits for a human" uses a blocking question to a human, and the tests for "Child completes", "Completion, then merge", "Child fails" and "Child cancelled" pass unchanged. Then `cargo clippy --all-targets --all-features -- -D warnings`, `cargo machete`, `cargo nextest run -p df-core -p df-db -p df-agent-channel`, `just e2e-local` or the e2e workflow, `openspec validate wake-parent-on-stopped-subtask --strict --no-interactive`.
