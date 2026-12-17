# Tasks

## 1. Verify the claude-agent-acp options (before the runtime code)

- [ ] 1.1 Run claude-agent-acp 0.115.1 (the version in `deploy/images/claude-harness/package.json`) with a run environment: `ANTHROPIC_BASE_URL` of a gateway, `ANTHROPIC_MODEL` a persona model that is not an Anthropic id (for example `glm-5.3` on Anthropic Messages), the placeholder key and the instance CA. Drive `initialize` and `session/new` over stdio and replace the "(unverified)" paragraph and the `effort`/`model` cells of the research table in `design.md` with what the adapter reports. Verified when the observed `configOptions` JSON is in `design.md` and D4/D9 keep or change their claims accordingly.

## 2. Persona reasoning effort

- [ ] 2.1 Add the migration for `personas.reasoning_effort TEXT` with the check `^[a-z][a-z0-9_-]{0,31}$` (nullable, empty means the harness default), regenerate the `sqlx` offline metadata, and verify `cargo nextest run -p df-db` plus a `cargo build -p df-db` with `SQLX_OFFLINE=true`.
- [ ] 2.2 Carry the field through `PersonaInput`, `PersonaRecord`, the save and the read in `crates/df-db/src/catalog.rs`, reusing `df_db::minion::is_valid_reasoning_effort`. Verify with tests `a_persona_is_stored_with_its_reasoning_effort` and `a_persona_rejects_a_reasoning_effort_that_is_not_a_lowercase_word` (`cargo nextest run -p df-db catalog`).
- [ ] 2.3 Add the optional field to the persona form in `crates/df-web/src/config_pages/personas.rs` (the minion's input as the model, with the same `datalist` values), with the field error for a wrong shape and no check against the model. Verify with form tests `an_invalid_reasoning_effort_shape_is_rejected_at_the_field` and `a_reasoning_effort_is_stored_below_the_field_that_a_model_accepts` (`cargo nextest run -p df-web personas`).
- [ ] 2.4 Add the e2e test `a personas reasoning effort is saved and shown` in `crates/df-e2e`: create a persona with `high`, reopen the form and see `high`; create one without a value and see an empty field. Verify with `just e2e-local` (skill `e2e`).
- [ ] 2.5 Document the field in `docs/content/using/setup.md` ("Personas": the field row and the **Agent** group) and verify `just docs-build`.

## 3. Session options in `Assign`

- [ ] 3.1 Add the message `SessionConfigValue {string id; string value;}` and `AcpHarness.config_options` (field number `<n1>`, comment that the runtime applies them in order after setup) to `contract/proto/darkfactory/agent/v1/agent.proto`. Verify with the `protoc` validation command from `contract/README.md` and `cargo build -p df-proto`.
- [ ] 3.2 Fill the field in `build_assign` (`crates/df-agent-channel/src/assign.rs`) from `PersonaInfo` (`crates/df-orchestrator/src/run_context.rs`): one `effort` entry when the persona has an effort, otherwise none. Verify with tests `config_options_hold_the_personas_reasoning_effort` and `config_options_are_empty_without_a_reasoning_effort` (`cargo nextest run -p df-agent-channel assign`).

## 4. The runtime applies and reports session options

- [ ] 4.1 After `session/new` and after `session/load`, before the first prompt, send `session/set_config_option` for each `config_options` entry in order (`crates/factory-agent/src/harness.rs`, `setup_session`). Extend the mock harness in `crates/factory-agent/src/test_harness.rs` to report `config_options` in its setup response and to record `set_config_option` calls. Verify with tests `a_configured_effort_is_set_before_the_first_prompt`, `a_loaded_session_gets_the_effort_again` and `no_session_option_is_set_without_config_options`.
- [ ] 4.2 Turn a failing entry into one `harness.session_option_ignored` notice (level WARNING) naming the id, the value and the agent's message, and continue with the remaining entries. Verify with tests `an_unknown_session_option_is_a_warning_notice` and `an_adapter_without_set_config_option_is_a_warning_notice`.
- [ ] 4.3 Track the option values from the setup response and the ones the runtime set in one shared map, and translate `current_mode_update` and `config_option_update` in `forward_session_update` (`crates/factory-agent/src/runner.rs`) into `harness.session_mode_changed` and `harness.session_options_changed` notices naming only changed values. Verify with tests `an_agent_mode_change_is_a_notice`, `the_same_mode_reported_twice_is_one_notice` and `a_model_change_of_the_agent_is_a_notice`.
- [ ] 4.4 Document the behavior: one step in the run sequence of `docs/content/architecture/agent-runs.md` and a paragraph on session options and the ignored-option notice, plus one sentence in `docs/content/using/opencode.md` that the persona's effort is applied through ACP and not in the generated configuration. Verify `just docs-build`.

## 5. Numbers and final checks

- [ ] 5.1 Assign the final field number to `AcpHarness.config_options` (the next free one at implementation time, checked against `reserved` entries), replace `<n1>` in `proposal.md` and `design.md`, and verify `openspec validate acp-session-options`.
- [ ] 5.2 Run the whole set: `cargo nextest run --all-features -p factory-agent -p df-agent-channel -p df-db -p df-web`, `cargo clippy --all-targets --all-features -- -D warnings`, `bazel --bazelrc=.bazelrc.agents build //crates/...`, and `just docs-build`. Report which container-backed tests did not run.

## Workflow follow-up

- Update the pull request description with the verification result of Task 1.1 before the board reviews the implementation.
- Propose the two follow-ups of the design ("Follow-ups") as Kaneo tasks at archive (skill `backlog`).
