## ADDED Requirements

### Requirement: Projected token for Entra federation
When a plugin entry has `authScheme: entra`, the chart SHALL mount a projected service-account token with audience `api://AzureADTokenExchange` (value `entra.tokenAudience`) and an expiry of one hour into the control plane pod only, read-only at `/var/run/secrets/dark-factory/entra/token`, and SHALL write that path to the instance config. The token SHALL not be mounted otherwise.

#### Scenario: Federated plugin entry
- **WHEN** `plugins.azure-devops.authScheme` is `entra`
- **THEN** the control plane pod has a projected volume with audience `api://AzureADTokenExchange`, mounted read-only at `/var/run/secrets/dark-factory/entra`, and the gateway and sandbox pods have none

#### Scenario: No federation
- **WHEN** no plugin entry has `authScheme: entra`
- **THEN** no projected token volume is rendered

### Requirement: Azure DevOps example values
The chart's default values SHALL not enable `plugins.azure-devops`, and SHALL contain a commented example with the plugin image `plugin-azure-devops`, `hosts: [{host: dev.azure.com}]`, `extraHosts: [vssps.dev.azure.com]`, `authScheme: entra`, the `entra` keys, a commented `authScheme: basic-token` alternative for a PAT, and `webhookSecret` with generation.

#### Scenario: Default release
- **WHEN** the chart is rendered with default values
- **THEN** the instance config has no `azure-devops` entry and no `plugin-azure-devops` volume is rendered

#### Scenario: Example enabled
- **WHEN** the commented example is uncommented with a tenant and client id
- **THEN** rendering succeeds, the instance config has the `azure-devops` entry with `authScheme: entra` and the image volume `plugin-azure-devops` is mounted at `/plugins/azure-devops`
