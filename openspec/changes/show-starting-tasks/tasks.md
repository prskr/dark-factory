# Tasks

Write each test first and watch it fail (TDD). Quoted names are scenarios of this change's specs. Tests that need PostgreSQL use `df-test-postgres` (skill `rust`); state in the report which ones could not run without a container socket. No new e2e test: the stream tests in `crates/df-web/src/sse/tests.rs` run the real notifications and the real rendering.

## 1. Preparation

- [ ] 1.1 Check the assumption of `proposal.md` with one of Peter Kurfer's affected tasks: `SELECT r.number, r.state, r.outcome, r.detail, r.started_at, r.connected_at, r.ended_at FROM runs r JOIN tasks t ON t.id = r.task_id WHERE t.key = '<key>' ORDER BY r.number`. Write the result into `design.md`. Verify: at least one run after the `sandbox_lost` run has no `connected_at`. If not, stop and ask before you continue.
- [ ] 1.2 Run `cargo xtask tech-debt for --change openspec/changes/show-starting-tasks` again and name new entries in `proposal.md`. Verify: `openspec validate show-starting-tasks --strict --no-interactive` passes.
- [x] 1.3 PenPot (design D8, skill `penpot`): the variant `Starting` of `Status badge` and the partial board on "Tasks - Details Overview". Add the board to `openspec/changes/show-starting-tasks/design-boards.md` with the columns of `docs/design-workflow.md`, "Mapping views to boards". Verify: Peter Kurfer approved the board before group 4 starts. (approved 2026-12-28)

## 2. Transcript notice

- [ ] 2.1 Tests in `crates/df-db/src/transcript/tests.rs`, then the condition in `interrupt_at_run_end`, `RunOutcome::is_infrastructure_failure` in `crates/df-core/src/domain.rs`, and the label "Provisioning failed" (design D6): "Restart that never connected", "Sandbox could not be created", "Idle sandbox lost", "No capacity". The tests for "Sandbox lost notice" and "Run ends without open items" pass unchanged. Verify: `cargo nextest run -p df-core -p df-db transcript`.
- [ ] 2.2 Test in `crates/df-web/src/sse/tests.rs`: a run without items that ends `connect_timeout` adds the divider "Run #2 started" and the notice row to an open page. Verify: `cargo nextest run -p df-web sse`.
- [ ] 2.3 Docs: the row for the reason a run ended in `docs/content/using/tasks.md` (also for a run that never connected, not for missing capacity). Verify: `just docs-build`.

## 3. Status line and live update

- [ ] 3.1 Unit tests in `crates/df-core/src/task_transition/tests.rs`, then `Effect::ClearStatusLine` in `run_started` and `run_ended` (design D5), and its execution in `crates/df-db/src/task_events.rs`. Tests against PostgreSQL in `crates/df-db/src/run_events/`: "Next run starts", "Run fails" (one case per outcome of the requirement), "Work is complete". Regenerate `.sqlx/`. Verify: `cargo nextest run -p df-core -p df-db`.
- [ ] 3.2 Unit test, then `ParentTaskChanged` in `turn_started` for a task that has a parent and is `running` already (design D4). A subtask that goes from `waiting` to `running` still publishes its parent once. Verify: `cargo nextest run -p df-core task_transition`.
- [ ] 3.3 Update `crates/df-core/docs/task-transitions.md` (events `RunStarted`, `TurnStarted`, `RunEnded`). Verify: `cargo nextest run -p df-core`, `just docs-build`.

## 4. "starting" in the web UI

- [ ] 4.1 `RunState::STARTING` and `RunState::is_starting` in `crates/df-core/src/domain.rs`, with a test that pins them against each other. Then tests and the column `starting` in the queries of design D3 (`crates/df-db/src/task_views.rs`, `crates/df-db/src/chat_views.rs`): true for each of the four states, false for the other states of an active run, for a task without a run, and for a task that is not `running`. Regenerate `.sqlx/`. Verify: `cargo nextest run -p df-core -p df-db`.
- [ ] 4.2 Unit tests, then `ShownStatus` in `crates/df-web/src/components/badges.rs`, used by all views of design D3; `status_badge` becomes private to the module. Router tests in `crates/df-web/src/task_pages/tests/` and `crates/df-web/src/chat_pages/tests/`: "No sandbox yet" (list, header, status select, "Now", collapsed details strip), "Filter and actions", "Running task", "Done task", "Failed task", "Starting chat" (list, phone header, Overview), "Running chat". Also: a starting subtask in the Subtasks tab, a starting task under "Needed by". Verify: `cargo nextest run -p df-web`.
- [ ] 4.3 Stream tests in `crates/df-web/src/sse/tests.rs` and `crates/df-web/src/chat_pages/tests/live.rs`: "Status changes while viewing", "First turn begins" (list and header), "Subtask on the page of its parent", "Message to an idle run", and the chat list when the first turn begins. Each test waits less than the 5 s of the safety poll, so that it fails without the notification. Verify: `cargo nextest run -p df-web`.
- [ ] 4.4 Search `crates/df-e2e` for tests that expect the status "running" or no badge right after a start, and adjust them. Verify: `just e2e-local` or the e2e workflow.
- [ ] 4.5 Docs: `docs/content/using/tasks.md` ("Status" and "Status cues on a row"), `docs/content/using/chats.md` ("The chat list"), `docs/design-system.md` ("Badges and chips" and the PenPot mapping of `Status badge`). Verify: `just docs-build`.

## 5. "Now"

- [ ] 5.1 Tests in `crates/df-web/src/task_pages/tests/resume.rs`, then the shared function and the reason from the newest ended run in `crates/df-web/src/task_pages/resume.rs` (design D7): "Sandbox lost", "Restart fails too", "Restart by a message". The existing tests of the resume time pass unchanged. Verify: `cargo nextest run -p df-web resume`.
- [ ] 5.2 Tests in `crates/df-web/src/chat_pages/tests/details.rs`, then `ResumeNote` in `overview_region` and its callers: "Chat waits for its resume time", "Chat starts again", "Chat works". Verify: `cargo nextest run -p df-web chat_pages`.
- [ ] 5.3 Docs: the text of "Now" in `docs/content/using/tasks.md` and `docs/content/using/chats.md`; `docs/content/architecture/agent-runs.md` ("How a run ends": what the page shows during a restart); `docs/design-system.md` ("Details overview"). Verify: `just docs-build`.

## 6. Integration checks

- [ ] 6.1 `cargo clippy --all-targets --all-features -- -D warnings`, `cargo machete`, `cargo nextest run -p df-core -p df-db -p df-web -p df-orchestrator -p df-agent-channel`, `openspec validate show-starting-tasks --strict --no-interactive`.
- [ ] 6.2 Compare the task page and the chat page with the board of task 1.3 (`docs/design-workflow.md`, "Comparing a view"). Verify: the report lists no open defect.

## Workflow follow-up

- At archive: propose the backlog task "Retry after a lost node" (design, "Finding: what a lost node does to the retry"; skill `backlog`).
