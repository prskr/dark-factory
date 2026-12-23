# Review log: sidecar-services

- BASE: 30ad059e
- Store: none
- Status: done
- DESIGN: `openspec/changes/sidecar-services/design-boards.md` (9 boards, approved 2026-12-21). The proposal commit after it (`0db03d42`) only names tech-debt entries; the UI scope is unchanged.
- DOCKER_HOST: unix:///run/podman/podman.sock
- Spikes 1.1–1.4: left open by the user's decision (need a Kata cluster); the change can finish as `untested` at best for them.

## Implementation batches

| Batch | Sections | Commit | Tasks after |
|---|---|---|---|
| 1 | 2, 3 | 6e4a978c, d6b358ca | 5/52 |
| 2 | 4, 5, 6 | 89fa0a43..76cb16ad | 17/52 |

- Batch 2 BLOCKED on artifact questions (to the user): (1) own limit below the default request / own request above the default limit gives an invalid pod; (2) spec order "LimitRange defaults, then request = limit" vs Kubernetes (limit copied to a missing request first), code follows Kubernetes; (3) the run-network-policy delta and task 4.2 name a Cilium per-run policy, but df-k8s has no `cilium` mode (verified).
- User decisions 2026-12-22: (1) defaults yield to own values (new requirement "Sidecar default resources", 4.1 reopened); (2) and (3) spec texts fixed. Commit 6ecf48b3. `cargo clean` run (disk full, 16 GB freed).

| 3 | 4.1 (reopened), 7 | 5e4c1aa4..185bed2b | 20/52 |
| 4 | 8 | ..b4669a83 | 22/52 |
| 5 | 9 | stopped, uncommitted | 22/52 |

- Batch 5 stopped by the user (2026-12-22): e2e iterations too slow on a full disk (first e2e run lost after 65 min to ENOSPC, `cargo clean` twice). Uncommitted e2e work in the tree (df-e2e fixtures, `tests/sidecars.rs`, fake-acp-agent scripts, e2e-local.sh, values-e2e.yaml, demo.md); no sidecar e2e test passed yet. Kind cluster `df-e2e` kept. To resume: more disk, then batch 5 again, with one e2e invocation for the `sidecars` test file.
- 2026-12-23: disk enlarged (/home/dev 365 GB free); batch 5 resumed with the same implementer.

| 5 (resumed) | 9 | 65f061fb (subject reworded from `e2e: wip(...)` by the orchestrator, tree unchanged) | 46/52 |
| 6 | 10 | fe1fe99d | 47/52 |

- Batch 6 BLOCKED: 10.1 needs results of spikes 1.2 (browser flags) and 1.4 (listeners); docs call both unverified. How-to examples smoke-tested with plain Podman (user 1000, no capabilities), not in a sidecar pod. Proposed artifact change: design D7 says the Playwright MCP path is usable as is, but it came back relative (`../../var/factory/shared/...`); the how-to says to pass an absolute path. Proposed glossary entry "File entry".
- User decisions 2026-12-23: spikes closed by the e2e results, Kata/flags/listeners to a backlog follow-up (Kaneo not connected in this session: task not created yet, for the finish step); 10.1 ticked; D7 reworded; glossary "File entry" added. Commit 99b133f4, tasks 52/52.

## Round 1 (2026-12-23)

- Implementer: HEAD_1 99b133f4, tasks 52/52, checks per batch reports (fmt, clippy incl. df-e2e, machete, tests of touched crates, full e2e suite, docs-build), container tests ran with /run/podman/podman.sock
- Reviewed range: 30ad059e...99b133f4
- Standards: 13 findings (S1–S13, 4 hard, 9 judgement); report kept for classification. Note: S1 stems from the orchestrator's glossary entry ("sidecar file" under _Avoid_), written after the code.
- Spec: 7 findings (P1–P7), coverage 44/44 scenarios mapped.
- Security: 0 findings (not traced: quota.rs arithmetic, df-core/src/sidecar.rs beyond check_mounts, e2e fixtures).

- Batch 5 notes: full e2e suite green, 23/23 sidecar tests; no product bug found; test/host fixes: quota fits 3 sidecar sandboxes, test sidecar honours SIGTERM, kind node pid limit raised by hand (`podman update --pids-limit 16384 df-e2e-control-plane`, recurs on a fresh cluster on this host); Landlock disabled on this kernel, so sidecar runs under Landlock untested; 9.12 has no positive control; seen, not investigated: a held HTTPS request had no egress log entry 30 s after curl gave up; the test sidecar is a mode of fake-acp-agent in the test project image.

- Batch 4 notes: no browser check against the boards; deviations for review: name "new" refused (route clash, propose spec), log modal Refresh in the first body row instead of the header, task section re-polls only until the pod exists, untested text "The sidecars can't be read right now."; not seen red: a_board_member_gets_general_and_no_sidecars_tab, the_log_of_a_sidecar_the_run_does_not_have_is_not_found; `effective_resources` moved df-k8s → df-core; PenPot used read-only (verified).

- Batch 3 notes: untested: runner.rs wirings (sidecar MCP servers into session setup, shared dir into artifact roots) and mount detection in a real pod (for e2e); not seen red: file-grows test, events.rs parser test; beyond tasks: factory-tools.v2.json `write_artifact` description names /var/factory/shared.

- Batch 2 notes: 4.4 event fixtures hand-written (spike 1.1 open); several 4.3/4.4/6.x tests not seen red; ConfigMap garbage collection untested; dark-factory and df-web tests not run in this batch.

- Commits from `d6b358ca` on are unsigned (user decision 2026-12-21: the gpg forward fails in this sandbox); the squashed commit gets signed.
- Batch 1 notes: 4.6 partly done early (chart keys); design gap: a sidecar limit below the instance default request gives an invalid pod (for batch 2, 4.1); df-db tests not seen red; df-e2e skipped by clippy and `sqlx prepare` (no OpenSSL headers without `OPENSSL_DIR`); proposed glossary entry "File entry".

## Round 1 findings (2026-12-23, range 30ad059e...99b133f4)

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| P1 | Spec | Blocking | `df-web/src/config_pages/sidecars.rs:218` | name `new` refused, not in the spec | add `new` to the reserved names in the spec (orchestrator) + scenario test | open |
| P4 | Spec | Blocking | `docs/content/using/sidecars.md:61` | `--proxy-server` and the host check stated as fact, unverified | mark both unverified | open |
| P5 | Spec | Blocking | `df-e2e/tests/sidecars.rs:321` | 9.16–9.18, 9.22 don't assert `sandbox_lost` / full reason | assert outcome and reason prefix | open |
| P6 | Spec | Blocking | `df-e2e/tests/sidecars.rs:267` | 9.12 without positive control | allowed direct target succeeds from the same sidecar | open |
| P7 | Spec | Blocking | `df-orchestrator/src/scheduler/sidecar_tests.rs:140` | "Change during a run" / "Chat run" prompt THEN untested | df-agent-channel test on `build_assign` | open |
| P2 | Spec | P1 | `df-web/src/task_pages/sidecars.rs:207` | Refresh in body, board puts it in the header | move to header | open |
| P3 | Spec | P1 | `df-web/src/task_pages/sidecars.rs:144` | own text "can't be read right now" untested | router test | open |
| S1 | Standards | P1 | glossary vs `SidecarFile`, `sidecar_files` | "sidecar file" under _Avoid_ of the new entry; code means one file of an entry | drop "sidecar file" from _Avoid_ (orchestrator's wording) | open |
| S2 | Standards | P1 | `docs/architecture.md:32` | graph lacks `orch --> sbx` | add edge | open |
| S3 | Standards | P1 | `df-web/src/config_pages/sidecars*.rs` | `LIST_ID` across files, not a `Region` | `Region::SidecarsList` | open |
| S4 | Standards | P1 | `factory-agent/docs/configuration.md:95` | line over 100 chars | rewrap | open |
| S5 | Standards | P1 | `deploy/e2e/e2e-local.sh:495` | TD-146 file changed, entry not named | name TD-146 in the proposal (orchestrator) | open |
| S7 | Standards | P1 | `df-web/.../sidecars.rs:216`, `df-db/.../sidecars.rs:141` | duplicated project validation | one df-core function | open |
| S8 | Standards | P1 | `factory-agent/src/mcp_relay.rs:237` | renewal lock held across network awaits (deliberate, verified) | comment why and what bounds it | open |
| S11 | Standards | P1 | `df-k8s/src/render.rs:463` | middle-man `effective_resources` clashing with df-core's | inline | open |
| S12 | Standards | P1 | `df-web/.../form.rs:306` | stale doc comment | fix | open |
| S13 | Standards | P1 | `docs/architecture.md` | Owns cells miss new modules | add | open |
| S6 | Standards | P2 | `factory-agent/src/mcp_relay/events.rs` | second hand-written SSE parser | tech debt: matters when an SSE fix is needed in both | tech-debt (TD-156) |
| S9 | Standards | P3 | `df-k8s/src/quota.rs:41` | `Result<(), String>` message builders | cosmetic | cosmetic |
| S10 | Standards | P3 | `df-k8s/src/quota.rs:61` | six-parameter `check_value` | cosmetic | cosmetic |

Security: 0 findings.

User decision: Fix blocking + P1 (2026-12-23). Orchestrator artifact edits for P1 (spec), S1 (glossary), S5 (proposal): a8bff925. Fix round 1 sent to the implementer for the rest.

## Round 2 (2026-12-23)

- Implementer: HEAD_2 11cc9f5f, FIXED P1–P7, S2–S4, S7, S8, S11–S13 (artifact parts of P1, S1, S5 by the orchestrator in a8bff925); checks fmt, clippy, machete, docs-build ok; tests of 8 crates 4735/4737, 2 failures pass on rerun (design-system.md entry added; a factory-agent git test inherits the global commit signing of this sandbox); the 5 changed e2e tests 5/5 (kind pid limit raised by hand again); full e2e suite not rerun.
- Reviewed range: 99b133f4...11cc9f5f
- Standards: 0 findings, all 15 code rows fixed. Spec: all 17 fix-now rows fixed, new scenario tested, 1 new finding. Security: 0 findings (validation move keeps every check at both call sites; log dialog still escapes).

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| P8 | Spec | Blocking (convergence rule: minor, in code the fix round changed) | `df-web/src/config_pages/sidecars.rs:216` | `new` is refused only by the form; the other reserved names also by df-core, so the df-db write path lets `new` through | move the `new` check into df-core's reserved-name check, same message | open |

User decision: fix P8 (2026-12-23); the orchestrator checks the small diff itself.

## Round 3 (2026-12-23)

- Implementer: HEAD_3 e57f4083, FIXED P8 (`new` refused in `SidecarSpec::validate` with the same message; df-web check removed; test `the_name_of_the_new_sidecar_page_is_refused`, seen red); df-web 1707/0; df-db refusal of `new` follows from `validate_in_project`, no own test.
- Reviewed range: 11cc9f5f...e57f4083 (3 files, +12/-6), checked by the orchestrator: matches the finding. P8: fixed (e57f4083).
- No blocking finding open.

## Finish (2026-12-23)

- Checks by the orchestrator at e57f4083: df-core + df-db 1649/1649 (Podman socket); `bazel build --lockfile_mode=error //crates/... //plugins/...` ok; `just docs-build` ok.
- Tech debt: TD-156 (S6), approved by the user (written as TD-153, renumbered at the rebase onto main, which had taken TD-153).
- Backlog tasks not created (Kaneo not connected; user decision: list in the report): `idea` "Verify sidecars on Kata, Playwright proxy flags and harness listeners", the unverified parts of spikes 1.1, 1.2 and 1.4 (Kata RuntimeClass, Landlock under sidecars, Playwright `--proxy-server`, background hosts and flags, harness local listeners). Also the two follow-ups the proposal marks "backlog (proposed at archive)": a factory tool that reads sidecar logs for the agent, and agent environment from a sidecar.
- Status done: no blocking finding open; container-backed tests ran (Podman socket), full e2e suite green at 65f061fb, the 5 changed e2e tests green after fix round 1; Landlock under sidecars not testable on this kernel (in the docs as unverified).
- Rounds: 3 (two with reviewers, one checked by the orchestrator). Findings: 18 fixed, 1 tech debt (TD-156), 2 cosmetic, 0 rejected.

Round 1 rows P1–P7, S1–S5, S7, S8, S11–S13: fixed (11cc9f5f, a8bff925). S6 P2, S9/S10 P3: unchanged.
