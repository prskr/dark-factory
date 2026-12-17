## 1. Verify first

- [ ] 1.1 Capture the `available_commands_update` of the real adapters in a sandbox run with model credentials: `claude-agent-acp` (also after `session/load`) and `opencode acp`, with Dark Factory skills delivered. Write the lists into design D1 (replacing the "unverified" notes), check that the Dark Factory skills appear, and review the hide list of D3 and the `chats` spec against it.
- [ ] 1.2 With the real Claude adapter, send `Peter Kurfer:` as a first block and `/review` as a second, and `/review` alone. Record whether Claude Code runs the command in each case in design D6; if both run, simplify the "Command prompts" requirement and its tasks to "no summary or memory before it".

## 2. Contract and runtime

- [ ] 2.1 Add `AvailableCommands` and `Command` to `contract/proto/darkfactory/agent/v1/agent.proto` (new body, new messages; no change to an existing field) and regenerate `df-proto`; update `contract/README.md`.
- [ ] 2.2 Failing tests first, then: forward `SessionUpdate::AvailableCommandsUpdate` in `forward_session_update` (`factory-agent/src/runner.rs`) as an `AvailableCommands` message and keep the latest list in the run state ("Available commands forwarded": three scenarios; extend `fake-acp-agent` to send an update).
- [ ] 2.3 Failing tests first, then: command turns in `build_acp_prompt_blocks` and the turn builder (`factory-agent/src/harness.rs`): the five scenarios of "Command prompts"; the deferred summary and memory block are not marked as sent.

## 3. Control plane

- [ ] 3.1 Migration for `harness_commands(project_id, persona_id, commands jsonb, updated_at)` with primary key `(project_id, persona_id)`; `df-db` module with an upsert and a read, as checked `query!`; regenerate `.sqlx/`.
- [ ] 3.2 Failing tests first, then: sanitizing (hide list, name pattern, duplicates, 200, text bounds, control characters) as a pure function with unit tests for each scenario of "Commands per persona and project"; apply it in `df-agent-channel/src/session.rs` and store; tests "List survives a reconnect" and "Older control plane" (`df_test_postgres`: run with the container-backed tests in CI).

## 4. Web

- [ ] 4.1 `GET /chats/commands?project=&persona=` in `df-web/src/chat_pages` returning the stored list (`[]` without row); test with sign-in required, and escaping.
- [ ] 4.2 Alpine component on the chat message box and the new chat dialog composer (`chat_pages/view.rs`): scenarios of "Slash command autocomplete"; refetch on persona change in the dialog. No new dependency.
- [ ] 4.3 Check the component with skill `interface-design` against the persona picker (spacing, tokens, 44 px rows on phones, keyboard, listbox roles); screenshot at 390 px and desktop widths. e2e (`df-e2e`, skill `e2e`): seed a list, type `/`, filter, choose; browser behavior is handed to QA if it cannot run.

## 5. Docs and wrap-up

- [ ] 5.1 Add **Slash command** to `product/GLOSSARY.md`; add ADR-0080 to `docs/adr/` and its index; user docs under `docs/content/` (chat page: commands and which are hidden).
- [ ] 5.2 Archive: propose a Kaneo backlog item for `@`-mentions of repository files (after board approval, skill `backlog`).
