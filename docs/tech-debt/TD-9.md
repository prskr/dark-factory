+++
title = "Session teardown is awaited inline"
severity = "low"
area = "df-agent-channel session"
paths = ["crates/df-agent-channel/src/session.rs"]
locations = []
issue = "#121"
origin = "code review of `iter1-run-orchestration` (`df-agent-channel`, 2026-10-19)."
+++

`crates/df-agent-channel/src/session.rs` (`run_effects`, `RunReport` branch)

After a `RunReport` the session awaits `runs::teardown` before it reads the next message. A slow provider delays the remaining acks of the ended run. Impact is small because the session ends right after; tool calls spawned from the same batch still store their results.

**Fix:** Run the teardown in the session's task set, like the forge work after a `RunReport`.
