# Commit messages

Every commit message follows one format. `cargo xtask check-commit-msg` checks it in the `commit-msg` hook (`lefthook.yml`), for agents in Claude Code (a `PostToolUse` hook in `.claude/settings.json` that runs `--head` after `git commit`) and in CI for every commit of a pull request (workflow `commits.yaml`). The release notes (`cliff.toml`, `docs/releasing.md`) are built from it. Why: ADR-0073.

```text
<scope>[, <scope>]: <summary>

Body: what changed and why, wrapped as you like.

Type: <type>
Breaking: <what breaks and what to do>
```

- **Subject:** one to three scopes separated by `, `, then `: ` and a summary. At most 72 characters (except for subjects with the scope `deps`, which Renovate writes), no period at the end, no type in front.
- **Last paragraph:** a git trailer block with exactly one `Type: <type>` trailer, written with one space after the colon (the release notes read that form only). Other trailers (`Co-Authored-By`, `Breaking`) may stand in the same block. A line that starts with whitespace continues the trailer above it.
- **Breaking changes:** one `Breaking:` trailer per change that breaks an existing installation, configuration, API or workflow. It says what breaks and what to do. The release notes list it first. `BREAKING CHANGE:`, `BREAKING-CHANGE:` and `BREAKING:` are not accepted.

## Scopes

A scope is a component that a non-developer recognizes, not a crate name. A sub-scope may follow after `/` (lowercase letters, digits, `-`, `.`, `_`, `/`), for example `openspec/read-only-subtasks` or `control-plane/scheduler`. Every directory under `crates/` and `plugins/` belongs to exactly one scope; a unit test of `tools/xtask` (`commit_scopes.rs`) fails for a new one without a scope, and for a scope missing from this table.

| Scope | Covers |
|---|---|
| `web` | `crates/df-web` |
| `control-plane` | `crates/dark-factory`, `df-core`, `df-db`, `df-orchestrator`, `df-proto`, `df-telemetry`, `df-tls`, `df-artifact-types` |
| `runtime` | `crates/factory-agent`, `df-harness`, `df-agent-channel`, `df-sandbox-contract` |
| `gateway` | `crates/df-gateway`, `df-gateway-control` |
| `webhook-receiver` | `crates/df-webhook-receiver`, `deploy/helm/webhook-receiver`, `deploy/compose/webhook-receiver` |
| `minion` | `crates/df-minion` |
| `kubernetes` | `crates/df-k8s` |
| `plugins` | `crates/df-plugins`, `plugins/forge-common`, `plugins/test-probe`, `plugins/test-secret-store` |
| `forgejo` | `plugins/forgejo` |
| `github` | `plugins/github` |
| `openbao` | `plugins/openbao` |
| `testing` | `crates/df-test-postgres`, `crates/fake-acp-agent` |
| `e2e` | `crates/df-e2e`, `deploy/e2e` |
| `helm` | `deploy/helm` |
| `images` | `deploy/images` |
| `contract` | `contract` |
| `openspec` | `openspec` |
| `adr` | `docs/adr` |
| `docs` | `docs`, `design`, `product` |
| `agents` | `.claude`, `.agents`, `AGENTS.md` |
| `ci` | `.github` |
| `build` | Bazel files, Cargo manifests, `Justfile`, `lefthook.yml` |
| `tools` | pinned tools (`multitool.lock.json`) |
| `deps` | dependency updates |
| `xtask` | `tools/xtask` |
| `release` | release workflow and release notes |

A commit that touches several components lists them (`control-plane, helm: ...`), at most three. The table is in `tools/xtask/src/commit_scopes.rs`.

## Types

| Type | Use for | Release notes |
|---|---|---|
| `feat` | new behavior | Features |
| `fix` | bug fix | Fixes |
| `security` | vulnerability fix or hardening | Security |
| `perf` | performance | Performance |
| `docs` | published or repository documentation | Documentation |
| `deps` | dependency or pinned tool update | Dependencies (collapsed) |
| `refactor`, `test`, `build`, `ci`, `chore` | internal work | not listed |

## Git-generated subjects

- `fixup!`, `squash!` and `amend!` subjects pass the commit hook, so `git commit --fixup` works while you work. CI rejects `fixup!` and `squash!` commits: run `git rebase -i --autosquash` before the pull request is merged.
- `wip(<change>): ...` subjects, the commits of the OpenSpec implementation workflow (skill `implement-change`), pass the commit hook as well. CI rejects them like `fixup!`: skill `complete-change` squashes them before the pull request is opened.
- `Revert "<subject>"` needs no `Type:` trailer.
- Merge commits are not checked (the history is linear): the commit hook passes while a merge is in progress.

## Examples

```text
control-plane, helm: health and readiness probes only on a private port

The probes no longer share the public listener.

Type: feat
Breaking: The probes moved to port 8081. Update custom probes and
  network policies.
Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
```

```text
openspec/read-only-subtasks: propose read-only subtasks

Type: docs
```

## Fix a refused commit

- Last commit: `git commit --amend`.
- An older commit: `git rebase -i <base>` with `reword`.
- Check a message file or a range by hand: `cargo xtask check-commit-msg <file>`, `cargo xtask check-commit-msg --range origin/main..HEAD`.
- Commits made in the GitHub web UI (`Update README.md`) fail the CI check: reword them with a rebase.

Renovate and the `update-tools` workflow create `deps: ...` and `tools: update pinned tools` commits with `Type: deps`.
