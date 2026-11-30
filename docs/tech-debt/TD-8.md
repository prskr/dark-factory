+++
title = "Provider teardown blocks the scheduler loop"
severity = "medium"
area = "df-agent-channel scheduler"
paths = ["crates/df-orchestrator/src/scheduler.rs", "crates/df-orchestrator/src/runs.rs"]
locations = []
issue = "#121"
origin = "code review of `iter1-run-orchestration` (`df-agent-channel`, 2026-10-19)."
+++

`crates/df-orchestrator/src/scheduler.rs` (`enforce_timeouts`, Gone handling), `crates/df-orchestrator/src/runs.rs` (`finish_run`)

`finish_run` awaits `provider.teardown`, and `enforce_timeouts` calls it for each timed-out run in sequence, inside the `select!` loop. Sandbox events, task notifications and the shutdown signal wait until all teardowns return. This contradicts the doc comment on `Scheduler::run`. It matters when many runs time out at once and the provider's delete is slow (Kubernetes API under load).

**Fix:** End the run in the database inline, run the teardown in the scheduler's existing provisioning `JoinSet` (bounded by a timeout), the same way provisioning was moved off the loop.
