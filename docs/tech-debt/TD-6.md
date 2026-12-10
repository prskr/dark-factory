+++
title = "Timed-out tool calls are still re-sent after a reconnect"
severity = "low"
area = "factory-agent connection"
paths = ["crates/factory-agent/src/runtime_handler.rs", "crates/factory-agent/src/connection.rs"]
locations = []
issue = "#122"
origin = "code review of the iteration-1 agent runtime (2026-10-19). Review IDs: R67."
+++

`crates/factory-agent/src/runtime_handler.rs` (`handle_mcp_call_tool`, `TOOL_CALL_TIMEOUT`), `crates/factory-agent/src/connection.rs` (`CommandFilter.pending_tool_calls`)

When a tool call times out (30 min), the runner removes it from its own map, but `CommandFilter` keeps it and re-sends it on every reconnect. The control plane may run the tool again, although nothing waits for the result anymore. Credential requests had the same problem; there the filter now expires entries by age.

**Fix:** Expire tool-call entries in `CommandFilter` after `TOOL_CALL_TIMEOUT`, the same way credential requests are expired.
