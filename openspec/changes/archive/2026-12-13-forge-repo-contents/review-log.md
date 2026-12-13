# Review log: forge-repo-contents

- BASE: 200d493616f31bb87169d14be57fbbe747051e43
- Store: none
- Status: done

## Round 1 (2026-12-12)

- Implementer: 09e51453, tasks 15/15, checks fmt/clippy/machete/check-crates/check-file-length/openspec validate/docs-build/wasm32-wasip2 builds/bazel build+8 test targets/cargo test --workspace all pass, container tests ran (/var/run/docker.sock)
- Reviewed range: 200d4936...09e51453
- Security: 0 findings; note on branch/tag names with `..` taken as X1.

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| P1+P2 | Spec | Blocking | `plugins/forge-common/src/contents.rs:78` | GitHub `encoding: none` (empty content) for a file ≤ 1 MiB decodes to empty bytes; no GitHub test at exactly 1 MiB | fix-now | fixed (9cc7158e) |
| P3 | Spec | Blocking | `crates/df-plugins/src/host.rs:439` | "Plugin with only contents" scenario untested | fix-now | fixed (9cc7158e) |
| P4 | Spec | Blocking | `crates/df-plugins/tests/contents.rs` | "Hidden path read" scenario untested | fix-now | fixed (9cc7158e) |
| S1 | Standards | P1 | `plugins/{forgejo,github}/src/api/contents.rs` | duplicated list/get-file shaping | fix-now | fixed (9cc7158e) |
| S2 | Standards | P1 | `plugins/test-probe/Cargo.toml:47`, `src/lib.rs:1531` | feature `ci` also gates `contents`; misleading name/comment | fix-now | fixed (9cc7158e) |
| S4 | Standards | P1 | `crates/df-plugins/src/forge.rs:403`, `contents.rs:88` | 1 MiB check written two ways | fix-now | fixed (9cc7158e) |
| X1 | Security | P1 | `plugins/forge-common` ref encoding | branch/tag names with `..` segments reach the forge URL path | fix-now | fixed (9cc7158e) |
| P6 | Spec | P1 | `crates/df-plugins/docs/configuration.md` | `.../tags/{name}` should be `.../commits/tags/{name}` | fix-now | fixed (9cc7158e) |
| P7 | Spec | P1 | `docs/content/integrations/forges/_index.md` | read scopes contradict "Connect a repository" permissions | fix-now | fixed (9cc7158e) |
| P8 | Spec | P1 | `openspec/changes/forge-repo-contents/proposal.md:15-16` | "raw endpoint/media type" contradicts D3 | fix-now | fixed (9cc7158e) |
| S3 | Standards | P1 | `plugins/test-probe/src/lib.rs:1587` | `const MIB` after its use | fix-now | fixed (9cc7158e) |
| P5 | Spec | Rejected | plugin tests | pinned read tested only in fake | — | rejected (plugin tests assert `ref=<resolved sha>`; sufficient) |
| P9 | Spec | Rejected | `tools/xtask` | xtask fix out of scope | — | rejected (separate non-wip commit fa497ea3, not part of the change) |

User decision: Fix blocking + P1

## Round 2 (2026-12-13)

- Implementer: 9cc7158e, tasks 15/15, checks fmt/clippy/machete/crate tests/wasm32-wasip2 probe variants/bazel build --lockfile_mode=error + 6 test targets/openspec validate/docs-build pass, container tests ran (df-agent-channel Postgres)
- Reviewed range: 09e51453...9cc7158e
- Note: MODULE.bazel.lock also changed the `cu_nr` bzlTransitiveDigest; recheck at finish (step 7.2)
- Security: 0 findings; X1 confirmed fixed. All round-1 fix-now rows confirmed fixed by the reviewers.

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| R2-P1 | Spec | Blocking | `plugins/github/src/api/contents.rs:67-78` | raw fallback returns the body without comparing its length to `item.size`, reports `size` as the body length | fix-now | fixed (c7a2b0ed) |
| R2-S1 | Standards | P1 | `plugins/github/src/api/contents.rs:67-72` | raw path repeats the 1 MiB check of `Item::body` | fix-now | fixed (c7a2b0ed) |
| R2-S2 | Standards | P1 | `plugins/test-probe/src/lib.rs:778-962` | same cfg predicates repeated 3-4 times for contents/CI items | fix-now | fixed (c7a2b0ed) |
| R2-S3 | Standards | P1 | `plugins/forge-common/src/contents.rs:378` | GitHub-only `lacks_inline_content` in the shared module | fix-now | fixed (c7a2b0ed) |

User decision: Fix blocking + P1

## Round 3 (2026-12-13)

- Implementer: c7a2b0ed, tasks 15/15, checks fmt/clippy/machete/crate tests/wasm32-wasip2 probe variants/bazel build --lockfile_mode=error (plugins, df-plugins) + 3 test targets/openspec validate pass, container tests ran. Note: R2-P1 test written after the implementation (not seen failing first).
- Reviewed range: 9cc7158e...c7a2b0ed
- Security: 0 findings. Standards: 0 findings. R2-P1, R2-S1, R2-S2, R2-S3 confirmed fixed (c7a2b0ed).
- Bazel: `bazel build --lockfile_mode=error //crates/... //plugins/...` ok at c7a2b0ed.

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| R3-P1 | Spec | P1 | `plugins/github/README.md:50` | README covers the length check only for decoded content, not raw bytes (size mismatch → internal, > 1 MiB → too-large) | fix-now | fixed (b6ff59af, docs-only, checked by the orchestrator) |

User decision: Fix blocking + P1

## Finish (2026-12-13)

- Container tests: all ran (DOCKER_HOST=unix:///var/run/docker.sock), none skipped.
- Bazel: `bazel build --lockfile_mode=error //crates/... //plugins/...` ok.
- Docs: `just docs-build` ok. Changed: `crates/df-plugins/docs/configuration.md`, `crates/df-plugins/README.md`, `docs/content/integrations/forges/_index.md`, `docs/content/integrations/forges/github-app.md`, `docs/development.md`, `docs/architecture.md`, `contract/README.md`, `plugins/{forgejo,github}/README.md`; TD-113 and TD-135 deleted.
- Tech debt created: none. Backlog follow-ups: none new.
