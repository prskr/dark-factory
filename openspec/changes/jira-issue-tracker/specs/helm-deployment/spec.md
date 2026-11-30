## ADDED Requirements

### Requirement: Plugin auth scheme values
The values schema SHALL accept `plugins.<name>.authScheme` values `token`, `bearer` and `basic`, and reject any other value. The chart SHALL write the value unchanged to the instance config.

#### Scenario: Jira user account
- **WHEN** `plugins.jira` is set with an image, `authScheme: basic` and `hosts: [{host: acme.atlassian.net, apiUrl: https://api.atlassian.com/ex/jira/<cloudId>}]`
- **THEN** rendering succeeds, the control plane pod mounts the Jira plugin image at `/plugins/jira`, and the instance config has `authScheme: basic` and that route under `plugins.jira`

#### Scenario: Unknown scheme
- **WHEN** `plugins.jira.authScheme` is `digest`
- **THEN** rendering fails schema validation

#### Scenario: Jira not in the default release
- **WHEN** the chart is rendered with default values
- **THEN** the instance config has no `jira` entry and no Jira plugin image is mounted
