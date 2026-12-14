# Proposal

## Why

The GitHub Release notes are generated from pull request titles. They don't list the published images, plugins and chart, and they don't say what breaks on an upgrade. The commit subjects follow Conventional Commits loosely: of 864 commits 86 don't match, scopes drift (`web` and `df-web`), and the type in front of every subject is noise in `git log --oneline`. Nothing checks the format, and agents write most commits.

## What Changes

- **BREAKING** (contributors and agents): new commit message format. Subject `<scope>[, <scope>]: <summary>` (scope-prefixed, as in Linux, Git and Go), no type in the subject. The last paragraph holds git trailers: exactly one `Type: <type>` and zero or more `Breaking: <what breaks and what to do>`. Allowed scopes: a fixed list of components named for non-developers (`web`, `control-plane`, `runtime`, `gateway`, …), the shipped plugins and repository areas; every crate and plugin directory belongs to one scope; a sub-scope after `/` is free.
- New check `cargo xtask check-commit-msg`: a message file (lefthook `commit-msg` hook) or a revision range (CI). Git's own `fixup!`, `squash!`, `amend!` and `Revert "…"` subjects pass the hook; the range check rejects `fixup!` and `squash!`, so they never reach `main`.
- New workflow `.github/workflows/commits.yaml` runs the range check on every pull request, without the path filter of `ci.yaml`, so commits made in the web UI or by bots are checked too.
- Bot commits follow the format: Renovate (`semanticCommits` off, `deps:` subject, `Type: deps` body) and workflow `update-tools` (`tools: update pinned tools`, `Type: deps`).
- Release notes come from `git-cliff` (pinned in `multitool.lock.json` through `cargo xtask update-tools`, done) with `cliff.toml` at the repo root: install command, a table of the chart and every pushed image with tag and digest, then the sections Breaking changes, Features, Fixes, Security, Performance, Documentation and a collapsed Dependencies section. `refactor`, `test`, `build`, `ci` and `chore` are left out. The release workflow passes the image digests and replaces `--generate-notes` with `--notes-file`.
- A transition rule in `cliff.toml` maps old Conventional Commit subjects and `BREAKING CHANGE:` footers to the new fields; it is deleted after the first release with the new format (task in this change's follow-up).
- Docs: `docs/commits.md` (format, scopes, types, examples), one line in `AGENTS.md`, skill `complete-change` moves from Conventional Commits to the new format, `docs/releasing.md` describes the notes.
- ADR-0073 records the format decision.

## Capabilities

### New Capabilities

- `commit-messages`: the commit message format of the repository and its enforcement (hook, CI, bot commits).

### Modified Capabilities

- `release-process`: requirement `Tag after publishing` creates the GitHub Release with notes from `git-cliff` instead of generated notes; new requirements `Release artifacts in the notes` (tags and digests), `Release notes` (sections), `Old commit format in the notes` and `Release notes preview`.

## Impact

- `tools/xtask` (new subcommand, scope list), `lefthook.yml` (`commit-msg`), `cliff.toml` (new), `Justfile` (`release-notes` recipe).
- `.github/workflows/release.yaml` (digest outputs, notes), new `.github/workflows/commits.yaml`, `.github/workflows/update-tools.yaml`: protected paths, the push needs a human approval.
- `renovate.json`.
- `AGENTS.md`, `docs/commits.md`, `docs/releasing.md`, `.claude/skills/complete-change/SKILL.md`, `docs/adr/`.

## Out of Scope

- A Dark Factory `push-check` plugin that enforces the format in the git proxy for any project (design/agent-run.md): the hook and CI cover this repository.
- Rewriting existing history.
- Semantic versioning from types: versions stay calendar-based (`release-process`).
