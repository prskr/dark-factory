# release-process Specification

## Purpose
Defines how Dark Factory versions its releases, how the next version is chosen, and what one release builds and publishes, so that every installation can be traced to one dated release of matching images and chart.

## Requirements

### Requirement: Calendar version scheme
A release version SHALL have the form `YYYY.M.N`: the four-digit year and the month without leading zero of the release date (UTC), and `N`, one more than the highest `N` already used in that month, starting at `0`. A version counts as used when a tag `v<version>` or a GitHub Release `v<version>` (draft or published) exists, so a deleted tag does not free its version. Versions SHALL carry no pre-release suffix. The Git tag of a release SHALL be `v<version>`.

#### Scenario: First release of a month
- **WHEN** a release runs on 2026-11-03 and no tag `v2026.11.*` exists
- **THEN** the release version is `2026.11.0` and its tag is `v2026.11.0`

#### Scenario: Further release in the same month
- **WHEN** a release runs in November 2026 and the tags `v2026.11.0` and `v2026.11.1` exist
- **THEN** the release version is `2026.11.2`

#### Scenario: New month
- **WHEN** a release runs on 2026-12-01 and the newest tag is `v2026.11.4`
- **THEN** the release version is `2026.12.0`

#### Scenario: Tag of a published release deleted
- **WHEN** the tag `v2026.11.2` was deleted but the GitHub Release `v2026.11.2` still exists, and `v2026.11.1` is the newest remaining tag
- **THEN** the next release in November 2026 is `2026.11.3`

#### Scenario: Ordering across the tenth release
- **WHEN** the tags `v2026.11.9` and `v2026.11.10` exist
- **THEN** the next release in November 2026 is `2026.11.11`

### Requirement: Manually started release
A release SHALL be started manually without inputs and SHALL compute its version itself. It SHALL build only the head of `main` and SHALL fail before building when started on another branch. Pushing a tag SHALL NOT start a release. Two releases SHALL NOT run at the same time.

#### Scenario: Started on a feature branch
- **WHEN** a release is started on branch `docs/initial-setup`
- **THEN** it fails without pushing anything

#### Scenario: Tag pushed by hand
- **WHEN** someone pushes a tag `v2026.11.5`
- **THEN** no release workflow runs

### Requirement: Release artifacts
A release SHALL push the control plane, runtime, plugin, test project and reference project images for `linux/amd64` and `linux/arm64`, each tagged with the release version (no `v` prefix), and the Helm chart to `oci://ghcr.io/prskr/dark-factory/charts/dark-factory` with chart `version` and `appVersion` equal to the release version. A release SHALL NOT push a `latest` tag.

#### Scenario: Install a release
- **WHEN** release `2026.11.0` has finished and the chart and image packages are public (a one-time step after the first release)
- **THEN** `helm install df oci://ghcr.io/prskr/dark-factory/charts/dark-factory --version 2026.11.0` renders the control plane image `ghcr.io/prskr/dark-factory/control-plane:2026.11.0` and the runtime image `ghcr.io/prskr/dark-factory/runtime:2026.11.0`

#### Scenario: No floating tag
- **WHEN** release `2026.11.1` has finished
- **THEN** no first-party image tag `latest` was written by it

### Requirement: Harness pinned per release
The chart of a release SHALL reference the harness image by the digest the release pushed, so that a later push of the same adapter-version tag does not change what an earlier release installs.

#### Scenario: Harness pinned per release
- **WHEN** release `2026.11.0` pushed `claude-harness:0.95.0` and a later build pushes a changed image under the same tag
- **THEN** chart `2026.11.0` still renders the harness image by the digest pushed by release `2026.11.0`

### Requirement: Tag after publishing
A release SHALL create its Git tag and a GitHub Release whose notes are rendered from the commits since the previous release tag (requirement `Release notes`) only after every image and the chart were pushed. A release that fails before that point SHALL leave no tag and no GitHub Release, and the next release SHALL reuse its version.

#### Scenario: Failed image push
- **WHEN** a release computing `2026.11.2` fails while pushing an image
- **THEN** no tag `v2026.11.2` exists and the next release again computes `2026.11.2`

#### Scenario: Successful release
- **WHEN** a release computing `2026.11.2` succeeds
- **THEN** the tag `v2026.11.2` points to the built commit and a GitHub Release `v2026.11.2` holds the notes rendered from the commits after the previous release tag up to that commit

### Requirement: Stamped version
Binaries built by a release SHALL report the release version. Binaries built without a version (plain `cargo` builds, dev deploys) or with an empty one SHALL report `dev`.

#### Scenario: Release binary
- **WHEN** `dark-factory` from release `2026.11.0` starts
- **THEN** it reports the version `2026.11.0`

#### Scenario: Plain cargo build
- **WHEN** `dark-factory` is built with `cargo build` without `DF_VERSION`
- **THEN** it reports the version `dev`

#### Scenario: Empty version
- **WHEN** `dark-factory` is built with `DF_VERSION` set to an empty string
- **THEN** it reports the version `dev`

### Requirement: Release artifacts in the notes
The notes of a release SHALL start with the `helm install` command of the release and a table of the Helm chart (`oci://` reference and version) and of every image the release pushed (control plane, runtime, each plugin, test project, reference project, each harness image), each as `<repository>:<tag>@<digest>` with the digest the release pushed.

#### Scenario: Image references
- **WHEN** release `2026.12.4` pushed `control-plane` with digest `sha256:ab12…`
- **THEN** its notes list `ghcr.io/prskr/dark-factory/control-plane:2026.12.4@sha256:ab12…` and the chart `oci://ghcr.io/prskr/dark-factory/charts/dark-factory` version `2026.12.4`

#### Scenario: Mistral Vibe harness image
- **WHEN** release `2027.1.0` pushed `mistral-vibe-harness:3.2.4` with digest `sha256:cd34…`
- **THEN** its notes list `ghcr.io/prskr/dark-factory/mistral-vibe-harness:3.2.4@sha256:cd34…`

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
