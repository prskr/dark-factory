## MODIFIED Requirements

### Requirement: Tag after publishing
A release SHALL create its Git tag and a GitHub Release whose notes are rendered from the commits since the previous release tag (requirement `Release notes`) only after every image and the chart were pushed. A release that fails before that point SHALL leave no tag and no GitHub Release, and the next release SHALL reuse its version.

#### Scenario: Failed image push
- **WHEN** a release computing `2026.11.2` fails while pushing an image
- **THEN** no tag `v2026.11.2` exists and the next release again computes `2026.11.2`

#### Scenario: Successful release
- **WHEN** a release computing `2026.11.2` succeeds
- **THEN** the tag `v2026.11.2` points to the built commit and a GitHub Release `v2026.11.2` holds the notes rendered from the commits after the previous release tag up to that commit

## ADDED Requirements

### Requirement: Release artifacts in the notes
The notes of a release SHALL start with the `helm install` command of the release and a table of the Helm chart (`oci://` reference and version) and of every image the release pushed (control plane, runtime, each plugin, test project, reference project, both harness images), each as `<repository>:<tag>@<digest>` with the digest the release pushed.

#### Scenario: Image references
- **WHEN** release `2026.12.4` pushed `control-plane` with digest `sha256:ab12…`
- **THEN** its notes list `ghcr.io/prskr/dark-factory/control-plane:2026.12.4@sha256:ab12…` and the chart `oci://ghcr.io/prskr/dark-factory/charts/dark-factory` version `2026.12.4`

### Requirement: Release notes
After the artifacts, the notes SHALL list, in this order and each only when not empty: `Breaking changes` (every `Breaking:` text with its commit's subject), `Features`, `Fixes`, `Security`, `Performance`, `Documentation` (by `Type:`) and a collapsed `Dependencies` section (`deps`), each commit with subject and short hash. Types `refactor`, `test`, `build`, `ci` and `chore` SHALL NOT be listed.

#### Scenario: Breaking change on top
- **WHEN** a commit since the previous release carries `Breaking: The probes moved to port 8081. Update custom probes.`
- **THEN** the notes list that text with the commit's subject under `Breaking changes`, before `Features`

#### Scenario: Internal commit
- **WHEN** a commit since the previous release carries `Type: refactor`
- **THEN** the notes do not list it

### Requirement: Old commit format in the notes
Commits in the Conventional Commit form `<type>(<scope>): <summary>` SHALL be listed as `<scope>: <summary>` with type `<type>`, and commits without scope (`<type>: <summary>`, for the types that are not scopes of the new format) as `<summary>`. A `!` after the type or scope SHALL count as a breaking change, and their `BREAKING CHANGE:`, `BREAKING-CHANGE:` and `BREAKING:` footers, with their unindented continuation lines up to the next blank line or trailer, SHALL be listed as `Breaking:` texts.

#### Scenario: Old commit format
- **WHEN** a commit since the previous release has the subject `feat(df-web): add a filter`
- **THEN** the notes list `df-web: add a filter` under `Features`

#### Scenario: Old commit without scope and with a breaking footer
- **WHEN** a commit since the previous release has the subject `feat: health probes only on a private port` and a paragraph `BREAKING: the gateway's health port default moves` followed by the unindented line `from 8080 to 8081.`
- **THEN** the notes list `health probes only on a private port` under `Features` and the whole footer text under `Breaking changes`

### Requirement: Release notes preview
A contributor SHALL be able to render the notes of the commits after the latest release tag locally, with a placeholder for each digest.

#### Scenario: Preview
- **WHEN** a contributor runs the local preview after commits since the latest release tag
- **THEN** the notes of those commits are printed, with a placeholder instead of each digest
