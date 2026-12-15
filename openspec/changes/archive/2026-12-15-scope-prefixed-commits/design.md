# Design

## Context

- Commit style is written down only in skill `complete-change` (Conventional Commits). Nothing checks it.
- History is linear (no merge commits); pull requests keep their commits.
- Dark Factory runs the harness's `git` with `core.hooksPath=/opt/factory/hooks-empty` (`docs/tech-debt/accepted.md`, ADR-0009): lefthook hooks do not run for agents inside Dark Factory. Project-configured commit hooks (`/run/factory/git-hooks`, `design/agent-run.md` §7.1) are not implemented. Agents working through Claude Code do run the repository's `.claude/settings.json` hooks (`.claude/hooks/no_shell_edits.py`).
- `ci.yaml` ignores pull requests that change only `product/**`, `design/**` or `openspec/**`.
- The release workflow already reads the harness digests with `bazel cquery --output=files //deploy/images/<harness>:digest`. `deploy/BUILD.bazel` has `:control_plane_digest`, `:runtime_digest`, `:test_project_digest` and `:plugin_<name>_digest` (`deploy/plugin_image.bzl`) for every plugin. `claude-project` is pushed by `docker/build-push-action`, whose `digest` output holds the pushed digest.
- `git-cliff` 2.14.2 is pinned (`multitool.lock.json`, `bazel_env`).

## Goals / Non-Goals

**Goals:**
- One documented commit format that release notes can be built from.
- The same check in the commit hook, in CI and for agents.
- Release notes that name every published artifact by tag and digest and put breaking changes first.

**Non-Goals:**
- Enforcing the format in Dark Factory's git proxy (`push-check` plugin) or implementing Dark Factory's configurable commit hooks: product work, see proposal "Out of Scope".
- Changelog file in the repository: the notes live only in the GitHub Release.

## Decisions

### D1 Subject: scope prefix, fixed list of components

`<scope>[, <scope>]: <summary>`, at most 3 scopes, at most 72 characters. Scopes are a fixed list of components named for what a non-developer recognizes (the deployed parts and the shipped plugins), not crate names (board decision). The list and the mapping of every `crates/*` and `plugins/*` directory to one scope live in one table in xtask:

| Scope | Covers |
|---|---|
| `web` | `crates/df-web` |
| `control-plane` | `crates/dark-factory`, `df-core`, `df-db`, `df-orchestrator`, `df-proto`, `df-telemetry`, `df-tls`, `df-artifact-types` |
| `runtime` | `crates/factory-agent`, `df-harness`, `df-agent-channel`, `df-sandbox-contract` |
| `gateway` | `crates/df-gateway`, `df-gateway-control` |
| `minion` | `crates/df-minion` |
| `kubernetes` | `crates/df-k8s` |
| `plugins` | `crates/df-plugins`, `plugins/forge-common`, `plugins/test-probe`, `plugins/test-secret-store` |
| `forgejo`, `github`, `openbao` | `plugins/<name>` |
| `testing` | `crates/df-test-postgres`, `crates/fake-acp-agent` |
| `e2e` | `crates/df-e2e`, `deploy/e2e` |
| `helm`, `images`, `contract`, `openspec`, `adr`, `docs`, `agents`, `ci`, `build`, `tools`, `deps`, `xtask`, `release` | areas without a crate |

A unit test fails when a directory under `crates/` or `plugins/` has no scope, and another when `docs/commits.md` doesn't list every scope. A crate name used as scope fails with the scope that covers it (`df-web` → `web`). A `/` sub-scope is free text (`openspec/<change>`, `control-plane/scheduler`), checked only for its characters. Follows the scope-prefixed style of Linux, Git and Go (scopedcommits.com); the post sets no rules for bodies or breaking changes, so D2 and D3 are ours.

Alternative: crate names from the tree (rejected by the board: confusing for non-developers); free scopes (rejected: no drift check).

### D2 Type as a git trailer

Exactly one `Type:` trailer in the last paragraph, parsed like `git interpret-trailers --parse` does (a trailer block is the last paragraph; every line is `Key: value` or an indented continuation). Values keep the Conventional Commit words (agents and people know them) plus `security` and `deps`. A trailer keeps the subject short and is readable by git itself (`git log --format='%(trailers:key=Type,valueonly)'`).

Alternative: optional type with an "internal" default (rejected by the board: missing types would silently drop changes from the notes).

### D3 Breaking as a git trailer

`Breaking: <text>`, repeatable, continuation lines indented. No marker in the subject: one place to look, and the text is what the notes print. `BREAKING CHANGE:` is not accepted in new commits.

### D4 One checker in xtask

`cargo xtask check-commit-msg <file>` checks one message (hook mode, accepts `fixup!`/`squash!`/`amend!` and `wip(<change>)`, the commits of the OpenSpec workflow, which `complete-change` squashes); `cargo xtask check-commit-msg --range <base>..<head>` checks every non-merge commit in the range (CI mode, rejects `fixup!`/`squash!`/`wip(`); `--head` checks the message of `HEAD` in hook mode (agent hook). Both modes accept `Revert "…"` without a trailer. The hook mode passes while a merge is in progress (`MERGE_HEAD`, git runs `commit-msg` for merges) and `--head` passes for a merge commit; the file mode cuts the message at git's scissors line (`git commit -v`) and drops `#` lines. `Type:` must be written `Type: <type>` (one space), the form the `cliff.toml` parsers match, and `cliff.toml` reads it only in the last paragraph; a unit test (`cliff_rules.rs`) feeds the same samples to the checker and to the rules of `cliff.toml`. Subjects with the scope `deps` are exempt from the 72 character limit (Renovate, bot commits are not reworded). The rules are pure functions over the message text and the scope list, unit tested like the other xtask checks; the range mode reads messages with `git log --format=%H%x00%B%x00`. Errors list every broken rule and, in range mode, the short hash and subject.

Alternative: a shell script with `git interpret-trailers` (rejected: the other repo checks are xtask, and Rust tests cover the rules better).

### D5 Where the check runs

- `lefthook.yml`: `commit-msg` hook `build/with_tools.sh cargo xtask check-commit-msg {1}` for contributors.
- New workflow `.github/workflows/commits.yaml` on `pull_request` without path filter: checkout with `fetch-depth: 0`, `cargo xtask check-commit-msg --range origin/${{ github.base_ref }}..HEAD` with the pull request head (`github.event.pull_request.head.sha`), not the merge commit. A separate workflow because `ci.yaml` skips planning-only pull requests.
- Agents in Dark Factory (lefthook does not run there): a Claude Code `PostToolUse` hook on `Bash`, a shell one-liner in `.claude/settings.json` (no Python: the sandbox image drops it), that, after a command containing `git commit`, runs `cargo xtask check-commit-msg --head` (message of `HEAD`, hook mode) and returns the errors to the agent (exit 2) so it amends the commit before it pushes. The commit already exists, so this is feedback, CI is the gate. If `cargo` is missing or fails for another reason than violations, the hook does not block. **Board decision:** keep the agent hook (alternatives were CI only, or Dark Factory's configurable commit hooks first); it is a stopgap until those exist.

### D6 Bot commits

- Renovate (`renovate.json`): `semanticCommits: "disabled"`, `commitMessagePrefix: "deps:"`, `commitBody: "Type: deps"` (unverified: exact rendering of prefix and body; a task checks it on the first Renovate pull request after the merge and the CI check catches a mismatch).
- `update-tools.yaml`: `git commit -m "tools: update pinned tools" -m "Type: deps"`, same pull request title.

### D7 Release notes with git-cliff

- `cliff.toml` at the repo root, `conventional_commits = false`, body template as a TOML literal string (`'''`, so `\n` reaches Tera unescaped).
- `commit_preprocessors` (in this order): unfold trailer continuation lines (`\n[ \t]+` → space); map legacy `type(scope)!?: summary` to `scope: summary` plus `Type: type`; map `BREAKING CHANGE: ` to `Breaking: `. The two legacy rules carry a comment to delete them after the first release with the new format.
- `commit_parsers` match `(?m)^Type: <type>$` on the message and set the group (ordered by an HTML comment prefix); `refactor`, `test`, `build`, `ci`, `chore` and unmatched commits are skipped.
- The template collects every `Breaking: ` line with the commit subject into `Breaking changes` first, then the groups; `Dependencies` inside `<details>`.
- Artifact table: the template reads `RELEASE_DIGEST_<NAME>` environment variables with `get_env(name=…, default="sha256:<unknown>")` and the version from the tag. Verified with a prototype against git-cliff 2.14.2: `get_env`, the body-based parsers, the preprocessors and `--unreleased --tag v<version>` produce the expected sections.
- Release workflow: `images` gets an output per first-party image digest (same `bazel build` + `bazel cquery --output=files` pattern as the harness step, same `BAZEL_ARGS`); `reference-images` adds the `claude-project` digest from the build-push step. `publish` checks out the released commit with tags (`fetch-depth: 0`), gets git-cliff through `build/with_tools.sh` (needs `bazel run //:bazel_env`, as job `chart` does), renders `git cliff --unreleased --tag v$VERSION --strip all -o notes.md` and runs `gh release create … --notes-file notes.md`.
- `just release-notes` renders the notes of the unreleased commits locally with placeholder digests.

### D8 Documentation

- `docs/commits.md`: format, scope list (and where it comes from), types with their release-note section, `Breaking:` examples, how to fix a refused commit (`git commit --amend`, `git rebase -i` with `reword`).
- `AGENTS.md`: one bullet under "General Rules" pointing to it, replacing nothing (there is no commit rule today).
- Skill `complete-change`: subject and body rules replaced by a pointer to `docs/commits.md`.
- `docs/releasing.md`: notes section, workflow table (`publish`), preview recipe.
- ADR-0073 records D1–D3.

## Risks / Trade-offs

- [The `PostToolUse` hook covers Claude Code only] → CI blocks the pull request for every harness; the hook only shortens the loop.
- [The first release notes mix old and new commits] → the legacy preprocessors; removed afterwards.
- [Pull requests opened before the merge fail the new CI check] → rebase and reword; few open pull requests, pre-MVP.
- [Renovate option rendering unverified] → CI check fails visibly; task to verify on the first Renovate pull request.
- [Digest steps add `bazel build`/`cquery` calls to the `images` job] → the images are already built in that job, the calls hit the cache.
