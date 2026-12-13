# Proposal

## Why

The control plane can't read files of a project's repository without a clone, and it has no Git library. Three planned features need single files or directory listings at a revision: the image builder (`.dark-factory/Containerfile` and its build context), the repository configuration file (ADR-0039, read from the base branch) and path completion in the composer. ADR-0059 decides these reads as a forge plugin capability.

## What Changes

- **Integrations WIT:** a new optional capability interface `contents`. A plugin without it doesn't export it, and features that need it report "not supported by this forge".
  - `revision` variant: `branch(name) | tag(name) | commit(sha)`.
  - `list(repo, revision, path)`: one directory level. Each entry has name, path, kind (`file`, `dir`, `symlink`, `submodule`), Git object ID and size, so a caller can detect changed content without downloading it. Returns the commit it read, at most 1,000 entries and `truncated`.
  - `get-file(repo, revision, path)`: `file(bytes) | symlink(target) | submodule`, with size, blob SHA and the commit it read. Files over 1 MiB fail with `too-large(size)`. A directory path fails with `invalid-input`.
  - **BREAKING:** the shared `error` variant gains `too-large(u64)`.
- **Host:** detects `contents`. `ForgeClient` gains `list_repo_dir` and `read_repo_file`, keyed by `&ProjectId`, so only the project's repository is reachable. The host enforces the 1 MiB cap on the returned bytes as well.
- **Forgejo plugin:** `contents` through the contents API (base64 content).
- **GitHub plugin:** `contents` through the contents API with the object media type; the raw media type only for a file below 1 MiB that GitHub sends without inline content.
- **Test probe plugin and fake forge client:** `contents` for tests.
- **Tech debt fixed:** TD-135 (the plugins' crate-wide wit-bindgen lint opt-out, task 6.1) and TD-113 (repeated plugin client helpers in the `df-plugins` webhook tests, task 6.2).

Out of scope:
- **Image builder:** the active change `openspec/changes/project-image-builds`.
- **Reading `.dark-factory/config.toml`:** backlog DF-32.
- **Composer path completion:** backlog DF-167.
- **Recursive listing or fuzzy path search:** backlog DF-91.
- **Agent tools and reads of other repositories:** backlog DF-97.
- **Other tech debt in the touched crates and plugins:** stays in the register; none of it is in code this change writes.
  - TD-34 (`df-core` config defaults vs. the chart), TD-93 (e2e review comment roles), TD-112 (Forgejo pull request event parsing): unrelated code.
  - TD-106, TD-130 (webhook helpers and issue cursor copied between the plugins): webhook and issue code, not touched.
  - TD-127 (GitHub `extraHosts` wildcard): `contents` calls only `api.github.com`, so no new host.
  - TD-138 (live forge tests not in CI): would cover `contents` too, but needs a CI and e2e job change.
- **Hidden-path filtering in the plugin or host:** rejected. Callers that show content to agents filter it themselves; humans see everything.
- **A `default-branch` revision:** rejected. The control plane always knows the project's base branch.
- **Paging through directories above 1,000 entries:** rejected. No consumer gets near it.
- **Reading from the gateway's mirrors:** rejected (ADR-0059).

## Capabilities

### New Capabilities
- `repository-contents`: listing a directory and reading a file of a project's repository at a revision, through the forge plugin, with its limits and errors.

### Modified Capabilities
- `plugin-host` ("Capability detection"): detects `contents`.
- `forgejo-integration`, `github-integration`: implement `contents`.

## Impact

- `contract/wit/integrations/integrations.wit`: `contents` interface, `too-large` error, new world export.
- `crates/df-core` (`seams.rs`, `testing.rs`): `ForgeClient` methods, domain types, fake.
- `crates/df-plugins`: detection, conversion, router, size check.
- `plugins/forgejo`, `plugins/github`, `plugins/forge-common`, `plugins/test-probe`.
- Every other `ForgeClient` implementation (`df-agent-channel` test `ObservingForge`).
- `crates/df-plugins/tests/webhooks.rs` (TD-113); `docs/tech-debt/` (TD-113 and TD-135 deleted).
- Docs: plugin reference (`contents` interface, required forge token scopes).
- ADR-0059.
