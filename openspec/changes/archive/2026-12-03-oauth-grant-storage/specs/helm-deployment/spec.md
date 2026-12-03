# Spec Delta

## MODIFIED Requirements

### Requirement: Least-privilege RBAC
The chart SHALL grant exactly the permissions in `design/deployment.md` §3: the control plane's write access to sandbox resources only in the sandbox namespace; Secret `get`, `create`, `update` and `delete`, and Leases, in the instance namespace; Service/EndpointSlice read in cluster-target namespaces; no Kubernetes API access for gateway and sandboxes. `pods/exec`, `pods/attach` and namespace create/delete SHALL never be granted.

#### Scenario: No exec rights
- **WHEN** `kubectl auth can-i create pods/exec --as=<control plane SA> -n <sandbox ns>` is evaluated
- **THEN** the answer is `no`

#### Scenario: Gateway has no API token
- **WHEN** a gateway pod is inspected
- **THEN** `automountServiceAccountToken` is `false`

#### Scenario: Secret create for generated webhook secrets
- **WHEN** the chart is rendered with default values
- **THEN** the control plane's instance Role allows `create`, `update` and `delete` on `secrets`, and not `patch`, `list` or `watch`

#### Scenario: No Secret create when every secret is provided
- **WHEN** every plugin sets `webhookSecret.existingSecret`
- **THEN** the control plane's instance Role still allows `create`, `update` and `delete` on `secrets`, for persona signing keys and data keys

## ADDED Requirements

### Requirement: Data key values
The chart SHALL expose `dataKey.id` (integer at least 1, default 1), `dataKey.algorithm` (`xchacha20poly1305` or `aes-256-gcm`, default `xchacha20poly1305`) and `dataKey.discardUnreadable` (list of key IDs, default empty) and render them into the instance configuration section `dataKey`. The values schema SHALL reject other algorithms and key IDs below 1. The chart SHALL NOT create the data key Secret.

#### Scenario: Default values
- **WHEN** the chart is rendered with default values
- **THEN** the instance configuration has `dataKey: {id: 1, algorithm: xchacha20poly1305, discardUnreadable: []}` and no Secret `df-db-key-1` is rendered

#### Scenario: Rotation
- **WHEN** the chart is rendered with `dataKey.id: 2` and `dataKey.algorithm: aes-256-gcm`
- **THEN** the instance configuration has `dataKey.id: 2` and `dataKey.algorithm: aes-256-gcm`

#### Scenario: Unknown algorithm
- **WHEN** `dataKey.algorithm` is `aes-128-cbc`
- **THEN** rendering fails schema validation
