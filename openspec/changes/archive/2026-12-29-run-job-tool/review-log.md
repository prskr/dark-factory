# Review log: run-job-tool

- BASE: 2fe4e176
- Store: none
- Implementer: subagent (vibe not installed)
- Status: done

## Implementation (2026-12-28)

- DOCKER_HOST: unix:///run/podman/podman.sock (found by the section 1 implementer; the preflight probe missed it because `XDG_RUNTIME_DIR` is unset)

| Section | Commit | Tasks |
|---------|--------|-------|
| 1 Contract | 24d8ba5a | 4/34 |
| 2 Runtime job registry | 195dd497..1706f8fd | 9/34 |
| 3 Runtime dispatch and run loop | 301a90bf..b8b53901 | 14/34 |
| 4a Control plane state, migration, message, session (4.1–4.4) | 451cadb2..af466201 | 18/34 |
| — Artifacts: mark done while a job runs dropped (user decision), `parent_at_work` specified | acf74cad | — |
| 4b Control plane keep-alive, chat, tools, stop (4.5–4.11) | 21cc2657 | 25/34 |
| 5–6 Web UI and e2e | 07b3083d, 710a6ae0 | 29/34 |
| 7–8 Instructions, docs, checks, ADR | 713f55f3..72ae0596 | 34/34 |

HEAD_1: 72ae0596. Final checks: fmt, clippy, machete, file length, openspec validate, docs-build ok; nextest of factory-agent, df-core, df-db, df-agent-channel, df-orchestrator, df-web with PostgreSQL: 5383 passed, 2 ignored. Not rerun after section 6: e2e. Note: `design/agent-run.md` §6.0 "There is no user-triggered run cancel yet" looks stale (predates this change).

Unverified claims to pass to the reviewers: `JobEnded` dropped with a warning and the `AwaitingJob` phase ignored in `df-agent-channel/src/session.rs` until task 4.4 (untested stopgap).

Section 2 notes for the reviewers: the "Same rights as the harness" test reads a named file under `/data/runtime` instead of the spec's glob `cat /data/runtime/outbox/*` (the glob gives "No such file" under Landlock, not a permission error); spec wording to adjust. Beyond the spec: leftover processes of a job's group are killed when its shell exits; symlinks under `/tmp/df-jobs` are not followed (tests named in the report).

Section 3 unverified claims: a runtime budget ending during the job wait reports END_TURN with detail "Wall clock budget ended while waiting for a job" (detail untested); a job tool called while the turn is being interrupted returns the cancelled result and starts nothing (untested). The 3.5 test lives in `tests/jobs.rs`, not `connection.rs` (file length). A pending job is counted off when its `job.ended` prompt enters a turn (design D4).

Section 4a notes: the migration also changes the SQL function `parent_at_work` (an `awaiting_job` parent counts like `awaiting_input`), not in the specs yet. NUL bytes in job output are replaced before the message is stored. Open artifact question: "Marked done while a job runs" (run-orchestration, task 4.6) cannot happen, because `TaskStatus::can_mark_done` rejects a `running` task and only `DoneBy::Board` finalizes with `Done` (verified by the orchestrator). User decision: drop the scenario (also "Job ends right before mark done"); done in acf74cad.

Section 4b notes: the tests of 4.5–4.7, 4.10 and 4.11 passed without a production change (behavior from 4.1–4.4); not mutation-checked. Tests were not rerun after a final `cargo fmt` rewrap and docs edits. Untested: the transcript showing the harness's `run_job` call ("Job call not stored"), a job start and `job.ended` in a chat (e2e 6.2).

Sections 5–6 notes: e2e full suite 193 passed, 1 failed: `transcript.rs a_failed_load_is_retried_with_the_button_and_the_focus_moves_to_the_row` fails here on BASE 2fe4e176 as on HEAD (same timeout), passes in main's CI at 2b03d73b: environmental, not caused by this change. Not run: e2e `seed`, `demo_seed`, `unlanded_lookup` (skipped by the e2e script). The 5.2 test was never red (the "Job" name came with section 4). Test 6.1 runs with the e2e instance's `runs.keepAliveSeconds` 0, not 5 as the task says (stricter). Local e2e needs `LD_LIBRARY_PATH` for `libssl.so.4` and a raised PID limit on the kind node.

## Round 1 (2026-12-28)

- Implementer: 72ae0596, tasks 34/34, checks fmt/clippy/machete/file-length/validate/docs-build ok, nextest 6 crates 5383 passed; container tests ran (podman); e2e 193/194 (one environmental failure, also on BASE)
- Reviewed range: 2fe4e176...72ae0596
- Security: 0 findings (implementer claims on symlinks, tail, process group, NUL, fencing checked and hold)

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| S1 | Standards | Blocking | `crates/df-db/src/jobs.rs:6` | df-db decides on the wire type `JobEnded` (architecture rule 3: domain rules take df-core types; no decision allows it). Verified: the only `df_proto::agent` import in df-db | map at the edge (session.rs) to a plain struct | open |
| P1 | Spec | Blocking | `crates/df-e2e/tests/jobs.rs` | "Job call not stored": the transcript showing the harness's `run_job` call with its command is untested | assert in e2e | open |
| P2 | Spec | Blocking | `specs/jobs/spec.md` "Same rights as the harness" | the scenario's glob can't give a permission error; the test names a file | fix spec wording (orchestrator) | open |
| P3 | Spec | Blocking | `crates/df-e2e/tests/jobs.rs:90` | "Job from a chat": the job's working directory and read-only checkout untested | extend the chat-job script and assertion | open |
| P4 | Spec | P1 | `crates/factory-agent/src/tests/runner_idle.rs:1192` | budget end during the job wait: run report detail untested | assert the detail | open |
| P5 | Spec | P1 | `crates/factory-agent/src/runtime_handler.rs:96` | job tool during an interrupt returns cancelled; untested, not in the design | test + one line in design D1 | open |
| P6 | Spec | P1 | `crates/df-core/src/run_transition.rs:418` | `JobWaitStarted` also from `preparing`/`awaiting_input`; doc says the task stays running (false from `awaiting_input`) | limit to `Running`, adjust doc and test | open |
| P7 | Spec | P1 | `crates/df-agent-channel/src/session/command_tests.rs` | "Job ends right before a stop" not tested as a whole | add `JobEnded` before the `Cancelled` report | open |
| P8 | Spec | P1 | `tasks.md` 6.1 | task says keepAliveSeconds 5, the test uses 0 | fix the task text (orchestrator) | open |
| S2 | Standards | P1 | `crates/df-web/src/task_pages/tests/stop_cancel.rs:113` | asserts a tone class (CODING_STANDARDS: classes only where they are the contract) | drop the class assertion | open |
| S3 | Standards | P1 | `proposal.md`, tech debt | TD-92/150/151 (`df-db/src/transcript.rs`) not named | name them as staying (orchestrator) | open |
| S4 | Standards | P1 | `docs/tech-debt/TD-68.md` | the new real-deadline keep-alive tests are not in its paths | add the path | open |
| S7 | Standards | P1 | `crates/factory-agent/src/tests/jobs.rs:180` | wall-clock bound `< 1 s` (avoid timing tests) | assert no `JobEnded` yet instead | open |
| S8 | Standards | P1 | `docs/content/architecture/agent-runs.md:156`, `using/chats.md:247`, `using/tasks.md:62` | paragraphs not reflowed to ~100 chars | reflow | open |
| S5 | Standards | P2 | `runtime_handler.rs:98`, `tools.rs:51`, `factory-agent/src/jobs.rs:33`, `df-db/src/jobs.rs:57` | job tool names, the `job.ended` reason and the tail limit copied across crates | tech debt | tech-debt (TD-159) |
| S6 | Standards | P3 | `factory-agent/src/jobs.rs:494`, `df-db/src/jobs.rs:78` | duration formatted differently in `job.killed` and `job.ended` | cosmetic | cosmetic |

Status after fix round 1 (ad3cf7fe; artifact items in 882885c2): S1, P1, P3, P4, P5, P6, P7, S2, S4, S7, S8 fixed (ad3cf7fe); P2, P8, S3 fixed (882885c2). P3 deviation, accepted by the orchestrator: the test asserts the chat job's working directory and the reset checkout (`/data/repo`, detached HEAD at `origin/main`), not a failing write; the chats spec "Read-only checkout" (base spec, l. 218) has no file-system write block. `fake-acp-agent` `mcp` steps now report tool call arguments (`raw_input`) as a real harness does (needed for P1).

## Round 2 (2026-12-29)

- Implementer: ad3cf7fe (fix round 1), checks fmt/clippy/machete/file-length/tech-debt/validate/docs-build ok, nextest 6 crates 5048 passed, e2e filter `a_job_` passed (full e2e not rerun)
- Reviewed range: 72ae0596...ad3cf7fe
- Security: 0 findings. Standards: S1, S2, S4, S7, S8 resolved. Spec: P1–P8 resolved (P5 except its `cancel_job` half, see P9); P3 deviation confirmed against the base chats spec.

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| S10 | Standards | P1 | `crates/df-agent-channel/src/session/job.rs:10` | mapping rules of the new conversion untested (unknown `end` → exit, negative or missing duration → 0) | small table test | fixed (84f4d971) |
| P9 | Spec | P1 | `crates/factory-agent/src/runtime_handler.rs:268`, design D1 | D1 says a job tool during an interrupt starts or stops nothing; only `run_job` is tested | add the `cancel_job` case | fixed (84f4d971) |
| E1 | Orchestrator | P1 | `crates/fake-acp-agent/src/agent.rs` | `raw_input` now in every fake tool call of the e2e suite; only `a_job_` e2e tests ran after it | run the full e2e suite | fixed (3571d9c2: the full run found `sidecar_scratch_empty_each_run` failing from it; `raw_input` is now opt-in per step) |
| S11 | Standards | P3 | `crates/df-agent-channel/src/session/job.rs:1` | module doc "The wire form of a job's end" names the input, not what it does | cosmetic | cosmetic |
| S12 | Standards | P3 | `crates/df-agent-channel/src/session/command_tests.rs:183` | test tail duplicates the stop test above | cosmetic | cosmetic |

User decision (round 2): fix the 3 P1 (S10, P9, E1).

## Round 3 (2026-12-29)

- Implementer: 84f4d971, 3571d9c2, tasks 34/34, checks fmt/clippy/file-length/validate/machete ok, nextest factory-agent, df-agent-channel, fake-acp-agent 1180 passed, full e2e 193 passed, 1 failed (`transcript.rs a_failed_load_is_retried_with_the_button_and_the_focus_moves_to_the_row`, fails on BASE too), container tests ran
- Reviewed range: adebb811...3571d9c2
- Security: not run (test code and the test-only fake agent)
- No blocking finding open.

## Finish (2026-12-29)

- Container tests: ran (podman socket) in every round; none skipped.
- Bazel build: not needed (no `Cargo.toml` or `Cargo.lock` changed).
- Docs: `just docs-build` ok.
- Tech debt: TD-159 (S5).
- Deferred work: the proposal's Out of Scope items (jobs view and cancel action, configurable job limit, log size cap) not filed; the user chose no Kaneo connection.
- Standards: 0 findings; S10, P9, E1 confirmed fixed. Spec: 0 findings; S10, P9, E1 confirmed fixed, the `[job]` e2e step still reports its arguments.

User decision (round 1): Fix blocking + P1. P2, P8 and S3 are artifact edits done by the orchestrator (fixed in the round 1 fix commit of the orchestrator); the rest goes to the implementer as fix round 1. S5 becomes tech debt at the finish.
