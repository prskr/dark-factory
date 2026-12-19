## 1. Contract and storage

- [x] 1.1 Add `ContextUsage { used, size }` and `AgentMessage.context_usage = 19` to `contract/proto/darkfactory/agent/v1/agent.proto`; regenerate `df-proto`; update `contract/README.md` if it lists the bodies.
- [x] 1.2 Migration: `runs.context_used BIGINT`, `runs.context_size BIGINT`, both NULL (design D3). Failing test first in `df-db` (`df-test-postgres`): "Latest value wins", "Window changes", "Unchanged value" (no change reported), "Zero window", "Kept after the run ends", "New run after a continuation" (and "Context usage is not token usage" of `model-usage`: run usage with a stored context value stays the gateway's tokens). Then the checked `query!` in `df-db/src/runs.rs`; regenerate `.sqlx/`.
- [x] 1.3 Add `context: Option<(u64, u64)>` (a small struct) to `RunView` and read it in the runs query of `task_views.rs`; test with a seeded run.
- [x] 1.4 TD-15: inline `notify_run` into its only caller (run creation in `df-db/src/runs.rs`), so `RunChanged` for a run state change is published only by `apply_run_event`; delete `docs/tech-debt/TD-15.md` and run `cargo xtask tech-debt check`. Existing run tests stay green (pure refactor, no new test).

## 2. Control plane

- [x] 2.1 Handle `Body::ContextUsage` in `df-agent-channel/src/session.rs` (`apply`): call the `df-db` function, publish `TaskChanged` only when the row changed (design D3; precedent `apply_push` for a body that writes in the batch transaction). Tests in `session/tests.rs` and `tests/agent_port.rs`: stored once, "Changed value" (`TaskChanged`, no `RunChanged`), "Unchanged value" (nothing published), replay after reconnect stored once, "Older control plane" unknown body keeps the sequence.

## 3. Runtime

- [x] 3.1 Replace the test `a_usage_update_of_the_harness_is_not_forwarded` by failing tests for "Usage update forwarded", "Cost is not forwarded", "Unchanged value", "Many updates in one turn", "Held value sent later", "Turn end order", "Update between turns" (time paused with tokio test-util), "Survives a reconnect" and "Harness without usage updates".
- [x] 3.2 Implement the coalescer next to `forward_session_update` (`factory-agent/src/runner.rs`, or a small module if the file limit requires it): latest value, 5 s interval with a timer for a held value, flush at turn end before `RuntimeTiming{turn}`. Update the comment in `forward_session_update`.

## 4. Web

- [x] 4.1 Failing render tests in `df-web` (`task_pages/view/tests.rs`, `task_pages/tests/detail.rs`, the chat view tests): "Value shown" (text, bar width, tooltip, meter attributes), "No value", "Window exceeded", "Ended run", "Meter for assistive technology", "Below 50%", "From 50%", "From 95%". Then the bar in the run card, shared by task and chat details (design D5, boards in `design-boards.md`); the existing k/M formatter; design tokens only.
- [x] 4.2 Failing test first, "Live update": the card refreshes on `TaskChanged` (test next to "Usage refreshed at turn end"). Add "Bar in a chat run" for the chat details.

## 5. Harness check, e2e, docs

- [x] 5.1 Add the `usage_update` script step to `fake-acp-agent` (spec `fake-acp-agent`, "Usage update step", test first); add an e2e check that the run card shows the bar (skill `e2e`).
- [x] 5.2 Run the real adapters once with a throwaway task (claude-code and opencode personas, and a mistral-vibe persona once that harness is merged: does it send `usage_update`, with which `used` and `size`) and confirm the table in design.md ("Verified: what the harnesses send"), above all the `size` of claude before and after its first result; record deviations in the design. (done 2026-12-19 by hand in the dev environment: the reporting works for claude-code and opencode; mistral-vibe not merged yet)
- [x] 5.3 ADR for "context usage comes from the harness, usage stays gateway-only" (design D6; pick the number after checking all `origin` branches), add it to `docs/adr/README.md`; update `docs/architecture.md` / `design/agent-run.md` if they list the agent messages; user docs for the run card in `docs/content/` if the run card is documented there.
- [x] 5.4 Before finishing: `cargo clippy --all-targets`, `cargo-machete`, `openspec validate acp-context-usage-bar --strict`.
