+++
title = "Behaviors without a test"
severity = "low"
area = "factory-agent tests"
paths = ["crates/factory-agent/src/tests/"]
locations = []
issue = ""
origin = "code review of the iteration-1 agent runtime (2026-10-19). Review IDs: R68."
+++

`crates/factory-agent/src/tests/`

These behaviors were verified by reading the code only:

- A failed WIP restore on a fresh clone fails prepare (`prepare_workspace`). Without this, finalize would delete the remote WIP branch.
- The agent's `core.hooksPath` is `/opt/factory/hooks-empty` (`main.rs`, `HARNESS_HOOKS_PATH`).
- The runtime socket keeps accepting after an accept error (`RuntimeSocketServer::spawn`).
- Timeouts on waiting for `Assign`, and on factory tool calls. (The limits of git commands are tested in `git_timeouts.rs`.)
- A diverged workspace starts with no pushed SHA (`run_session`).
- After a driver error, `last_pushed_sha` and the push reports of completed turns are kept (`run_session`).
- Directory creation errors at startup exit with a failure (`main.rs`).
- Socket connection handlers are owned by a `JoinSet` and dropped with the accept task.

**Fix:** Write these tests. The most valuable are the WIP restore, because it prevents data loss, and the timeouts and diverged start SHA. Those can be reached with `tokio::time::pause()` and the existing diverged-repo fixtures.
