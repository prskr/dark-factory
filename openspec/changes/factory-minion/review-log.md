# Review log: factory-minion

- BASE: 8ac1f3220c4afe3edde1480b15de02433635b54b
- Store: none
- Status: done

## Round 1 (2026-12-09)

- Implementer (part 1): c12dd2aa, 4a22c0f0, tasks 25/30; BLOCKED on 2.1 (ADR-0064). Open: 2.1, 7.3, 7.4, 7.10, 8.1. Checks: fmt, clippy, machete, Helm, docs-build, bazel build ok; df-web full rerun after CSS trim pending; e2e not run.
- User decision on 2.1: ADR-0064 accepted as written. Implementer resumed to finish 2.1, 7.3, 7.4, 7.10, 8.1.
- Implementer (part 2): HEAD_1 = d7973bb5 (c16bef5c, d7973bb5), tasks 30/30. Checks: fmt, clippy, machete, docs-build, bazel build ok; cargo tests all pass (df-web 1402/1402; others 1917 pass, 2 skipped); Bazel `//crates/df-web:df_web_test` failed on "No space left on device". Container tests ran; e2e: only `the_minion_writes` ran (full suite not run: disk full).
- Reviewed range: 8ac1f322...d7973bb5
- Security: 0 findings.

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| S1 | Standards | Blocking | `crates/dark-factory/src/outbox.rs:193` | Poll loop with sleep and no deadline in a test | fix-now | fixed (next round's implementer commit) |
| S2 | Standards | Blocking | `crates/df-gateway/src/inference/complete/tests.rs:414` | Poll loop with sleep and no deadline in a test | fix-now | fixed (next round's implementer commit) |
| S3 | Standards | Blocking | `crates/df-db/src/minion/tests.rs:156,185` | Lock wait by fixed 300 ms sleep instead of `wait_for_lock_wait` | fix-now | fixed (next round's implementer commit) |
| P1+P2 | Spec | Blocking | `task_pages/view.rs:438`, `config_pages/personas.rs:375`, `minion_pages.rs:76`, `components/forms.rs:54` | 🪄 buttons deviate from approved boards (placement, size, inset, text under button, no read-only / disabled styles) | fix-now | fixed (next round's implementer commit) |
| P4 | Spec | Blocking | `crates/df-web/src/minion_pages.rs:128` | Title 🪄 call sends `project_id: None` | fix-now | fixed (next round's implementer commit) |
| P7 | Spec | Blocking | `docs/content/security/inference-endpoint.md` | Prompt-injection limits (D4) missing (task 8.1) | fix-now | fixed (next round's implementer commit) |
| P8 | Spec | Blocking | `crates/df-web/src/minion_pages/tests.rs` | "Call fails", "Cancel the suggestion", running state untested | fix-now | fixed (next round's implementer commit) |
| S4 | Standards | P1 | `crates/df-minion/src/outbox.rs:31` | Unused `KINDS` | fix-now | fixed (next round's implementer commit) |
| S5 | Standards | P1 | `crates/df-minion/src/call.rs:11`, `metrics.rs:58` | Job as `&str` instead of `JobKind` | fix-now | fixed (next round's implementer commit) |
| S7 | Standards | P1 | `crates/df-web/src/minion_pages.rs:103` | Effort hint detected by message substring | fix-now | fixed (next round's implementer commit) |
| S8 | Standards | P1 | `crates/df-minion/src/jobs.rs:56` | `task()` returns instructions | fix-now | fixed (next round's implementer commit) |
| S10 | Standards | P1 | `crates/df-web/src/task_pages/view.rs:955` | `#[cfg(test)]` helper in production module | fix-now | fixed (next round's implementer commit) |
| S11 | Standards | P1 | `crates/df-minion/src/outbox/tests.rs:215` | Test named after the design | fix-now | fixed (next round's implementer commit) |
| S13 | Standards | P1 | `crates/df-web/src/task_pages/view.rs:424-443` | `$root.querySelector('#title')` ×5 | fix-now | fixed (next round's implementer commit) |
| S14 | Standards | P1 | `crates/dark-factory/src/main.rs:588` | Minion dispatcher drain not in TD-17 | fix-now | fixed (next round's implementer commit) |
| P9 | Spec | P1 | `crates/df-web/src/config_pages/providers/minion.rs:110` | OpenAI effort suggestions untested | fix-now | fixed (next round's implementer commit) |
| P10 | Spec | P1 | `crates/df-web/src/minion_pages/tests.rs` | No unauthenticated request test per route | fix-now | fixed (next round's implementer commit) |
| P6 | Spec | P2 → fix (user) | `crates/df-web/src/chat_pages/view.rs:258` | No 🪄 on chat topic rename | fix-now | fixed (next round's implementer commit) |
| P3 | Spec | P3 → fix (user) | `crates/df-web/src/config_pages/providers/minion.rs:89-105` | Panel padding/widths off the boards | fix-now | fixed (next round's implementer commit) |
| S6 | Standards | P3 → fix (user) | `crates/df-minion/src/call.rs:9`, `service.rs:33` | `Caller`/`About` data clump | fix-now | fixed (next round's implementer commit) |
| S12 | Standards | Rejected → fix (user) | `crates/df-db/migrations/20261209000001_model_usage_minion.sql:7` | Column `client` vs caller naming | fix-now (rename to `caller_kind`) | fixed (ee1aab06, 4e06d465) |
| P5 | Spec | P3 | `crates/df-gateway-control/src/model_call.rs:83` | `Code::Unknown` retried, not in spec | keep; name it in docs | cosmetic |
| P11 | Spec | P3 | — | "Control plane restart" only covered by generic outbox | accept | cosmetic |
| S9 | Standards | P3 | `crates/df-db/src/minion.rs:20-72` | Item order | optional while touching | cosmetic |
| S15 | Standards | P3 | Helm values, MODULE.bazel, … | TD files touched without worsening | none | cosmetic |

User decision: Fix blocking + P1, plus P6, P3, S6 and S12.

- Fix round 1: ee1aab06. BLOCKED on CSS budget (60502/60000 with board-faithful markup) and disk. User decisions: raise the CSS budget to 61000 (swc→esbuild would not help: the budget is the Tailwind stylesheet); user freed the disk. Implementer resumed: budget, deterministic e2e running-state step, full df-web / dark-factory / e2e runs.

## Round 2 (2026-12-09)

- Implementer: HEAD_2 = 8c30d70d (ee1aab06, 8c30d70d), tasks 30/30. Checks: fmt, clippy, machete ok; df-web 1407/1407, dark-factory 83 (2 ignored), fake-acp-agent 52; Bazel `//crates/df-web:df_web_test` ok; minion e2e passed. Container tests ran.
- Reviewed range: d7973bb5...8c30d70d
- Security: 0 findings.
- Round-1 rows: fixed in ee1aab06/8c30d70d: S1, S2, S3, S4, S5, S6, S7 (moved to gRPC boundary, see S17), S8, S10, S11, S13, S14, P1+P2, P3, P4, P5 (docs note), P7, P8, P9, P10. Not fully fixed: S12 (proposal.md:18, tasks.md:15), P6 (see P12, P13).

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| P12 | Spec | Blocking | `crates/df-web/src/minion_pages.rs:157`, `scripts/minionSuggest.ts:81` | Chat 🪄 failure shows TITLE_ERROR, not the topic text of the spec | fix-now | fixed (next round's implementer commit) |
| P13 | Spec | Blocking | `crates/df-web/src/minion_pages/tests.rs:503-546` | Chat "Call fails" scenario untested | fix-now | fixed (next round's implementer commit) |
| S16 | Standards | Blocking | `crates/df-e2e/tests/minion.rs:232-238` | Fixed provider names break e2e isolation (`E2E_REPEAT=2`) | fix-now | fixed (next round's implementer commit) |
| S12 | Standards | Blocking | `openspec/changes/factory-minion/proposal.md:18`, `tasks.md:15` | `client` still named after the rename (plus stale 7.10 note) | fix-now | fixed (next round's implementer commit) |
| P14 | Spec | Blocking | rename form, `crates/df-web/src/task_pages/view.rs` | Phone: Save/Cancel not on a second row (boards) | fix-now | fixed (next round's implementer commit) |
| S17 | Standards | P1 | `crates/df-gateway-control/src/model_call.rs:86` | Effort rejection by message suffix at gRPC boundary | document in contract | fixed (4e06d465) |
| S18 | Standards | P1 | `crates/df-e2e/tests/minion.rs:143-156` | Running step depends on a fixed 5 s delay | fix-now | fixed (next round's implementer commit) |
| P15 | Spec | P1 | `crates/df-web/src/config_pages/providers/minion.rs:113-124` | Phone: effort hint not under its input | fix-now | fixed (next round's implementer commit) |
| P16 | Spec | P1 | `docs/content/using/factory-minion.md:58-64`, `chats.md` | Docs: "next to", chat off state and error text | fix-now | fixed (next round's implementer commit) |
| S19 | Standards | P1 | `crates/df-e2e/tests/minion.rs:30,240` | "two providers" comments | fix-now | fixed (next round's implementer commit) |
| S20 | Standards | P1 | `crates/df-e2e/tests/minion.rs:231-238` | Constants mid-file; `slow-e2e` duplicates prefix | fix-now | fixed (next round's implementer commit) |
| S21 | Standards | P1 | `chat_pages/view.rs:242`, `task_pages/view.rs:407` | Duplicated `Suggest` literal | fix-now | fixed (next round's implementer commit) |
| S22 | Standards | P1 | `crates/df-gateway-control/src/model_call/tests.rs:181` | Test name | fix-now | fixed (next round's implementer commit) |
| S23 | Standards | P1 | `crates/df-web/src/assets.rs:263` | Stale budget comment | fix-now | fixed (next round's implementer commit) |
| S24 | Standards | P1 | `docs/content/using/chats.md:26-28` | Repeated sentence | fix-now | fixed (next round's implementer commit) |

User decision: Fix blocking + P1.

## Round 3 (2026-12-09)

- Implementer: HEAD_3 = 4e06d465, tasks 30/30. Checks: fmt, clippy, machete ok; df-web 1409, df-gateway-control 95, df-gateway, fake-acp-agent 52, df-e2e ok; docs-build, openspec validate ok; minion e2e passed twice against one instance (`E2E_REPEAT=2`). Container tests ran.
- Reviewed range: 8c30d70d...4e06d465
- Security: 0 findings.
- Round-2 rows: all fixed in 4e06d465 (P12, P13, P14, P15, P16, S12, S16, S17, S18, S19, S20, S21, S22, S23, S24). Round-1 S12 and P6 now fixed (4e06d465).

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| P17 | Spec | Blocking | `crates/df-web/src/task_pages/view.rs:416` | Phone: closed header wraps long title below key (regression) | fix-now | fixed (next round's implementer commit) |
| S25 | Standards | Blocking | `crates/fake-acp-agent/src/upstream.rs:240-262` | Gate test relies on real-time timeouts (`start_paused` unsuitable: real TCP) | fix-now (held-count probe) | fixed (f19c3bfa, f833125b) |
| P18 | Spec | P1 | `crates/df-web/scripts/minionSuggest.ts:84` | Proxy 502 text glued to the error | fix-now | fixed (next round's implementer commit) |
| P19 | Spec | P1 | `crates/df-web/src/task_pages/view.rs:416-431` | Phone rename layout untested | fix-now | fixed (next round's implementer commit) |
| S26 | Standards | P1 | `crates/df-e2e/tests/minion.rs:266` | Key located by styling class | fix-now | fixed (next round's implementer commit) |
| S28 | Standards | P1 | `crates/df-e2e/tests/minion.rs:286-294` | Unexplained tolerances | fix-now | fixed (next round's implementer commit) |
| S29 | Standards | P1 | `crates/df-web/scripts/minionSuggest.ts:6` | Comment wrap | fix-now | fixed (next round's implementer commit) |
| S27 | Standards | P2 → fix (user) | `crates/df-e2e/tests/minion.rs:306`, `tests/ui.rs:28`, `tests/mcp_oauth.rs:445` | Viewports repeated per file | fix-now | fixed (next round's implementer commit) |

User decision: Fix blocking + P1 + S27 (fix round 3 of 3).

## Round 4 (2026-12-09)

- Implementer: HEAD_4 = f19c3bfa, tasks 30/30. Checks: fmt, clippy, machete, docs-build ok; df-web 1410, fake-acp-agent 52, df-e2e compiles; minion e2e passed twice (`E2E_REPEAT=2`), mcp_oauth phone test twice, one ui.rs test once. Container tests ran.
- Reviewed range: 4e06d465...f19c3bfa
- Security: 0 findings. Spec: 0 new findings.
- Round-3 rows: fixed in f19c3bfa: P17, P18, P19, S25, S26, S27, S28. Not fixed: S29 (see S30).

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| S31 | Standards | P1 | `crates/fake-acp-agent/src/upstream.rs:281` | Held-count check could miss a release by the quick request | fix-now | fixed (f833125b) |
| S34 | Standards | P1 | `crates/df-web/src/task_pages/tests/detail.rs:480` | Key row found by CSS classes | fix-now | fixed (f833125b) |
| S30 | Standards | P1 | `crates/df-web/scripts/minionSuggest.ts:7` | 135-char comment line (S29 residue) | fix-now | fixed (f833125b) |
| S32 | Standards | P1 | `crates/df-e2e/tests/transcript.rs:14-21`, `tests/egress_rules.rs:21-28` | Local DESKTOP/PHONE copies | fix-now | fixed (f833125b) |
| S33 | Standards | P1 | `crates/df-e2e/tests/ui.rs:1302` | Lost reason for the wide viewport | fix-now | fixed (f833125b) |
| S35 | Standards | Rejected | `crates/df-web/src/task_pages/tests/detail.rs:471` | TD-70 hit | rejected (unrelated: no `ContentBlock` literal added) |

User decision: small cleanup of S30–S34, checked by the orchestrator, then finish.

- Cleanup: f833125b (26+/25−, test code and comments), checked by the orchestrator against S30–S34. fmt, clippy ok; fake-acp-agent 52, df-web 1410 passed; df-e2e compiles.

## Finish (2026-12-09)

- Container tests: ran in every round (unix:///var/run/docker.sock); minion e2e passed twice against one instance. Full e2e suite (all tests) not run in this change; the touched e2e tests ran (minion, mcp_oauth phone sheet, one ui.rs test).
- Bazel: `bazel build --lockfile_mode=error //crates/... //plugins/...` ok (f19c3bfa; the cleanup touched no build inputs).
- Docs: `just docs-build` ok. Pages added/changed: `using/factory-minion.md` (new), `using/model-providers.md`, `using/setup.md`, `using/tasks.md`, `using/chats.md`, `security/inference-endpoint.md`, `observability/telemetry.md`, `operations/upgrades.md`, `operations/` HTTPRoute note.
- Tech debt created: none. TD-17 extended (minion dispatcher drain).
- Backlog: DF-199 (PR summary on mark done), DF-200 (minion model per project), both `idea`; DF-119 named for minion budgets.
- Status of rows above: every `open` row of rounds 1–3 is fixed (see each round's "Round-n rows" line).
