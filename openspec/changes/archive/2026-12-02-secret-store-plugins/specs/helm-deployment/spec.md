# Spec Delta

## MODIFIED Requirements

### Requirement: Plugin webhook secrets
`plugins.<name>.webhookSecret` SHALL accept `{existingSecret, key, ref}`, all optional. A set `ref` SHALL render as `webhookSecret.ref` without generation; else `existingSecret` as `k8s://<existingSecret>/<key>` read only (`key` default `secret`); else, with generation, `k8s://<fullname>-webhook-<name>/secret`, or `<generatedPrefix>/<fullname>-webhook-<name>` with `secretStore.generatedPrefix`. The chart SHALL NOT create or mount webhook Secrets.

#### Scenario: Secret reference
- **WHEN** `plugins.forgejo.webhookSecret` is `{existingSecret: forge-webhooks, key: forgejo}`
- **THEN** the instance config has `webhookSecret.ref: "k8s://forge-webhooks/forgejo"` and `generate: false`, and no webhook volume is rendered

#### Scenario: Default values
- **WHEN** the chart is rendered with default values and release name `dark-factory`
- **THEN** the instance config has `webhookSecret.ref: "k8s://dark-factory-webhook-forgejo/secret"` and `generate: true`, and the chart renders no Secret for it

#### Scenario: Explicit reference
- **WHEN** `plugins.forgejo.webhookSecret.ref` is `bao://secret/forge/webhooks#forgejo`
- **THEN** the instance config has that `webhookSecret.ref` and `generate: false`

#### Scenario: Generated in the default store
- **WHEN** `secretStore.generatedPrefix` is `bao://secret/dark-factory`, release name `dark-factory`, and `plugins.forgejo.webhookSecret` is empty
- **THEN** the instance config has `webhookSecret.ref: "bao://secret/dark-factory/dark-factory-webhook-forgejo"` and `generate: true`

#### Scenario: Existing Kubernetes Secret with a plugin default store
- **WHEN** `secretStore.generatedPrefix` is set and `plugins.forgejo.webhookSecret.existingSecret` is `forge-webhooks`
- **THEN** the instance config has `webhookSecret.ref: "k8s://forge-webhooks/secret"` and `generate: false`

#### Scenario: Rendering is stable
- **WHEN** the chart is rendered twice with the same values
- **THEN** both renders are identical

## ADDED Requirements

### Requirement: Secret store plugin values
For each `secretStore.plugins.<name>` with an image, the chart SHALL mount it read-only at `/secret-stores/<name>` and render the entry with path `/secret-stores/<name>/plugin.wasm`, `scheme`, `settings`, `extraHosts`, limits and `settingsDir: /etc/dark-factory/secret-stores/<name>`. An entry without an image SHALL require `path`. `secretStore.cacheTtlSeconds` and a set `secretStore.generatedPrefix` SHALL be rendered.

#### Scenario: Default values
- **WHEN** the chart is rendered with default values
- **THEN** the instance config has `secretStore.cacheTtlSeconds: 30`, no `generatedPrefix`, no `secretStore.plugins` entry, and no secret store volume

#### Scenario: OpenBao plugin
- **WHEN** `secretStore.plugins.openbao` sets the OpenBao plugin image, `scheme: bao` and `settings: {base-url: https://bao.example.org, auth-method: kubernetes, role: dark-factory}`
- **THEN** the control plane mounts the image at `/secret-stores/openbao` and the instance config has these values with path `/secret-stores/openbao/plugin.wasm`

#### Scenario: Plugin baked into a custom image
- **WHEN** `secretStore.plugins.openbao` has no image and `path: /custom/openbao.wasm`
- **THEN** no secret store image volume is rendered and the instance config sets `secretStore.plugins.openbao.path` to `/custom/openbao.wasm`

#### Scenario: Entry without image, path or scheme
- **WHEN** `secretStore.plugins.openbao` has neither image nor path, or no `scheme`
- **THEN** rendering fails with a message naming `secretStore.plugins.openbao` and the missing key

### Requirement: Secret store values are consistent
The chart SHALL fail rendering when two `secretStore.plugins` entries share a scheme, when an entry uses scheme `k8s`, or when `secretStore.generatedPrefix` has a scheme no entry serves. Plugin names SHALL be lowercase DNS labels of at most 40 characters.

#### Scenario: Prefix without its plugin
- **WHEN** `secretStore.generatedPrefix` is `bao://secret/dark-factory` and no entry has scheme `bao`
- **THEN** rendering fails with a message naming `secretStore.generatedPrefix`

#### Scenario: Kubernetes scheme for a plugin
- **WHEN** `secretStore.plugins.openbao.scheme` is `k8s`
- **THEN** rendering fails with a message naming `secretStore.plugins.openbao` and `k8s`

#### Scenario: Scheme used twice
- **WHEN** entries `a` and `b` both have `scheme: bao`
- **THEN** rendering fails with a message naming `a`, `b` and `bao`

### Requirement: Secret store plugin login volume
For each `secretStore.plugins.<name>`, the chart SHALL mount read-only the keys of its `existingSecret`, when set, at `/etc/dark-factory/secret-stores/<name>` as `settingsDir`. With `serviceAccountToken.audience` set, it SHALL mount a token for that audience in a separate volume and render it as `settingFiles.jwt`, so a Secret key `jwt` cannot collide with it.

#### Scenario: Login Secret
- **WHEN** `secretStore.plugins.openbao.existingSecret` is `bao-login`
- **THEN** the control plane mounts the keys of Secret `bao-login` into `/etc/dark-factory/secret-stores/openbao`

#### Scenario: Kubernetes login
- **WHEN** `secretStore.plugins.openbao.serviceAccountToken.audience` is `openbao`
- **THEN** a projected service account token with audience `openbao` is mounted at `/var/run/secrets/dark-factory/secret-stores/openbao/jwt` and the instance config has `settingFiles: {jwt: /var/run/secrets/dark-factory/secret-stores/openbao/jwt}`

#### Scenario: Secret key and token with the same name
- **WHEN** `existingSecret` holds a key `jwt` and `serviceAccountToken.audience` is set
- **THEN** the two are mounted at different paths, and the rendered pod passes `kubeconform` validation
