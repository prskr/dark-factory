# Spec Delta

## ADDED Requirements

### Requirement: OpenCode skill directories
An `opencode` run SHALL get OpenCode's own global skill directory (`.config/opencode/skills`) as `skills_dir`, the other global skill directories OpenCode reads (`.claude/skills`, `.agents/skills`) as `other_home_skill_dirs`, and every workspace directory it reads project skills from (`.opencode/skills`, `.claude/skills`, `.agents/skills`) as `repository_skill_dirs`. The paths are those observed with OpenCode 2.4.6 (spike 1.2 of `iter4-skills`).

#### Scenario: OpenCode lists the factory skills
- **WHEN** an `opencode` run starts with skills `dark-factory-basics` and `release-notes`
- **THEN** both are written below `/data/home/.config/opencode/skills` and OpenCode's skill tool lists both

#### Scenario: Claude-compatible repository skill
- **WHEN** an `opencode` run gets `release-notes` and the repository contains `.claude/skills/release-notes/SKILL.md`
- **THEN** a `skills.repository_skill_shadowed` notice (level `WARNING`) names `.claude/skills/release-notes`, and OpenCode loads the factory skill because the global `.config/opencode/skills` comes after a repository `.claude/skills` and `.agents/skills` in its order

#### Scenario: OpenCode-specific repository skill
- **WHEN** an `opencode` run gets `release-notes` and the repository contains `.opencode/skills/release-notes/SKILL.md`
- **THEN** a `skills.repository_skill_shadowed` notice (level `WARNING`) names `.opencode/skills/release-notes`, and OpenCode loads the repository skill because a repository `.opencode/skills` comes after the global directory in its order
