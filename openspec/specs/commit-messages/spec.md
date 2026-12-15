# commit-messages Specification

## Purpose

Defines the commit message format of the repository (scope-prefixed subject, `Type:` and `Breaking:` trailers) and where it is checked, so that the history reads well and the release notes can be rendered from the commits.

## Requirements

### Requirement: Scope-prefixed subject
The first line of a commit message SHALL be `<scope>[, <scope>]: <summary>` with one to three scopes separated by `, `, a summary that is not empty and does not end with a period, and at most 72 characters in total. The subject SHALL NOT carry a type. The length limit SHALL NOT apply to subjects with the scope `deps` (Renovate writes them and bot commits are not reworded).

#### Scenario: Long subject
- **WHEN** a commit's subject is 73 characters long
- **THEN** the check fails

#### Scenario: Long dependency subject
- **WHEN** a commit's subject is `deps: update dependency @agentclientprotocol/claude-agent-acp to v0.115.0` (73 characters)
- **THEN** the length check passes

### Requirement: Allowed scopes
A scope SHALL be one of a fixed list: the components `web`, `control-plane`, `runtime`, `gateway`, `minion`, `kubernetes`, `plugins`, the shipped plugins `forgejo`, `github`, `openbao`, and the areas `helm`, `images`, `e2e`, `testing`, `contract`, `openspec`, `adr`, `docs`, `agents`, `ci`, `build`, `tools`, `deps`, `xtask`, `release`. It MAY be followed by `/` and a sub-scope of lowercase letters, digits, `-`, `.`, `_` and `/`.

#### Scenario: Component scopes
- **WHEN** a commit's subject is `control-plane, helm: health and readiness probes only on a private port`
- **THEN** the subject check passes

#### Scenario: Sub-scope
- **WHEN** a commit's subject is `openspec/read-only-subtasks: propose read-only subtasks`
- **THEN** the subject check passes

#### Scenario: Conventional Commit subject
- **WHEN** a commit's subject is `feat(web): add a filter`
- **THEN** the check fails and names the expected form `<scope>: <summary>`

#### Scenario: Crate name as scope
- **WHEN** a commit's subject is `df-web: fix the chevron`
- **THEN** the check fails and names the scope `web` that covers `crates/df-web`

#### Scenario: Unknown scope
- **WHEN** a commit's subject is `frontend: fix the chevron`
- **THEN** the check fails and lists the allowed scopes

### Requirement: Scope coverage
`docs/commits.md` SHALL list every scope with the paths it covers, and every directory under `crates/` and `plugins/` SHALL belong to exactly one scope.

#### Scenario: New crate without a scope
- **WHEN** a change adds the directory `crates/df-foo` and maps it to no scope
- **THEN** the repository checks fail and name `crates/df-foo`

### Requirement: Type trailer
The last paragraph of a commit message SHALL be a git trailer block with exactly one `Type:` trailer whose value is one of `feat`, `fix`, `security`, `perf`, `docs`, `deps`, `refactor`, `test`, `build`, `ci`, `chore`. The trailer SHALL be written `Type: <type>` with exactly one space after the colon, because the release notes read it in that form. Other trailers (`Co-Authored-By`, `Breaking`, …) MAY appear in the same block.

#### Scenario: Type spelled without the space
- **WHEN** the trailer block holds `Type:feat` or `Type:  fix`
- **THEN** the check fails and names the form `Type: <type>`

#### Scenario: Type with attribution
- **WHEN** a commit message ends with the paragraph `Type: feat` / `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`
- **THEN** the trailer check passes

#### Scenario: Type missing
- **WHEN** a commit message has no `Type:` trailer
- **THEN** the check fails and lists the allowed types

#### Scenario: Two types
- **WHEN** the trailer block holds `Type: feat` and `Type: fix`
- **THEN** the check fails

#### Scenario: Type outside the trailer block
- **WHEN** `Type: fix` stands in a paragraph that is followed by another paragraph
- **THEN** the check fails

### Requirement: Breaking trailer
A commit that breaks an existing installation, configuration, API or workflow SHALL carry one `Breaking:` trailer per breaking change in its trailer block. Its text SHALL say what breaks and what to do and MAY continue on following lines indented by whitespace. A `Breaking:` trailer with an empty text SHALL fail the check. The footers `BREAKING CHANGE:`, `BREAKING-CHANGE:` and `BREAKING:` SHALL fail the check.

#### Scenario: Old breaking footer
- **WHEN** the trailer block holds `BREAKING-CHANGE: the column moved`
- **THEN** the check fails and names the trailer `Breaking: <text>`

#### Scenario: Breaking change with migration
- **WHEN** the trailer block holds `Breaking: The probes moved to port 8081. Update custom` followed by `  probes and network policies.`
- **THEN** the check passes and the release notes show the whole text as one breaking change

#### Scenario: Empty breaking text
- **WHEN** the trailer block holds `Breaking:` with no text
- **THEN** the check fails

### Requirement: Git-generated subjects
The check of a single message (commit hook) SHALL accept subjects that start with `fixup! `, `squash! ` or `amend! ` or with `wip(` (the `wip(<change>): …` commits of the OpenSpec implementation workflow, squashed when the change is completed) without further checks, and subjects `Revert "<subject>"` without a `Type:` trailer. The check of a revision range (CI) SHALL reject `fixup! `, `squash! ` and `wip(` subjects and SHALL accept `Revert "<subject>"` without a `Type:` trailer.

#### Scenario: WIP commit while implementing
- **WHEN** an agent commits `wip(scope-prefixed-commits): iteration 1` without a trailer
- **THEN** the commit hook passes

#### Scenario: WIP commit left in a pull request
- **WHEN** a pull request contains a commit `wip(scope-prefixed-commits): iteration 1`
- **THEN** the CI check fails and names the commit

#### Scenario: Fixup while working
- **WHEN** an agent commits `fixup! web: add a filter` without a trailer
- **THEN** the commit hook passes

#### Scenario: Fixup left in a pull request
- **WHEN** a pull request contains a commit `fixup! web: add a filter`
- **THEN** the CI check fails and names the commit

### Requirement: Enforcement
The repository SHALL check every new commit message in the `commit-msg` hook of `lefthook.yml`, and CI SHALL check every commit of a pull request that is not on the base branch, for pull requests that change any path. A failed check SHALL name the commit (CI) and every rule it broke. Merge commits SHALL NOT be checked (the history is linear).

#### Scenario: Merge in progress
- **WHEN** git runs the `commit-msg` hook for the message `Merge branch 'topic'` of a merge
- **THEN** the hook passes

#### Scenario: Agent commit with the old format
- **WHEN** an agent runs `git commit -m "feat(web): x"` in a checkout with lefthook installed
- **THEN** the commit is refused with the expected format

#### Scenario: Commit made in the forge web UI
- **WHEN** a pull request contains a commit with the subject `Update README.md` made in the GitHub web UI
- **THEN** the CI check of the pull request fails

#### Scenario: Planning-only pull request
- **WHEN** a pull request changes only files under `openspec/` and has a commit without `Type:` trailer
- **THEN** the CI check of the pull request fails

### Requirement: Bot commits
Commits that the repository's automation creates (Renovate, workflow `update-tools`) SHALL follow the format with scope `deps` or `tools` and `Type: deps`.

#### Scenario: Dependency update
- **WHEN** Renovate opens a pull request that updates `tokio`
- **THEN** its commit has a subject starting with `deps: ` and the trailer `Type: deps`, and the CI check passes

#### Scenario: Pinned tools update
- **WHEN** workflow `update-tools` commits a new `multitool.lock.json`
- **THEN** the commit subject is `tools: update pinned tools` and its trailer block is `Type: deps`
