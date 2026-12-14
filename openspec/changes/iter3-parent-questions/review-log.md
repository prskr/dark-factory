# Review log: iter3-parent-questions

- BASE: cd071b78b442428421d6f5bfa39544f0e4fa3cd8
- Store: none
- Status: done

Standing user instruction (2026-12-14): always fix Blocking + P1, work until done, open a PR at the end.

## Round 1 (2026-12-14)

- Implementer: f7ee2f11 (tasks 0.1–5.1, 5.3 by earlier sessions; docs by the implementer), tasks 21/22, checks: clippy `-D warnings` (without `factory-agent`, Linux-only tests), machete, file length, tests of df-agent-channel/df-db/fake-acp-agent (1322 passed) and df-web `requests` (87 passed); container tests ran (df_test_postgres); e2e `parent_questions` not run: `just e2e-local` failed loading an image into kind (host disk full, container runtime stopped answering)
- Reviewed range: BASE...f7ee2f11

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| S1 | Standards | Blocking | `crates/df-db/src/requests/tests/answering.rs:168,214`, `readdress.rs:179` | lock waits via 300 ms sleep | fix-now | fixed (bc3e2ed7) |
| P1 | Spec | Blocking | `crates/df-db/src/requests/tests/readdress.rs:141` | scenario "Unarchived chat" without df-db test | fix-now | fixed (bc3e2ed7) |
| P4 | Spec | Blocking | `crates/df-db/src/requests/tests/readdress.rs:192` | task 2.4: stored-first order is not a real race | fix-now | fixed (bc3e2ed7) |
| P8 | Spec | Blocking | `docs/adr/0043-delegation-chain-chats-as-tasks.md:22` | ADR says chats can't ask, contradicts spec | fix-now | fixed (bc3e2ed7) |
| T5.2 | Spec | Blocking | `crates/df-e2e/tests/parent_questions.rs` | e2e not run (local disk full, runtime down) | CI on the PR, then run locally | fixed (6450bea5) |
| S2 | Standards | P1 | race tests in `answering.rs`, `readdress.rs` | topic names, not behavior | fix-now | fixed (bc3e2ed7) |
| S3 | Standards | P1 | `crates/df-core/src/task_transition/chat_tests.rs:78` | name doesn't match assertion | fix-now | fixed (bc3e2ed7) |
| S4 | Standards | P1 | tests in df-agent-channel, df-db, df-web; `requests/addressee.rs:132` | "child" (glossary Avoid) | fix-now | fixed (bc3e2ed7) |
| S5 | Standards | P1 | `product/agent-playbook.md:106` | "child" (glossary Avoid) | fix-now | fixed (bc3e2ed7) |
| S6 | Standards | P1 | `docs/content/using/chats.md:85` | wrapping | fix-now | fixed (bc3e2ed7) |
| S7+P7 | Standards+Spec | P1 | `docs/content/architecture/agent-runs.md:179` | duplicate sentence; `answer_question` not in tool column | fix-now | fixed (bc3e2ed7) |
| P6 | Spec | P1 | `docs/content/using/requests.md:7` | intro implies every request is in the inbox | fix-now | fixed (bc3e2ed7) |
| S8 | Standards | P1 | `crates/df-core/src/testing.rs:86` | Notify wait without enable() | fix-now | fixed (bc3e2ed7) |
| S9 | Standards | P1 | `crates/df-db/src/task_events.rs:1` | stale module doc | fix-now | fixed (bc3e2ed7) |
| S11 | Standards | P1 | `crates/df-web/src/components/request_card.rs:144` | duplicated key-link markup | fix-now | fixed (bc3e2ed7) |
| S12 | Standards | P1 | `crates/df-web/src/components/request_card/question.rs:244` | decider branch duplicated with `by_decider` | fix-now | fixed (bc3e2ed7) |
| S13 | Standards | P1 | `crates/df-db/src/requests/addressee.rs:59` | "ended" rule as string compare duplicating df-core | fix-now | fixed (bc3e2ed7) |
| S14 | Standards | P1 | `crates/df-agent-channel/src/tools/questions.rs:106` | `Raising::from_call(..).actor` to get the principal | fix-now | fixed (bc3e2ed7) |
| S16 | Standards | P1 | `crates/df-web/src/requests/tests/addressee.rs:197` | dead line | fix-now | fixed (bc3e2ed7) |
| P2 | Spec | P1 | `crates/df-db/src/requests/tests/addressee.rs:390` | archived-chat delivery not asserted after unarchive | fix-now | fixed (bc3e2ed7) |
| P3 | Spec | P1 | `crates/df-agent-channel/src/tools/question_tests.rs:106` | inbox not asserted | fix-now | fixed (bc3e2ed7) |
| P5 | Spec | P1 | `crates/df-e2e/tests/parent_questions.rs:26` | case 1 doesn't wait for Blocked | fix-now | rejected (Blocked is transient when the chat answers first; waiting would race) |
| S10 | Standards | P2 | `crates/df-db/src/requests.rs:216` | `addressee` only set by loaders (matters when a new caller reads it off a raised row) | tech debt | tech-debt (TD-144) |
| S15 | Standards | P2 | `crates/df-db/src/requests.rs:525` | `decide*` six-parameter clump (matters when a seventh is added) | tech debt | tech-debt (TD-143) |
| X | Security | – | – | 0 findings | – | – |

User decision: standing instruction "always Blocking + P1"; the e2e question dialog was aborted, so the e2e run defaults to CI on the PR. Later: the user freed disk (cargo `target/` dirs cleaned, ~145 GiB) and restarted OrbStack, so the e2e runs locally.

## Round 2 (2026-12-14)

- Implementer: bc3e2ed7 (fix round 1; the first implementer was stopped mid-round, a fresh one finished it), e2e step still running at review time
- Reviewed range: f7ee2f11...bc3e2ed7
- Round 1 rows: S1, P1, P4, P8, S2–S9, S11–S14, S16, P2, P3 fixed (bc3e2ed7), confirmed by the Standards and Spec reviewers; T5.2 fixed (6450bea5: both e2e tests `a_subtask_asks_its_chat_and_the_chat_answers` and `archiving_the_chat_moves_its_subtasks_question_to_the_inbox` pass locally via `just e2e-local`); P5 rejected (the subtask's `Blocked` is transient when the chat answers first, so waiting for it would race); S10, S15 tech debt
- Container tests: ran (df-core 398, df-db 832, df-agent-channel, fake-acp-agent 63, df-web 1510)

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| R2-S1 | Standards | P1 | `crates/df-db/src/requests/addressee.rs:59` | unparsable parent status swallowed as "not ended" (same as before the refactor) | fix-now: propagate as `DbError` | fixed (5efbfda2) |
| R2-S2 | Standards | P1 | `crates/df-agent-channel/src/tools.rs:607` | `Raising::agent` duplicates `agent(rc)` in memory.rs, delegation.rs and inline copies | fix-now: one shared helper | fixed (5efbfda2), remnant R3-S1 |
| R2-S3 | Standards | P1 | `crates/df-db/src/requests/tests/readdress.rs:210` | race test copies `raise_question`'s body | fix-now: `raise_question_in(tx, …)` shared | fixed (5efbfda2) |
| R2-S4 | Standards | P1 | `crates/df-db/src/requests.rs:225` | `Decider::Name` undocumented | fix-now | fixed (5efbfda2) |
| R2-X | Security | – | – | 0 findings | – | – |
| R2-P | Spec | – | – | 0 new findings | – | – |

User decision: standing instruction "always Blocking + P1".

## Round 3 (2026-12-14)

- Implementer: 5efbfda2 (fix round 2), tasks 22/22, checks: fmt, clippy, machete, file length, tech-debt check; tests df-db 832, df-agent-channel, df-web 1510 pass; container tests ran
- Reviewed range: 6450bea5...5efbfda2

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| R3-S1 | Standards | P1 | `crates/df-agent-channel/src/signing.rs:172` | `actor(rc)` is the last copy of the shared agent-principal helper (helper is `pub(super)`) | fix-now | fixed (81e72cd2) |
| R3-X | Security | – | – | 0 findings | – | – |
| R3-P | Spec | – | – | 0 findings | – | – |

User decision: standing instruction "always Blocking + P1".

## Round 4 (2026-12-14)

- Implementer: 81e72cd2 (fix round 3), checks: fmt, clippy, machete; df-agent-channel tests pass (container tests ran)
- Reviewed range: 5efbfda2...81e72cd2, checked by the orchestrator (18 lines: `signing.rs::actor` replaced by the shared `tools::agent`, made `pub(crate)`; identical principal)
- No open findings.

## Finish

- Container tests: ran in every round; e2e `a_subtask_asks_its_chat_and_the_chat_answers` and `archiving_the_chat_moves_its_subtasks_question_to_the_inbox` passed locally (`just e2e-local`), the rest of the e2e suite was not run locally.
- Bazel build: not needed (no `Cargo.toml` / `Cargo.lock` change).
- Docs: `just docs-build` passed (fix round 1). Pages: `docs/content/using/requests.md`, `docs/content/using/chats.md`, `docs/content/architecture/agent-runs.md`; ADR-0043 amended.
- Tech debt: TD-144 (S10), TD-143 (S15). (S10 was first written as TD-142; `main` took that ID meanwhile, renumbered in the merge of `main`.)
- Deferred work: none new; the proposal's out-of-scope items already name DF-44 or are rejected.
- Not checked: the 390 px card check of task 4.2 (`just serve-local`); `factory-agent` (Linux-only tests, untouched).
