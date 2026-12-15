# ADR-0073: Scope-prefixed commits with type and breaking trailers

- **Status:** Accepted
- **Date:** 2026-12-14
- **Related:** ADR-0009

## Context

Commit subjects followed Conventional Commits (`type(scope): summary`) by habit, unchecked: 86 of 864 commits don't match and scopes drift (`web`, `df-web`). The type in front of every subject is noise when reading `git log --oneline`; the scope is what a reader looks for. Release notes were generated from pull request titles and didn't show breaking changes or the published artifacts. Agents write most commits.

## Decision

- The subject is `<scope>[, <scope>]: <summary>` (scope-prefixed, as in Linux, Git and Go). Scopes are a fixed list of components (`web`, `control-plane`, `runtime`, `gateway`, …), the shipped plugins and repository areas, named for what a non-developer recognizes rather than crate names; every crate and plugin directory belongs to one scope. A free sub-scope may follow `/`.
- The type moves into a required git trailer `Type: <type>` (`feat`, `fix`, `security`, `perf`, `docs`, `deps`, `refactor`, `test`, `build`, `ci`, `chore`).
- Breaking changes are `Breaking: <what breaks and what to do>` trailers, one per change, with no marker in the subject.
- `cargo xtask check-commit-msg` checks the format in the `commit-msg` hook, in CI for every pull request commit and for agents; `git-cliff` builds the release notes from the trailers.

## Consequences

- Subjects are shorter and sorted by area; release notes get sections and a breaking-changes list written for the person who upgrades.
- Every commit needs a trailer block, also small ones. Web UI commits fail CI until reworded.
- Existing tools that expect Conventional Commits (Renovate's semantic commits) are configured for the new format.
- The release notes need a transition rule for old commits until the first release in the new format.

## Alternatives considered

- **Keep Conventional Commits and enforce them:** keeps the type noise in the subject and the `type(scope)` drift.
- **Optional type, missing means internal:** a forgotten trailer would drop a feature from the release notes without notice.
- **`!` after the scope for breaking changes:** a second place to keep in sync with the `Breaking:` text, which is what the notes need.
