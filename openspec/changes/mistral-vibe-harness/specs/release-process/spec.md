## MODIFIED Requirements

### Requirement: Release artifacts in the notes
The notes of a release SHALL start with the `helm install` command of the release and a table of the Helm chart (`oci://` reference and version) and of every image the release pushed (control plane, runtime, each plugin, test project, reference project, each harness image), each as `<repository>:<tag>@<digest>` with the digest the release pushed.

#### Scenario: Image references
- **WHEN** release `2026.12.4` pushed `control-plane` with digest `sha256:ab12…`
- **THEN** its notes list `ghcr.io/prskr/dark-factory/control-plane:2026.12.4@sha256:ab12…` and the chart `oci://ghcr.io/prskr/dark-factory/charts/dark-factory` version `2026.12.4`

#### Scenario: Mistral Vibe harness image
- **WHEN** release `2027.1.0` pushed `mistral-vibe-harness:3.2.4` with digest `sha256:cd34…`
- **THEN** its notes list `ghcr.io/prskr/dark-factory/mistral-vibe-harness:3.2.4@sha256:cd34…`
