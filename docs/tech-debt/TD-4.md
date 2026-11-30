+++
title = "Failed `run.json` save leaves segment accounting inconsistent"
severity = "low"
area = "factory-agent outbox"
paths = ["crates/factory-agent/src/outbox.rs"]
locations = []
issue = "#122"
origin = "code review of the iteration-1 agent runtime (2026-10-19). Review IDs: R65."
+++

`crates/factory-agent/src/outbox.rs` (`Outbox::acknowledge`)

`acknowledge` removes acked segments from `closed_segments` / `active_segment` before `save_run_state()?`. If the save fails, the segment files stay on disk but are no longer tracked, and `total_bytes` is not reduced. After a restart, `open` rescans the directory and the problem goes away.

**Fix:** Collect the segments to delete without changing the in-memory lists, save, then delete the files and update the lists.
