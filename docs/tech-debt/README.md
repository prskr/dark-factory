# Tech debt register

Known shortcomings that were deferred on purpose. Each entry says what is wrong, when it matters, and how to fix it. One file per entry, `TD-<n>.md`; the file name is the ID.

## Format

```markdown
+++
title = "Shutdown-while-disconnected test relies on a 100 ms sleep"
severity = "low"                      # low | medium | high
area = "factory-agent tests"
paths = ["crates/factory-agent/src/tests/connection.rs"]
locations = []                        # places that are not repo files, for example a PenPot board
issue = ""                            # "#122", or empty
origin = "code review of the iteration-1 agent runtime (R66), 2026-10-19"
+++

The test sleeps 100 ms so that the manager notices the dropped stream. …

**Matters when:** …

**Fix:** …
```

- `paths` holds repo-relative files or directories. A directory ends with `/` and matches every file below it. No globs, no braces.
- `locations` holds places that are not repo files. An entry needs at least one path or location.
- Symbols stay in the body, not in the front matter.
- `issue` is a GitHub issue (`"#122"`), not a pull request; leave it empty otherwise.
- `origin` names the review or run that found the entry, with the review IDs.
- The body needs a `**Fix:**` line. `**Matters when:**` is recommended.
- The ID in a file name has no leading zero (`TD-5.md`, not `TD-05.md`).

## Rules

- **Adding an entry:** take the ID from `cargo xtask tech-debt next-id`, which prints the number in `NEXT_ID` and advances it. IDs are never reused.
- **Fixing an entry:** add a test that fails without the fix, then delete the entry file in the same change. Git history keeps the old text.
- **Renaming a file that an entry names:** update the entry's `paths` in the same change. The check fails otherwise.
- **Accepted decisions** (reviewed and kept on purpose, not debt) go to [accepted.md](accepted.md).
- Two branches that add an entry at the same time take the same ID and conflict on `TD-<n>.md`. The later one renumbers.

## Commands

| Command | What it does |
|---|---|
| `cargo xtask tech-debt check` | Fails for a malformed register. Runs in pre-commit and CI. |
| `cargo xtask tech-debt list` | Prints ID, severity, area, title and issue of every entry. |
| `cargo xtask tech-debt for <path>...` | Prints the entries whose paths match the given files. |
| `cargo xtask tech-debt for --since <rev>` | The same for the files changed since `<rev>`. |
| `cargo xtask tech-debt for --change <dir>` | Fails and lists, in the error, the entries that match the repo paths an OpenSpec change names in backticks and whose ID the change does not mention. A top-level directory alone (`crates/`) is ignored. |
| `cargo xtask tech-debt next-id` | Prints the next free ID and advances `NEXT_ID`. |
