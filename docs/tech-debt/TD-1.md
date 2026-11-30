+++
title = "One fixed git timeout for clone and push"
severity = "medium"
area = "factory-agent git"
paths = ["crates/factory-agent/src/git.rs"]
locations = []
issue = "#122"
origin = "code review of the iteration-1 agent runtime (2026-10-19). Review IDs: R62."
+++

`crates/factory-agent/src/git.rs` (`GIT_TIMEOUT`, `Git::run_cmd_in`)

Every git command runs with `GIT_TIMEOUT` (5 min) and is killed when it expires. For a large repository, the blobless clone or the blob fetch during `checkout -B` can take longer than that. Prepare would then fail on every run, and the limit cannot be changed.

**Fix:** Make the limit configurable (for example `DF_GIT_TIMEOUT`, documented in `crates/factory-agent/docs/configuration.md`), or give clone and fetch a longer limit than local commands. An inactivity timeout (no output for N minutes) would be more precise, but it needs more code.
