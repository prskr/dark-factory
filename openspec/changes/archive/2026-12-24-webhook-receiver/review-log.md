# Review log: webhook-receiver

- BASE: b30bb0cfe6488192bd84eb7c1d173eec6e5daac3
- Store: none
- Implementer: subagent
- Status: done

## Implementation

| Section | Commit | Tasks | Notes |
|---|---|---|---|
| 1 | f3bd18b9, 2d0d424f, 4745ecbb | 1.2–1.9 (10/32) | clippy per crate (workspace build lacks OpenSSL here), Bazel build ok, Helm unittest, docs-build ok; skipped: dark-factory tests outside `forge::`, df-db, e2e. Claims for the reviewers: TDD red run seen only for 1.9; WIT variant renamed `scheme` (name clash with the function), design D13 still shows the old snippet; proposed glossary term "Signature scheme" |
| 2 | 52ff96ea | 2.1–2.8 (18/32) | receiver 50 tests, df-tls 9, df-telemetry 32, cargo deny, Bazel build and receiver/df-tls targets ok, docs-build ok; skipped: other df-agent-channel tests, dark-factory, df-gateway(-control), images_structure_test, real-CA ACME. Claims for the reviewers: `Connect` answering UNAVAILABLE and acceptor-first order in df-agent-channel `serve` untested (compile-checked only); main.rs untested; `Status` has no `maxBytes` though the board's Retention row shows it; receiver digest not in release.yaml yet |
| 3 | a00a274e, d8bef8c6, 6e399909 | 3.1–3.6 (24/32) | per-crate clippy, df-web 1779 and dark-factory 106 tests, other crates in a joint run (container-backed, podman socket at /run/podman/podman.sock), `.sqlx/` regenerated, Bazel build ok, docs-build ok. Claims for the reviewers: TDD red not seen for df-db 3.3, webhook_link, df-web webhook_receiver and project_webhook tests; untested: hourly prune call, TS copy behaviour, the serve command; deviations from design: status page reads the DB on every replica (D9 says leader memory), link uses tonic TLS instead of df-tls, secret endpoint returns a password only for basic; backends without leader election never dial; Retention row shows no size (`Status` has no `maxBytes`); breaking: metric label `origin`, `WebhookRejection::Failed` removed; proposed glossary term "Delivery record"; visual check against the boards open |
| 4 | 19a52b7c, 36430db9 | 4.1–4.4 (28/32) | helm-unittest 286 (control plane) and 15 (receiver chart), Bazel chart tests and build ok, tech-debt check ok, docs-build ok; TDD red seen for both charts. Claims for the reviewers: `webhookReceiver.tls.ca` is a path and the chart mounts only its own issuer's CA (a receiver on another private CA can't be trusted via the chart); release.yaml doesn't publish the receiver chart or pin its image; added beyond the tasks: optional NetworkPolicy, `env`, ACME values, Gateway API CRDs in `crds_catalog`, kube-linter ignore for `Recreate`; AGENTS.md "Deployment" still names one chart; the receiver binary was started by hand with the rendered config, and its ACME variant contacted Let's Encrypt production with dummy data (rejected) |
| 5–6 | 3907dfaf | 5.1–5.3, 6.1 (32/32) | docs-build ok, openspec validate ok; compose checked by `podman run` with its flags (no compose provider); 5.3 checked with a temporary df-e2e test on kind (passed, then removed; QA steps in the task). Claims for the reviewers: receiver image runs as UID 0 though its base is `nonroot` (compose sets `user: 65532:65532`); fixture teardown logged `cancel WH-1: no answer within 60s` after the control plane restart (not investigated); untested in docs: systemd unit, `podman cp`, real-CA ACME, key rotation, `trustedProxies` behind a Gateway |

## Round 1 (2026-12-24)

- Implementer: HEAD_1 3907dfaf, tasks 32/32, container tests ran from section 3 on (podman socket); sections 1–2 skipped container tests (rerun at finish)
- Reviewed range: BASE...b66c73e6 (3907dfaf plus ledger commits)
- Security: 0 findings (find mode); nothing to verify

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| S1 | Standards | Blocking | `crates/df-webhook-receiver/src/link.rs:87` | session task spawned without an owner (JoinHandle dropped) | fix-now | fixed (7ac6fcc3) |
| S2 | Standards | Blocking | `crates/df-db/src/webhook_deliveries.rs:102,121,129` | `webhook_receiver_status` queries live in module `webhook_deliveries` | fix-now | fixed (7ac6fcc3) |
| P5 | Spec | Blocking | `crates/dark-factory/src/forge.rs:1187` | "Same result on both paths" never compares with `Origin::Direct` | fix-now | fixed (7ac6fcc3) |
| P6 | Spec | Blocking | `crates/df-web/src/webhooks/tests.rs:227` | "Receiver event counted": outcome `accepted` with origin `receiver` not asserted | fix-now | fixed (7ac6fcc3) |
| P7 | Spec | Blocking | `crates/df-agent-channel/src/server.rs:121` | task 2.8: `Connect` → UNAVAILABLE after shutdown and acceptor-first order untested | fix-now | fixed (7ac6fcc3; strict order not observable, test asserts listener closed while a session drains) |
| P8 | Spec | Blocking | `crates/dark-factory/src/webhook_link/link.rs:118` | "Expired rows … deleted by the periodic cleanup": the leader's prune loop never exercised | fix-now | fixed (7ac6fcc3) |
| P3 | Spec | P1 | `crates/df-webhook-receiver/src/edge.rs:80` | a request dropped by `maxBytes` itself is counted twice (`dropped` and `rejected{spool_failed}`) | fix-now | fixed (7ac6fcc3) |
| P2 | Spec | P1 | `crates/df-web/src/webhook_receiver.rs:174` | Retention row lacks the size limit of the board (`Status` has no `maxBytes`) | fix-now | fixed (7ac6fcc3) |
| P1 | Spec | P1 | `openspec/changes/webhook-receiver/design.md:83,189,224` | D2 (df-tls), D9 (leader memory), D13 (variant name) don't match the code | fix-now | fixed (7ac6fcc3) |
| S3 | Standards | P1 | `crates/df-webhook-receiver/src/edge.rs:27`, docs, proto comment | glossary _Avoid_ word "edge" as a noun (`Edge`, `mod edge`, docs) | fix-now | fixed (7ac6fcc3) |
| P9 | Spec | P1 | `crates/dark-factory/src/main.rs:669` | `webhookReceiver` silently ignored without leader election; no startup warning | fix-now | fixed (7ac6fcc3, untested) |
| P10 | Spec | P1 | `docs/content/operations/upgrades.md:45` | new `origin` label and `duplicate` outcome of `df.webhook.requests` missing from upgrades | fix-now | fixed (7ac6fcc3) |
| S11 | Standards | P1 | `crates/df-db/src/webhook_deliveries.rs:42` | unknown outcome text silently read as `Rejected`; column `applied_at` stamps rejected rows | fix-now | fixed (7ac6fcc3) |
| S13 | Standards | P1 | `crates/df-webhook-receiver/src/http.rs:98` | `spawn_blocking` JoinError dropped without a log | fix-now | fixed (7ac6fcc3, untested) |
| S16 | Standards | P1 | `crates/df-plugins/docs/configuration.md:39` | no `plugins.<name>.webhookReceiver` row in the reference table | fix-now | fixed (7ac6fcc3) |
| S15 | Standards | P1 | `docs/content/integrations/forges/ci-reads.md:158` | prose line not wrapped at ~100 chars | fix-now | fixed (7ac6fcc3) |
| S7 | Standards | P1 | `webhook_link/link.rs:309`, `df-web/src/webhook_receiver.rs:215` | retention comparison duplicated | fix-now | fixed (7ac6fcc3) |
| S9 | Standards | P1 | `df-web/src/project_webhook.rs:111`, `dark-factory/src/forge.rs:166` | Basic-scheme `matches!` repeated | fix-now | fixed (7ac6fcc3) |
| S5 | Standards | P2 | `crates/dark-factory/src/webhook_link.rs:120-140` | hand-rolled PEM/SPKI/JWT, third copy; matters when the key type or JWT claims change | tech-debt | tech-debt (TD-157) |
| S6 | Standards | P2 | `crates/df-webhook-receiver/src/verify.rs:1` | credential check copied from df-plugins; matters when one copy's check changes and the other doesn't | tech-debt | tech-debt (TD-158) |
| S8 | Standards | P3 | `crates/df-web/src/webhook_receiver.rs:239,250` | `age()`/`size()` next to existing label helpers | | cosmetic |
| S10 | Standards | P3 | `crates/df-orchestrator/src/webhooks.rs:23` | `event_id: &str` instead of `DeliveryId` | | cosmetic |
| S12 | Standards | P3 | `crates/df-tls/src/reload.rs:175` | `mtls_incoming` is a middle man | | cosmetic |
| S14 | Standards | P3 | `crates/df-webhook-receiver/src/edge.rs:137,161` | `verified` and `check` both dispatch per scheme | | cosmetic |
| P4 | Spec | P3 | `crates/df-webhook-receiver/src/http.rs:82` | `408` for slow bodies not listed in the spec | | cosmetic |
| S4 | Standards | P3 | commits 6e399909 … 36430db9 | subjects `control-plane: wip(...)` don't start with `wip(`; squashed at the end anyway | | cosmetic |
| S17 | Standards | Rejected | `MODULE.bazel` | TD-27 untouched by the hunks (unrelated additions) | | rejected (no relation to TD-27) |

User decision: Fix blocking + P1 (S1, S2, P5–P8, P3, P2, P1, S3, P9, P10, S11, S13, S16, S15, S7, S9); S5, S6 tech debt at finish; P3-class cosmetic.

## Round 2 (2026-12-24)

- Implementer: 7ac6fcc3, fixed all 18 approved items; clippy per crate, 4703 tests passed (container-backed via podman), `.sqlx/` regenerated, docs-build ok. Notes: edited migration changes its checksum (dev databases that applied it must be recreated); S1 also refuses a session when shutdown begins while the stream opens (untested); commit trailer names Sonnet 5.6
- Reviewed range: b32a382a...7ac6fcc3
- Security: 0 findings. Spec and Standards: all 18 fix-now rows confirmed fixed.

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| R2-S2, P13 | Standards, Spec | Blocking | `crates/dark-factory/src/main.rs:670`, `crates/df-webhook-receiver/src/link.rs:725` | new branches of the fix round without a test: the startup warning without leader election, and `start_session` refusing once `stopping` is set (the JoinError log in `http.rs:464` may stay untested) | fix-now | fixed (4bc0dae1) |
| R2-S1 | Standards | P1 | `crates/df-webhook-receiver/docs/configuration.md:6` | line of 118 chars from the rewording | fix-now | fixed (4bc0dae1) |
| P12 | Spec | P1 | `contract/proto/darkfactory/webhook/v1/webhook.proto:105` | comment says "0 if there is none", but 0 only means an older receiver | fix-now | fixed (4bc0dae1) |
| P11 | Spec | P1 | `crates/dark-factory/src/forge.rs:1183` | "Same result on both paths" test uses a closed-PR event, the scenario a review event | fix-now | fixed (4bc0dae1) |
| R2-S4 | Standards | P1 | `crates/df-web/src/webhooks/tests.rs:331-361` | new test asserts `duplicate`/`receiver` again, already in `webhook_requests_are_counted_by_origin` | fix-now | fixed (4bc0dae1) |
| R2-S5 | Standards | P1 | `crates/df-db/src/webhook_deliveries/tests.rs:83` | `recorded_at =now()` lost a space | fix-now | fixed (4bc0dae1) |
| R2-S3 | Standards | P3 | `crates/df-db/src/webhook_receiver_status.rs:22-28` | retention rule on a df-db row type instead of df-core | | cosmetic |
| R2-G | Standards | P3 | `openspec/changes/webhook-receiver/specs/webhook-receiver/spec.md:39,58` | "at the edge" in a requirement name (planning artifact) | | cosmetic |
| R2-S6 | Standards | Rejected | `crates/dark-factory/src/forge.rs` | TD-115 file touched, unrelated to it | | rejected (no relation to TD-115) |

User decision: Fix blocking + P1 (R2-S2/P13, R2-S1, P12, P11, R2-S4, R2-S5); R2-S3, R2-G cosmetic.

## Round 3 (2026-12-24)

- Implementer: 4bc0dae1, fixed all 6; clippy per crate, 3142 tests passed (container-backed via podman), Bazel build and //crates/dark-factory tests ok
- Reviewed range: f1553520...4bc0dae1
- Security: not run. Outside test code and docs the diff only widens `webhook_link::generate` to `pub(crate)` (for a test), edits a proto comment and adds a test fixture to `BUILD.bazel`; checked by the orchestrator
- Spec and Standards: R2-S2/P13, P12, P11, R2-S4, R2-S5 confirmed fixed; R2-S1 only moved (see R3-1)

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| R3-1 (S1, P1) | Standards, Spec | P1 | `crates/df-webhook-receiver/docs/configuration.md:8` | rewrap left a 122-char line; break before the link | fix-now | fixed (22a03fe1, by the orchestrator, docs only) |
| R3-S2 | Standards | P3 | `crates/dark-factory/src/forge.rs:1221` | test helper `review_forge` drops the JoinHandle of its fake forge (as `tests.rs:126` already does) | | cosmetic |
| R3-S3 | Standards | P3 | `crates/dark-factory/src/forge.rs:1226-1234` | `review_env` repeats the `repo_url` update of `closed_pr_env` | | cosmetic |

User decision: Fix the P1 and finish.

## Finish (2026-12-24)

- Container tests: `bazel test --lockfile_mode=error //crates/... //plugins/...` with DOCKER_HOST=unix:///run/podman/podman.sock: 60/61 targets passed. `//crates/df-orchestrator:df_orchestrator_test` failed once in `oauth::tests::two_concurrent_callers_of_a_due_client_credentials_token_request_one_token` (`t1` vs `t2`); the change does not touch `oauth`, the test passed 3/3 on rerun: a flaky test outside this change
- Bazel build with `--lockfile_mode=error`: ok (same run)
- `just docs-build`: ok
- Tech debt created: TD-157 (S5), TD-158 (S6); renumbered from TD-156/TD-157 on the rebase onto `main`, which took TD-156
