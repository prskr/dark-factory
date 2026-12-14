# Tasks

## 1. git-cliff pin

- [x] 1.1 `git-cliff` in `TOOLS` of `cargo xtask update-tools`, pinned in `multitool.lock.json`, in `bazel_env` and `docs/development.md`; verified by test `git_cliff_asset_names` and the archive checksum

## 2. Commit message check

- [ ] 2.1 `tools/xtask`: scope table (design D1) with tests that every `crates/*` and `plugins/*` directory has a scope and `docs/commits.md` lists every scope; message rules (subject, scopes, crate name hint, trailer block, `Type:`, `Breaking:`, git-generated subjects in hook and range mode) as pure functions with unit tests for every scenario of spec `commit-messages`; `cargo test --manifest-path tools/xtask/Cargo.toml` passes
- [ ] 2.2 `cargo xtask check-commit-msg <file>` and `--range <a>..<b>` (non-merge commits, errors name hash and subject); test with a temporary repository; usage line updated
- [ ] 2.3 `lefthook.yml` `commit-msg` hook; verified by `lefthook run commit-msg` with a good and a bad message file
- [ ] 2.4 `.claude/hooks/check_commit_msg.py` `PostToolUse` hook on `Bash` and its entry in `.claude/settings.json` (only if the board keeps D5's agent hook); verified by piping a hook payload for `git commit` into it in a temporary repository
- [ ] 2.5 `.github/workflows/commits.yaml` (all paths, PR head, base ref range); verified by the check run on this change's pull request (protected path: push approval)

## 3. Bot commits

- [ ] 3.1 `renovate.json`: `semanticCommits`, `commitMessagePrefix`, `commitBody`; `renovate-config-validator` passes if available, else stated as unverified in the PR
- [ ] 3.2 `.github/workflows/update-tools.yaml` commit and PR title `tools: update pinned tools`, body `Type: deps`

## 4. Release notes

- [ ] 4.1 `cliff.toml` (preprocessors incl. legacy rules, parsers, template with artifact table, breaking section, collapsed dependencies); verified by rendering a temporary repository with old- and new-style commits and by `git cliff --unreleased --tag v2026.12.99` on this repository
- [ ] 4.2 `Justfile` recipe `release-notes`; runs locally with placeholder digests
- [ ] 4.3 `.github/workflows/release.yaml`: digest outputs in `images` and `reference-images`, `publish` renders the notes with git-cliff and uses `--notes-file`; `actionlint`-clean if available (protected path: push approval)

## 5. Documentation

- [ ] 5.1 `docs/commits.md` and the `AGENTS.md` pointer; `typos` and `editorconfig-checker` pass
- [ ] 5.2 Skill `complete-change` uses the new format
- [ ] 5.3 `docs/releasing.md` (notes, `publish` job, preview)
- [x] 5.4 ADR-0073 "Scope-prefixed commits with type and breaking trailers" and its index line in `docs/adr/README.md` (status to Accepted when the change is implemented)
- [ ] 5.5 `openspec validate scope-prefixed-commits --strict` passes

## Workflow follow-up

- After the first release with the new format: delete the two legacy preprocessors in `cliff.toml` (backlog task).
- Check the first Renovate pull request after the merge against spec `commit-messages`, "Bot commits".
- Archive the change and open the tracking issue (`.github/ISSUE_TEMPLATE/openspec.md`).
