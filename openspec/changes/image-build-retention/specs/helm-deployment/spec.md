## ADDED Requirements

### Requirement: Build retention value
The chart SHALL expose `imageBuild.retentionSeconds` (default 604800) and render it into the instance configuration. The values schema SHALL require an integer of at least 3600.

#### Scenario: Default retention
- **WHEN** the chart is rendered with `imageBuild.enabled: true` and no `retentionSeconds`
- **THEN** the instance configuration has `imageBuild.retentionSeconds: 604800`

#### Scenario: Too short retention
- **WHEN** the chart is rendered with `imageBuild.retentionSeconds: 60`
- **THEN** rendering fails naming `imageBuild.retentionSeconds`

## MODIFIED Requirements

### Requirement: Build RBAC
When `imageBuild.enabled` is true the chart SHALL grant the control plane in the build namespace: pods create, get, list, watch and delete; `pods/log` get; configmaps create, get and delete; events get, list and watch; secrets get, limited by `resourceNames` to `imageBuild.pushSecret`. It SHALL NOT grant access to other Secrets, `pods/exec` or `pods/attach` there.

#### Scenario: No Secret access
- **WHEN** `kubectl auth can-i get secrets --as=<control plane SA> -n <build ns>` is evaluated
- **THEN** the answer is `no`

#### Scenario: Push Secret readable
- **WHEN** `imageBuild.pushSecret` is `df-push` and `kubectl auth can-i get secrets/df-push --as=<control plane SA> -n <build ns>` is evaluated
- **THEN** the answer is `yes`, and `list secrets` and `get secrets/other` are `no`
