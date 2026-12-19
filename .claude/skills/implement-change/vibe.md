# Implementer on `vibe`

With `IMPLEMENTER` = `vibe`, the implementer is a headless `vibe` run instead of a `subagent_type: implementer` sub-agent. Everything else in the skill stays the same: the same instructions, the same report format, the same handling of the report.

## Spawn

1. Make a run directory outside the repository (the working tree must stay clean): `RUN=$(mktemp -d -t "vibe-<change>-XXXX")`.
2. Write `$RUN/prompt.md` with the Write tool (the shell-edit hook blocks a redirect to `$RUN/...`):
   - The first lines: "You are the implementer. Your instructions are the skill `implementer` (`.agents/skills/implementer/SKILL.md`). Read it, then the skills `openspec-apply-change` and `rust` in `.agents/skills/`. Your final message is the report in its 'Report format'."
   - Then the message the skill would send the sub-agent (change, store, section, `DESIGN`, `DOCKER_HOST`, docs instruction).
   - Then the block of "Rules the harness does not enforce" below.
3. Run it in the background (`run_in_background`) and wait for the completion notification:

   ```bash
   vibe --workdir "$PWD" --trust --auto-approve --prompt-file "$RUN/prompt.md" --output text --output-dir "$RUN/out" > "$RUN/report.txt" 2>&1
   ```

4. The report is the end of `$RUN/report.txt`. Take the session ID from `$RUN/out/export.json` and remember it with `RUN` (instead of an agent ID). A non-zero exit with no report: show the tail of `report.txt` and the stop reason from `export.json` to the user and stop.

## Send (replaces `SendMessage`)

Write the message (answer to `BLOCKED`, send-back, fix list) to `$RUN/msg-<n>.md` and resume the same session, again in the background:

```bash
vibe --workdir "$PWD" --trust --auto-approve --resume "<session id>" --prompt-file "$RUN/msg-<n>.md" --output text --output-dir "$RUN/out" > "$RUN/report-<n>.txt" 2>&1
```

If the session cannot be resumed, spawn a fresh run as above with the change name and the message, as the skill does for a sub-agent that is gone.

## Rules the harness does not enforce

The skill `implementer` leaves two rules to the harness. Claude Code's agent definition (`.claude/agents/implementer.md`) has a hook that blocks shell edits and runs long commands in the background with a completion notification; `vibe` has neither. Put this block into every prompt and message:

- Change files with your edit tool only: no `sed -i`, `perl -pi`, heredocs or redirects into repository files, also not for a temporary change. No hook stops you; the reviewers check it.
- Run long commands in the foreground; there is no background start.
- Tests: only the crates you touched, in one command (`cargo nextest run --all-features -p <a> -p <b>`), and the Bazel targets whose inputs changed. No `--workspace` run and no `bazel test //...` unless the task asks for it.
- Commit after each working piece, not at the end of the section.

## Size and disk

- One run per section of at most about 6 tasks. Split a larger section, and give image, Bazel or e2e work its own run. A run that reports "budget exhausted" with no limit set has run out of context: continue with a fresh run from its last commit.
- Before each run, check `df -h .`. Below 20 GB free, free it as in skill `rust`, "Disk full".

## Interrupted run

`vibe` writes `$RUN/out/export.json` on every exit, also when it is stopped (`stop_reason: interrupted`). Resume that `session_id` as in "Send", and name the uncommitted edits it left in the message.
