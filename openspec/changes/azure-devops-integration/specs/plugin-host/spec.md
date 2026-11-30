## ADDED Requirements

### Requirement: Entra scheme
For a plugin entry with `authScheme: entra`, the host SHALL set `Authorization: Bearer <token>` on every allowed request from the entry's Entra token (`entra-authentication`), whatever forge credential the project has, replacing any `Authorization` header set by the plugin. The plugin SHALL never receive the token.

#### Scenario: Entra scheme
- **WHEN** `plugins.azure-devops.authScheme` is `entra` and the cached token is `eyJ0…`
- **THEN** the upstream receives `Authorization: Bearer eyJ0…`

#### Scenario: Plugin sets its own header on an Entra route
- **WHEN** the Azure DevOps plugin sends `Authorization: Bearer fake`
- **THEN** the upstream receives the Entra token instead

#### Scenario: Project with a stale forge credential
- **WHEN** project `AZ` on an `entra` route still references a forge credential
- **THEN** plugin calls for `AZ` carry the Entra token and the forge credential is not read

### Requirement: Token as Basic password
For a plugin entry with `authScheme: basic-token`, the host SHALL set `Authorization: Basic <base64 of ":" + credential>` on every allowed request, from the project's forge credential, replacing any `Authorization` header set by the plugin. The plugin SHALL never receive the credential.

#### Scenario: Azure DevOps PAT
- **WHEN** `plugins.azure-devops.authScheme` is `basic-token` and project `AZ`'s forge credential is `tok`
- **THEN** the upstream receives `Authorization: Basic OnRvaw==`

#### Scenario: Git with the same credential
- **WHEN** a run of `AZ` pushes through the Git proxy
- **THEN** the proxy sends the bare token `tok` as the Basic password, as for other forges
