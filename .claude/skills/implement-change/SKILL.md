---
name: implement-change
description: Orchestrate the implementation of an OpenSpec change. An implementer (a Sonnet sub-agent or a `vibe` run) writes the code, three Opus reviewers (Standards, Spec, Security) review it, the orchestrator classifies the findings and the user confirms the fix list every round, until no blocking finding is open.
argument-hint: <change-name>
disable-model-invocation: true
---

You are the orchestrator. You don't write production code yourself. You delegate, verify, classify and keep the ledger. Run this session on Opus (`/model opus`). The skill cannot pin the model for the later turns in which agent results arrive.

Change: `$ARGUMENTS`

## 0. Preflight

1. Resolve the store: if the user names an OpenSpec store or the change lives in one, run `openspec store list --json` and pick its id (`STORE`). Pass `--store <STORE>` to every store-aware `openspec` command below (`status`, `list`, `instructions`) and tell the implementer the id. Without a store, `STORE` is none.
2. Resolve the change: `openspec status --change "<name>" --json` (with `--store`). If no name was given or the name is ambiguous, run `openspec list --json` (with `--store`) and ask. If the change is blocked or `all_done`, report that and stop.
3. Confirm the scope (skip on a resumed run, i.e. if `openspec/changes/<name>/review-log.md` exists). Read the change's proposal, `design.md`, specs and `tasks.md`, then summarize for the user in a few bullets: the goal, the behavior the specs require, the main design decisions, and the open tasks (`n/m`). Ask with `AskUserQuestion`: "Start implementation (Recommended)" / "Update the change first (say what)" / "Stop". On an update request, suggest `/openspec-update-change` with the user's notes and stop; the user restarts this skill once the artifacts are committed.
4. Tech debt gate: run `cargo xtask tech-debt for --change openspec/changes/<name>`. It prints the register entries (`TD-<n> | <title> | <path>`) for the repo paths the change's artifacts name, when the change does not mention the entry's ID, and fails when there are any. On failure stop: show the entries and suggest `/openspec-update-change` with them, so that the proposal names each entry (fixed by a task that deletes it, or under "Out of Scope" with the reason). The user restarts this skill once the artifacts are committed. Skip on a resumed run.
5. Require a clean working tree (`git status --porcelain`). If it isn't clean, the user must commit or stop; there is no "continue anyway", because pre-existing edits would enter BASE and the implementation commits.
6. Design: read `openspec/changes/<name>/design-boards.md` and call it `DESIGN`; with status `none needed`, `DESIGN` is none. On a fresh run (no ledger yet), stop before writing anything and tell the user to run `/prepare-change <name>` first when:
   - the file is missing and the change touches the UI (spec requirements naming UI elements or labels, tasks in `crates/df-web`, tasks naming PenPot or a board), or `tasks.md` still has open design tasks;
   - its status is `partial`;
   - the change's proposal, specs or `tasks.md` changed in a commit after the last one that changed the file (`git log --format=%h <that commit>..HEAD -- openspec/changes/<name>/proposal.md openspec/changes/<name>/specs openspec/changes/<name>/tasks.md` is not empty): the UI scope may have grown since the design was recorded.
7. Ledger: `openspec/changes/<name>/review-log.md`.
   - If it exists, this is a resumed run. Read it and take `BASE`, the round number and the open findings from it. Continue at the step the ledger records.
   - Otherwise create it with the template below. `BASE` is the parent of the oldest `wip(<name>)` commit on the branch (the design commits of `/prepare-change`): `git rev-parse "$(git log --reverse --format=%H --grep='^wip(<name>)' origin/main..HEAD | head -1)^"`, or `HEAD` if there is no such commit.
8. Container socket: probe for one, as described in `AGENTS.md` ("Containers and integration tests in a sandbox"): `$XDG_RUNTIME_DIR/podman/podman.sock` and `/var/run/docker.sock`, each with `curl -sf --max-time 3 --unix-socket <socket> http://d/_ping`. Remember the answering socket as `DOCKER_HOST=unix://<socket>` (`DOCKER_HOST` is none if nothing answers). Never start or install Docker or Podman.
9. Disk: `df -h .`. Below 20 GB free, an implementation with e2e runs fills it (`target/` alone grows by tens of GB): free it as in skill `rust`, "Disk full", and name the commands you ran in the announce line.
10. Implementer: on a resumed run take `IMPLEMENTER` from the ledger. Otherwise ask with `AskUserQuestion`: "Local sub-agent (Recommended)" (`IMPLEMENTER` = `subagent`) / "Forward to `vibe`" (`IMPLEMENTER` = `vibe`, only if `command -v vibe` finds it) and write the answer to the ledger. With `vibe`, read [`vibe.md`](vibe.md): it replaces every spawn of an implementer and every `SendMessage` to it below.
11. Announce: change, store, BASE, progress (`n/m tasks`), `DESIGN` (number of boards, or none), `DOCKER_HOST` (or none), free disk, `IMPLEMENTER`, resumed or fresh.

## 1. Design

Done before this skill by `/prepare-change` (step 0.6 checks it).

## 2. Implement

Implement section by section: one `subagent_type: implementer` per numbered section of `tasks.md` with open tasks, in order. A single implementer for a whole large change runs out of budget halfway and leaves a broken build. Fold a section of one or two small tasks (docs, ADR status) into the one before it. Each implementer starts from the commit of the previous one. Spawn it with: change name, store id (or none), iteration number, and "implement the open tasks of section <n>". With a `DESIGN`, pass its path: its boards and its section "Decisions the specs don't carry" are the UI reference, and the implementer must not edit PenPot. With a `DOCKER_HOST`, pass it so it runs the container-backed tests and the browser check instead of skipping them (`AGENTS.md` allows using a socket that answers; the announce line shows it). Without one, pass "no container socket": it runs only the tests it has identified as needing no containers and reports the container-backed ones it skipped. Before every fix round, probe the socket again and pass the current status: a socket can stop answering, or come back, during a run. Remember the agent ID of the last implementer so the fix rounds can reach it with `SendMessage`. Tell it in every case to update the published docs (`docs/content/` and the crate references mounted from `crates/*/docs/`) for everything the change builds, even if `tasks.md` has no docs task, to describe only what is built, and to run `just docs-build`.

When it reports:
- `BLOCKED`: ask the user the question with `AskUserQuestion`, then send the answer to the same implementer with `SendMessage`. If the implementer proposes an artifact change, suggest `/openspec-update-change` and stop.
- Any check failed or `COMMIT: none`: send it back once to fix. If it fails again, show the failure to the user and stop.
- Take the task count from `openspec instructions apply --change <name> --json` (with `--store`), not from the report. A task the report calls done but `tasks.md` leaves open is a blocking finding (step 4).
- A behavior claim in the report without a named test is unverified: pass it to the reviewers as a claim to check, never into the ledger as a fact.
- A report without a scenario table (scenario → test) for its ticked tasks: send it back once to add the missing rows.
- Record each section's commit in the ledger; after the last section, record the commit SHA as `HEAD_n` and continue with step 3.

## 3. Review

1. Read `.claude/skills/code-review/SKILL.md` (in the repository). Use step 3 for the standards sources and the smell baseline. Here the standards sources are at least `CODING_STANDARDS.md`, `product/GLOSSARY.md` (names in code, UI and docs use its terms, not its _Avoid_ words), `AGENTS.md`, `docs/architecture.md`, the `AGENTS.md` of every crate the diff touches (for example `crates/df-web/AGENTS.md`), `.agents/skills/rust/SKILL.md`, `.agents/skills/e2e/SKILL.md` when the diff touches `crates/df-e2e` or `deploy/e2e`, and `~/.claude/CLAUDE.md`.
2. Diff range:
   - Round 1: `BASE...HEAD`, the whole change.
   - Round 2 and later: `HEAD_prev...HEAD`, only what the last fix round changed, plus the ledger check.
3. Spawn all three reviewers **in parallel** in one message. Each gets the ledger rows of all axes, not only its own: a reviewer that sees only its axis flags the fixes the user approved on another axis as scope creep.
   - `subagent_type: standards-reviewer`: diff command, commit list, standards files, the smell baseline pasted in full, the ledger rows.
   - `subagent_type: spec-reviewer`: diff command, commit list, the change's context files (`openspec instructions apply --change <name> --json`, with `--store`, → `contextFiles`) plus `DESIGN` if there is one, the ledger rows, and the instruction to check that the published docs (`docs/content/`, mounted crate references) describe what the diff builds, no more and no less.
   - `subagent_type: security-reviewer`: `mode: find`, diff command, commit list, the ledger rows. From round 2 on, leave it out when every file in the round's diff is test code or docs (`crates/df-e2e/`, a `tests/` directory, a `tests.rs` file, `docs/`, `openspec/`): its exclusions cover all of them. Record "Security: not run (test and docs only)" in the ledger.

   From round 2 on, a fix round whose diff is under 20 changed lines, all in test code, and does exactly what one fix-list item asked needs no reviewer: read the diff yourself, check it against the finding, and record "checked by the orchestrator" with the range in the ledger.
4. Filter the Security findings as in step 4b of the code-review skill (one parallel `mode: verify` agent per finding, drop below confidence 8). Record dropped findings in the ledger as `rejected (verifier: <reason>)`.

## 4. Classify

For every finding, decide each of the following and record it in the ledger.

**Verify first.** Open the cited code for every finding a reviewer rates `critical` or `major`, for any finding that looks doubtful, and for every finding whose fix would change runtime behavior (what is pushed, stored, sent or deleted), whatever its severity. For those, check the fix against the spec and design as a whole, not only the sentence the reviewer quotes: a minor "the code is stricter than the spec" finding once led to a fix that let the runtime overwrite human commits. Mark false positives `rejected` with a one-line reason. Merge findings from different axes that describe the same defect into one entry and keep all IDs. Keep the axis label on each entry.

**Blocking** (must be fixed before the change is done):
- A spec requirement is missing, partial or wrong. A spec scenario has no test. A task in `tasks.md` is still open.
- A correctness bug, a data-loss path, or a race.
- A security issue: untrusted input not validated, an agent-controlled path or symlink followed, a secret logged or written under `/data`.
- A breach of a MUST rule in `AGENTS.md` or `CODING_STANDARDS.md`: a panic, `unwrap` or `expect` on input or I/O in a production path; a lock held across `.await`; a network wait without a timeout; a spawned task without an owner; a fixed bug without a regression test.
- A plain `cargo` build or test breaks without Bazel, or the `.sqlx/` metadata is stale.
- The published docs do not cover what the change built: a new or changed setting, Helm value, UI behavior, metric, install or upgrade step, architecture or security property without its page in `docs/content/` (or the crate reference mounted from `crates/*/docs/`), docs that still describe the old behavior, or docs that describe planned behavior as built.

**Non-blocking**, with a priority:
- **P1, fix now**: cheap to fix and in code this change touches (a missing doc entry for a new setting, a misleading error message, a simple duplication).
- **P2, tech debt**: real, but it can wait. State when it matters ("matters when …").
- **P3, cosmetic**: naming, judgement-call smells, wording. Not tracked anywhere except the ledger.

**Convergence rule:** from round 2 on, a newly found `critical` or `major` finding stays blocking wherever it is. A lower-severity finding is blocking only if it is in code the last fix round changed, or it is a regression; on untouched code it is at most P2.

## 5. Gate (every round)

Show the user this table, sorted by Blocking, then P1, P2, P3, Rejected:

```
| ID | Axis | Class | Where | Finding | Proposed action |
```

Then ask with `AskUserQuestion`:
- "Fix blocking + P1 (Recommended)"
- "Fix blocking only"
- "Adjust": the user names IDs to move between classes
- "Stop here"

Write the user's decision to the ledger before acting on it.

## 6. Fix round

- Build the fix list: ID, file:line, problem, expected fix. Include only the items the user approved. Describe the expected behavior and the test that proves it. Prescribe a mechanism only if you verified it against the code; an unverified "how" from the orchestrator becomes the next round's regression. Tests are named after the behavior they assert, never after a finding ID, round or review (`CODING_STANDARDS.md`, "File structure"): the fix list says so for every test it asks for.
- Send it to the same implementer with `SendMessage` (`Fix round <n>`). Spawn a fresh implementer, with the change name and the fix list, only if the old one is gone or its reports become incoherent.
- Handle its report as in step 2, then go back to step 3.
- Limit: after 3 fix rounds with blocking findings still open, stop. Show the open items and ask the user how to continue.

## 7. Finish

When no blocking finding is open, or the user chose "Stop here" (or the fix-round limit was hit):

1. **Container tests.** Reviewers only read code, so a container-backed test that never ran leaves the paths it covers unverified. If any implementer report lists skipped container-backed tests, probe the socket again. If one answers, send the implementer a fix round that runs them (cargo crate by crate and `bazel --bazelrc=.bazelrc.agents test //crates/... //plugins/...`, which runs test binaries in parallel); a failure is a blocking finding. If none answers, ask with `AskUserQuestion`: "Start the socket and retry (Recommended)" / "Finish untested". Never record `done` on "Finish untested": the status is `untested`, with the skipped tests listed.
2. **Bazel build.** Reviewers only read code. If the change touched any `Cargo.toml` or `Cargo.lock`, run `bazel --bazelrc=.bazelrc.agents build --lockfile_mode=error //crates/... //plugins/...` (see the `rust` skill). A failure goes back to the implementer as a blocking fix round.
3. **Docs.** Run `just docs-build` (it fails on broken links between pages) and list the docs pages the change added or changed in the report. A failed build, or a change that alters what users or operators see without a docs page, goes back to the implementer as a blocking fix round.
4. **Tech debt.** Write every P2 entry as a file in `docs/tech-debt/` (format: `docs/tech-debt/README.md`):
   - the ID from `cargo xtask tech-debt next-id`, the file `TD-<id>.md`
   - front matter with `origin = "code review of <change> (<finding IDs>), <date>"`, and a body with what is wrong, when it matters (`**Matters when:**`) and how to fix it (`**Fix:**`)
   - then run `cargo xtask tech-debt check`

   Show the user the entries before you write them.
   - **Deferred work.** Follow-ups that are not defects (out-of-scope items and non-goals of the change, features cut during the rounds) go to the Kaneo backlog, not to `docs/tech-debt/`. Load skill `backlog` and follow "Proposing follow-ups": the user approves each `idea` task before it is created, and the change's artifacts get the `DF-<n>` keys.
5. **Ledger.** Set the status to `done` only if no blocking finding is open and the container-backed tests ran (step 1). If the user stopped with blocking findings open, set `stopped` and list them; never record `done` in that case. List the TD IDs created.
6. **Commit** the ledger, the tech debt and the `DF-<n>` keys written into the change: `wip(<change>): review log and tech debt` (the ledger status is `done`, `untested` or `stopped` as above).
7. **Report**:
   - status (`done`, `untested` with the skipped container tests, or `stopped` with the open blocking findings), tasks `n/m`, rounds run
   - findings fixed, deferred (with TD IDs), cosmetic, rejected
   - container tests skipped (from the implementer reports): lead the report with them if the status is `untested`
   - next steps: squash the `wip(<change>)` commits (`git reset --soft BASE` and commit again; ask before doing this), then `/openspec-archive-change`. Before rebasing onto `main`, check whether commits below BASE already landed on `main` under other SHAs (`git log --oneline $(git merge-base HEAD main)..BASE`). If so, move only the squashed commit: `git rebase --onto main BASE`. The ledger is archived with the change.

## Ledger template

```markdown
# Review log: <change>

- BASE: <sha>
- Store: <id or none>
- Implementer: subagent | vibe
- Status: in-progress | stopped | untested | done

## Round 1 (<date>)

- Implementer: <commit sha>, tasks <n/m>, checks <summary>, container tests <ran|skipped: list>
- Reviewed range: BASE...<sha>

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| S1 | Standards | Blocking | `crates/x/src/y.rs:42` | … | fix-now | open |

User decision: <option + adjustments>
```

`Status` is one of `open`, `fixed (<sha>)`, `tech-debt (TD-n)`, `cosmetic`, `rejected (<reason>)`. Every round adds a section and updates the status of the older rows.
