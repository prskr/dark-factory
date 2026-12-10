+++
title = "Diverged workspace pushes and reports on every turn"
severity = "low"
area = "factory-agent workspace"
paths = ["crates/factory-agent/src/runner.rs", "crates/factory-agent/src/workspace.rs"]
locations = []
issue = "#122"
origin = "code review of the iteration-1 agent runtime (2026-10-19). Review IDs: R64."
+++

`crates/factory-agent/src/runner.rs` (`record_initial_pushed_sha`), `crates/factory-agent/src/workspace.rs` (`push_after_turn`)

A diverged workspace starts with `last_pushed_sha = None`. `push_after_turn` then tries a non-force push after every turn and at finalize. Each attempt sends a `RejectedNonFastForward` PushReport. The remote is never changed, so the behavior is correct, but it adds noise.

**Fix:** Skip `push_after_turn` while `prepare_diverged` is set. The divergence is already reported once, by the `workspace.diverged` notice and `RunReport.workspace.diverged`.
