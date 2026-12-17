## 1. Contract and storage

- [ ] 1.1 Add `ContextUsage { used, size }` and `AgentMessage.context_usage = 19` to `contract/proto/darkfactory/agent/v1/agent.proto`; regenerate `df-proto`; update `contract/README.md` if it lists the bodies.
- [ ] 1.2 Migration: `runs.context_used BIGINT`, `runs.context_size BIGINT`, both NULL (design D3). Failing test first in `df-db` (`df-test-postgres`): "Latest value wins", "Window changes", "Unchanged value" (no change reported), "Zero window", "Kept after the run ends". Then the checked `query!` in `df-db/src/runs.rs`; regenerate `.sqlx/`.
- [ ] 1.3 Add `context: Option<(u64, u64)>` (a small struct) to `RunView` and read it in the runs query of `task_views.rs`; test with a seeded run.

## 2. Control plane

- [ ] 2.1 Handle `Body::ContextUsage` in `df-agent-channel/src/session.rs` (`apply`): call the `df-db` function, publish `RunChanged` only when the row changed. Tests in `session/tests.rs` and `tests/agent_port.rs`: stored once, replay after reconnect stored once, "Older control plane" unknown body keeps the sequence.

## 3. Runtime

- [ ] 3.1 Replace the test `a_usage_update_of_the_harness_is_not_forwarded` by failing tests for "Usage update forwarded", "Cost is not forwarded", "Unchanged value", "Many updates in one turn" (time paused with tokio test-util), "Harness without usage updates" and the turn-end flush before `RuntimeTiming{turn}`.
- [ ] 3.2 Implement the coalescer next to `forward_session_update` (`factory-agent/src/runner.rs`, or a small module if the file limit requires it): latest value, 5 s interval, flush at turn end. Update the comment in `forward_session_update`.

## 4. Web

- [ ] 4.1 Failing render tests in `df-web` (`task_pages/view/tests.rs`, `task_pages/tests/detail.rs`, the chat view tests): "Value shown" (text, bar width, tooltip, meter attributes), "No value", "Window exceeded", "Ended run". Then the bar in the run card, shared by task and chat details (design D5); the existing k/M formatter; design tokens only.
- [ ] 4.2 "Live update": the card refreshes on `RunChanged` (test next to "Usage refreshed at turn end").

## 5. Harness check, e2e, docs

- [ ] 5.1 Make `fake-acp-agent` (spec `fake-acp-agent`) send a `usage_update` per turn; add an e2e check that the run card shows the bar (skill `e2e`).
- [ ] 5.2 Run the real adapters once with a throwaway task (claude-code and opencode personas) and confirm the table in design.md ("Verified: what the harnesses send"), above all the `size` of claude before and after its first result; record deviations in the design.
- [ ] 5.3 ADR for "context fill comes from the harness, usage stays gateway-only" (design D6; pick the number after checking all `origin` branches), add it to `docs/adr/README.md`; update `docs/architecture.md` / `design/agent-run.md` if they list the agent messages; user docs for the run card in `docs/content/` if the run card is documented there.
- [ ] 5.4 Before finishing: `cargo clippy --all-targets`, `cargo-machete`, `openspec validate acp-context-usage-bar --strict`.
