# Spec Delta

## MODIFIED Requirements

### Requirement: Plugin webhook secrets
`plugins.<name>.webhookSecret` SHALL accept `{existingSecret, key}`, both optional. The chart SHALL render `plugins.<name>.webhookSecret.ref` in the instance config as the secret reference `k8s://<secret>/<key>` to a Secret in the release namespace: the existing Secret, read only, when `existingSecret` is set; otherwise `<fullname>-webhook-<name>` with generation allowed. `key` defaults to `secret`. The chart SHALL NOT create or mount webhook Secrets.

#### Scenario: Secret reference
- **WHEN** `plugins.forgejo.webhookSecret` is `{existingSecret: forge-webhooks, key: forgejo}`
- **THEN** the instance config has `webhookSecret.ref: "k8s://forge-webhooks/forgejo"` and `generate: false`, and no webhook volume is rendered

#### Scenario: Default values
- **WHEN** the chart is rendered with default values and release name `dark-factory`
- **THEN** the instance config has `webhookSecret.ref: "k8s://dark-factory-webhook-forgejo/secret"` and `generate: true`, and the chart renders no Secret for it

#### Scenario: Rendering is stable
- **WHEN** the chart is rendered twice with the same values
- **THEN** both renders are identical
