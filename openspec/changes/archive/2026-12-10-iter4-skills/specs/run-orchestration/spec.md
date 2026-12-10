# Spec Delta

## ADDED Requirements

### Requirement: Skills in Assign
`Assign.harness.acp` SHALL carry the skills of the run (see `skills`, "Skill assignment"), each with name, version and its files (the rendered `SKILL.md` and the supporting files), and the profile's skill directories. A reconnect SHALL get the skill versions of the run's first `Assign`. Without a skill directory in the profile, `skills_dir` SHALL be empty and the skills SHALL carry no files. Chat runs SHALL carry skills the same way.

#### Scenario: Claude Code run
- **WHEN** run 1 of `DF-3` by `claude-code` persona `linus` with skill `release-notes` version 4 connects
- **THEN** `Assign.harness.acp.skills_dir` is `.claude/skills`, `other_home_skill_dirs` is empty, `repository_skill_dirs` is `[".claude/skills"]`, and `skills` holds `dark-factory-basics` at the Dark Factory version and `release-notes` at version `4`

#### Scenario: Rendered SKILL.md
- **WHEN** `Assign` carries `release-notes`
- **THEN** the skill's file `SKILL.md` starts with frontmatter naming `release-notes` and its description

#### Scenario: Harness without a skill directory
- **WHEN** a run of a harness without a skill directory and a persona with skill `release-notes` version 4 connects
- **THEN** `Assign.harness.acp.skills_dir` is empty and `skills` lists `dark-factory-basics` and `release-notes` at version `4`, each without files

#### Scenario: Chat run
- **WHEN** a run of `DF-12-CHAT` by persona `linus` connects
- **THEN** `Assign.harness.acp.skills` holds the same skills as a task run of `linus` in `DF`

### Requirement: Teardown does not block the scheduler
A sandbox teardown SHALL NOT delay the scheduler's handling of sandbox events, notifications, other timeouts or shutdown. A teardown that has not finished after 60 s SHALL be abandoned and logged.

#### Scenario: Slow teardown
- **WHEN** run 1 of `DF-4` doesn't connect within the connect timeout and the provider's delete of its sandbox hangs, while the sandbox of run 1 of `DF-5` reports `Started`
- **THEN** run 1 of `DF-4` fails with `connect_timeout` at once, run 1 of `DF-5` becomes `connecting` without waiting for the delete, and the delete is abandoned with a log entry after 60 s
