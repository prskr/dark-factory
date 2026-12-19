# Tasks

## 1. Verify the claude-agent-acp options (before the runtime code)

- [ ] 1.1 Run claude-agent-acp 0.115.1 (the version in `deploy/images/claude-harness/package.json`) with a run environment: `ANTHROPIC_BASE_URL` of a gateway, `ANTHROPIC_MODEL` a persona model that is not an Anthropic id (for example `glm-5.3` on Anthropic Messages), the placeholder key and the instance CA. Drive `initialize` and `session/new` over stdio and replace the "(unverified)" paragraph and the claude cells of the research table in `design.md` with what the adapter reports (categories, `effort` present or not, `mode` values). Verified when the observed `configOptions` JSON is in `design.md` and D1/D11 keep or change their claims accordingly.
- [ ] 1.2 In the same setup and with OpenCode, send one prompt, then `session/set_config_option` for effort and mode between turns, then a second prompt; record in `design.md` that the second turn runs with the new values (the request body at the gateway or the harness's own log). Verified when the result is in the research section.

## 2. Persona defaults

- [ ] 2.1 Add the migration for `personas.reasoning_effort` and `personas.session_mode` (`TEXT`, nullable, check `^[a-z][a-z0-9_-]{0,31}$`), regenerate the `sqlx` offline metadata, and verify `cargo nextest run -p df-db` plus a `cargo build -p df-db` with `SQLX_OFFLINE=true`.
- [ ] 2.2 Rename `df_db::minion::is_valid_reasoning_effort` to a shared shape check and carry both fields through `PersonaInput`, `PersonaRecord`, the save and the read in `crates/df-db/src/catalog.rs`. Verify with tests `a_persona_is_stored_with_its_effort_and_mode` and `a_persona_rejects_an_effort_that_is_not_a_lowercase_word` (`cargo nextest run -p df-db catalog`).
- [ ] 2.3 Add both optional fields to the persona form in `crates/df-web/src/config_pages/personas.rs` (the minion's effort input as the model), with a field error for a wrong shape and no check against the model. Verify with form tests `an_invalid_effort_shape_is_rejected_at_the_field` and `effort_and_mode_are_stored_without_a_model_check` (`cargo nextest run -p df-web personas`).
- [ ] 2.4 Document both fields in `docs/content/using/setup.md` ("Personas") and verify `just docs-build`.

## 3. Wire

- [ ] 3.1 Add `SessionOptionValue`, `AcpHarness.config_options` (`<n1>`), `SetSessionOption` as `ControlMessage` body `<n3>`, and `SessionOptions`, `SessionOption`, `SessionOptionChoice` as `AgentMessage` body `<n2>` to `contract/proto/darkfactory/agent/v1/agent.proto`, with comments from design D4. Verify with the `protoc` validation command from `contract/README.md` and `cargo build -p df-proto`.

## 4. Runtime

- [ ] 4.1 Keep the agent's option list from the setup response, every `set_config_option` result and every update in one shared state next to the transcript translator (`crates/factory-agent/src/harness.rs`, `src/runner.rs`). Extend the mock harness in `crates/factory-agent/src/test_harness.rs` to report options with categories in its setup response, accept and record `set_config_option`, and send `config_option_update`/`current_mode_update` on request.
- [ ] 4.2 After `session/new` and after `session/load`, before the first prompt, set each `config_options` entry in order, resolved by category; a failing entry becomes one `harness.session_option_ignored` notice. Then send `SessionOptions`. Verify with tests `a_configured_effort_is_set_before_the_first_prompt`, `a_loaded_session_gets_the_start_values_again`, `no_session_option_is_set_without_start_values`, `a_category_the_agent_does_not_offer_is_a_warning_notice`, `an_adapter_without_set_config_option_is_a_warning_notice` and `the_offered_options_are_reported_after_setup`.
- [ ] 4.3 Handle `SetSessionOption`: apply at once while no turn runs, otherwise after the turn ends and before the next prompt, latest value per category wins; emit `harness.session_option_set` or the ignored notice, then `SessionOptions`. Verify with tests `a_change_while_awaiting_input_is_applied_at_once`, `a_change_during_a_turn_is_applied_after_it` and `the_last_change_of_a_category_during_a_turn_wins`.
- [ ] 4.4 Translate `current_mode_update` and `config_option_update` in `forward_session_update` into one `harness.session_options_changed` notice naming only changed values, followed by `SessionOptions`. Verify with tests `an_agent_mode_change_is_a_notice`, `the_same_change_reported_twice_is_one_notice` and `a_model_change_of_the_agent_is_a_notice`.

## 5. Control plane

- [ ] 5.1 Add the migration for `runs.session_options jsonb` and the table `task_session_options (task_id, category, value, set_by, set_at)` with primary key `(task_id, category)` and `ON DELETE CASCADE`; the `df-db` functions to store a run's options (`IS DISTINCT FROM`), read the latest stored options of a task, and read and upsert task choices. Regenerate the `sqlx` metadata. Verify with `cargo nextest run -p df-db session_option`.
- [ ] 5.2 Apply `SessionOptions` in the channel session (`crates/df-agent-channel/src/session.rs`): filter to `thought_level` and `mode`, bound as design D5, store, publish `RunChanged` on change. Verify with tests `the_model_option_is_not_stored`, `an_unchanged_report_publishes_nothing` and `an_oversized_report_is_bounded`.
- [ ] 5.3 Fill `config_options` in `build_assign` (`crates/df-agent-channel/src/assign.rs`) from the persona (`PersonaInfo`, `crates/df-orchestrator/src/run_context.rs`) and the task's choices, `thought_level` before `mode`. Verify with tests `start_values_hold_the_personas_defaults`, `a_task_choice_replaces_the_persona_default` and `start_values_are_empty_without_values` (`cargo nextest run -p df-agent-channel assign`).
- [ ] 5.4 Add `df_db::set_session_option`: check category and value against the latest stored options, upsert the choice, audit `task.session_option`, and publish the `run_session_option` notification when the task's run is active; the replica holding the stream sends `SetSessionOption` (`crates/df-db/src/notify.rs`, `session.rs`, like `run_interrupt`). Verify with tests `a_choice_is_stored_audited_and_sent_to_the_running_run`, `a_choice_between_runs_is_stored_and_not_sent`, `a_value_not_offered_is_rejected` and `the_model_category_is_rejected`.

## 6. Web

- [ ] 6.1 Add `POST /tasks/{key}/session-option` and `/chats/{key}/session-option` (`crates/df-web/src/task_pages.rs`, `chat_pages.rs`), answering 204 or 409 with "Not offered by the agent". Verify with handler tests `choosing_an_offered_effort_answers_without_content` and `choosing_a_value_not_offered_answers_conflict`.
- [ ] 6.2 Render the pickers in the message box (`composer_action` in `crates/df-web/src/task_pages/view.rs`) from the latest stored options of the task's runs, refreshed on `RunChanged`; no picker without options. Verify with view tests `the_message_box_shows_effort_and_mode_pickers`, `the_message_box_shows_no_picker_without_options` and `option_names_are_escaped`.
- [ ] 6.3 Review the pickers with the interface-design skill against the existing composer at desktop and 390 px width, and fix what it finds.
- [ ] 6.4 Add e2e tests in `crates/df-e2e` with the fake agent reporting options: `a personas effort and mode are saved and shown`, and `choosing an effort in a chat shows it in the transcript`. Extend `fake-acp-agent` to report effort and mode options and accept `set_config_option`. Verify with `just e2e-local` (skill `e2e`).

## 7. Docs

- [ ] 7.1 Document session options: one step in the run sequence of `docs/content/architecture/agent-runs.md`; in `docs/content/using/` the pickers, that a choice holds for the task's later runs, what effort and mode do in each harness, that plan mode is advisory (design D11) and that only `plan` changes behavior under Claude Code; one sentence in `docs/content/using/opencode.md` that effort and mode are set through ACP, not in the generated configuration. Verify `just docs-build`.

## 8. Numbers and final checks

- [ ] 8.1 Assign the final field numbers `<n1>`, `<n2>`, `<n3>` (the next free ones at implementation time, after the bodies of `acp-context-usage-bar` and `chat-slash-commands` if they merged first, checked against `reserved`), replace the placeholders in `proposal.md` and `design.md`, and verify `openspec validate acp-session-options --strict`.
- [ ] 8.2 Run the whole set: `cargo nextest run --all-features -p factory-agent -p df-agent-channel -p df-db -p df-web -p fake-acp-agent`, `cargo clippy --all-targets --all-features -- -D warnings`, `bazel --bazelrc=.bazelrc.agents build //crates/...`, and `just docs-build`. Report which container-backed tests did not run.

## Workflow follow-up

- Update the pull request description with the results of Tasks 1.1 and 1.2 before the board reviews the implementation.
- Propose the two follow-ups of the design ("Follow-ups") as Kaneo tasks at archive (skill `backlog`); live model switching references TD-153.
