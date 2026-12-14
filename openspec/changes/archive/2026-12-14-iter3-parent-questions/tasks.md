# Tasks

Prerequisites:
- `iter3-task-dependencies` is merged (`parent_id`, the task transitions `transition` / `apply_task_event`, the child-ended message format).
- `iter3-chats` is merged (`CHAT_TOOLS`, the `Archived` event, the chat page link).
- `question-kinds` is merged and archived first (question kinds, `QuestionAnswer` and `QuestionSpec::check`, the JSON block of the decision message, `blocking` default true, the question card). The `ask_question` and "Decisions" blocks here are written on top of it.

Container-backed tests (`df_test_postgres`) need a container socket; see `AGENTS.md`.

## 0. Tech debt (before the feature work)

Each task is a behavior-preserving refactor unless it says otherwise: the existing tests pass unchanged, apart from moves. Each deletes its `docs/tech-debt/TD-<n>.md` and runs `cargo xtask tech-debt check`.

- [x] 0.1 TD-117: split `crates/df-db/src/tasks/tests.rs` into `tasks/tests/mod.rs` (fixtures, absorbing `test_support.rs`) and one file per topic (`dependency_tests.rs` moves in too). Verify the test count of `cargo nextest list -p df-db tasks::` is unchanged and `cargo xtask check-file-length` passes.
- [x] 0.2 TD-116: move the helpers `task_events.rs` takes from `tasks.rs` (`lock_runs_then_task`, `clock_under_task_lock`, `request_stop_tx`, `PrSyncJob`) so that the dependency runs one way, from `tasks.rs` to `task_events.rs`. Verify with `cargo nextest run -p df-db tasks task_events`.
- [x] 0.3 TD-85: in `crates/df-db/src/requests.rs`, `decide` resolves the approval type once after locking, shares a `lock_pending` helper with `record_approval_in`, and passes a `DecisionRecord { state, stored, action }` instead of the tuple. Verify with `cargo nextest run -p df-db requests`.
- [x] 0.4 TD-71: add `RequestRow` helpers for the decider name and the outcome parts, and use them in `decision_message` and the cards (`request_card.rs`, `request_card/create_issue.rs`, `request_card/question.rs`). Task 3.1 and 4.2 then extend these helpers for agent deciders instead of the four copies. Verify with `cargo nextest run -p df-db decision_message` and `cargo nextest run -p df-web request_card`.
- [x] 0.5 TD-84: in `crates/df-agent-channel/src/tools.rs`, one helper builds `(actor, blocking)` and the `Raise` from a call, one builds the outcome of a raised request; `ask_question` and `request_approval` use both. Verify with `cargo nextest run -p df-agent-channel ask_question request_approval`.
- [x] 0.6 TD-119: add shared test helpers in `df-agent-channel` for single-prompt extraction and the `TurnEnded` transcript fixture, used by `tests/agent_port.rs`; tests keep their explicit cardinality and queue-order assertions. TD-16 in the same file: `eventually` waits on a notification (`Notifier` subscription or the scripted client's received messages) under one `tokio::time::timeout` and fails with `assert!`, instead of polling with `sleep`. Delete both register files. Verify with `cargo nextest run -p df-agent-channel`.
- [x] 0.7 TD-88 (behavior change for broken scripts): write a failing test that a script with an unknown step kind, and one with an unknown step field, fails to load with an error naming it; then add `#[serde(deny_unknown_fields)]` to `Sessions` and the step structs in `crates/fake-acp-agent/src/script.rs` so the untagged `ScriptFormat` no longer falls back to an empty script. Fix any checked-in script the stricter parse rejects. Verify with `cargo test -p fake-acp-agent`.

## 1. Schema

- [x] 1.1 Add the migration of design D1: `addressee_task_id`, `readdressed_at`, both `CHECK`s and the partial index. Add the fields to `RequestRow`, then regenerate `.sqlx/` (`docs/development.md`, "Updating `sqlx` Offline Metadata"). Verify:
  - with a `df-db` migration test: an existing request reads as addressed to humans, and an approval with an addressee is rejected by the `CHECK`;
  - `cargo build --workspace` passes offline.

## 2. Raising and readdressing

- [x] 2.1 Write failing `df-db` tests, then add `Addressee` to `raise_question` with the parent resolution and the `question.asked` message of design D2 and D4. The message names the kind, the options and the limits (design D4). Verify with `cargo test -p df-db raise_question`. The tests cover the spec `agent-requests` scenarios of "Question addressee" and "Question delivered to the parent", plus:
  - no parent gives `NoParent`;
  - a merged duplicate returns the existing addressee and queues no second message.
- [x] 2.2 Write failing tests, then add the `ReaddressQuestions` effect to `transition` (emitted when the resulting status becomes `completed`, `cancelled` or `failed`, and by `Archived`) and execute it with `readdress_to_humans_tx` in `apply_task_event` (design D3). Verify with `cargo test -p df-core task_transition` and `cargo test -p df-db readdress`. The tests cover:
  - the scenario "Parent cancelled with a pending question";
  - a Completion (`in_review`) emits no `ReaddressQuestions`, and the question stays addressed to the parent;
  - a failed run and exhausted resumes both emit it;
  - the `request.readdress` audit entry and the `request_changed` notification.
- [x] 2.3 Write a failing test, then emit `ReaddressQuestions` from the `Archived` arm and make sure its pending-request check counts only the chat's own requests, not questions addressed to it. Verify with `cargo test -p df-core task_transition` and `cargo test -p df-db archive`, covering the scenarios "Chat archived with a pending question" and "Unarchived chat".
- [x] 2.4 Write a test that runs the D2 race in both orders with two transactions: raising against a parent while it is being cancelled. Verify that the question always ends up addressed to humans, with `cargo test -p df-db -- a_question_raised_while_its_parent_is_being_cancelled a_parent_cancelled_while_a_question_to_it_is_being_raised`.

## 3. Answering

- [x] 3.0 Write a failing `df-db` test first: an agent answer whose `decide` runs while the parent's Done transition readdresses the question, in both orders with two transactions. The question either ends `answered` by the parent (the decision committed first) or stays `pending` and addressed to humans with `NotAddressed` returned (the readdress committed first), never answered after its readdress. Then add the `addressee` parameter and its check under the row lock to `decide` (design D5, step 4). Verify with `cargo nextest run -p df-db -E 'test(an_answer_after_a_committed_readdress) | test(a_readdress_waits_for_a_decision_in_flight)'`.

- [x] 3.1 Write failing tests, then make `decision_message` name agent deciders as `<key> (<persona>)` (design D5). Verify with `cargo test -p df-db decision_message`, covering the scenario "Parent answers" (message text).
- [x] 3.2 Write failing `df-agent-channel` tests, then add `to` to `ask_question` and the new `answer_question` (contract `factory-tools.v2.json`, handlers per design D2 and D5). Verify with `cargo nextest run -p df-agent-channel ask_question answer_question`. The tests cover:
  - the spec `factory-tools` scenarios of "ask_question" and "answer_question", including an answer that doesn't fit the kind (the `InvalidAnswer` message of `check`);
  - the `agent-requests` scenarios "Sibling tries to answer", "Readdressed question" and "Human answers a question addressed to the parent".
- [x] 3.3 Write a failing test, then add `answer_question` to `CHAT_TOOLS` (design D6). Verify with the scenario "Chat answers a subtask", via `cargo test -p df-agent-channel chat_tools`.
- [x] 3.4 Update `product/agent-playbook.md` (when to ask the parent, how to relay, answering subtasks) and the tool descriptions in `factory-tools.v2.json`. Verify that the playbook examples use `to` and `answer_question` as specified.

## 4. Web UI

- [x] 4.1 Write failing `df-db` and `df-web` tests, then filter `list_pending` and `pending_count` to requests addressed to humans and show the "parent … ended" note (design D7). Verify with `cargo test -p df-web requests`, covering the spec `request-inbox` scenarios of "Pending requests page" and "Pending count in the navigation".
- [x] 4.2 Write failing tests, then show the addressee, the readdressed note and agent deciders on the question cards (design D7). Verify with `cargo test -p df-web task_cards`, covering the scenarios of "Requests on the task timeline". Check the card at 390 px width with `just serve-local` if a container socket is available.

## 5. Fake agent and end-to-end

- [x] 5.1 Add the fake ACP agent steps for `ask_question` with `to` and for `answer_question`, taking the request id from the `question.asked` message (design D8). Verify with `cargo test -p fake-acp-agent`.
- [x] 5.2 Add the e2e `parent_questions` scenario of design D8: answered by the chat, then readdressed by archiving. Verify with `just e2e-local`; this needs a container socket, and CI runs it otherwise.
- [x] 5.3 Run `cargo clippy --all-targets --all-features -- -D warnings`, `cargo machete` and `cargo xtask check-file-length`, and check that all pass.
