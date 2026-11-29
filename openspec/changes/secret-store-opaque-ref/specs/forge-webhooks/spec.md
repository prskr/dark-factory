# Spec Delta

## MODIFIED Requirements

### Requirement: Webhook secret source
At startup the control plane SHALL read the webhook secret of every loaded plugin that exports `webhooks` and has `webhookSecret` in the instance config from the secret store. `webhookSecret` holds the secret reference (`ref`) and whether the control plane may generate the value (`generate`). The old fields `name` and `key` SHALL fail parsing the instance config.

#### Scenario: Existing Secret
- **WHEN** `plugins.forgejo.webhookSecret.ref` is `k8s://forge-webhooks/forgejo` without generation, and that key holds `s3cr3t`
- **THEN** a request to `/webhooks/forgejo` signed with `s3cr3t` is accepted

#### Scenario: Plugin without webhook support needs no secret
- **WHEN** a loaded plugin exports no `webhooks` interface
- **THEN** the control plane reads and creates no webhook secret for it

#### Scenario: Old configuration form
- **WHEN** a hand-written instance config sets `plugins.forgejo.webhookSecret` to `{name: forge-webhooks, key: forgejo}`
- **THEN** the control plane fails to start with a configuration error naming the unknown field

#### Scenario: Invalid reference in the configuration
- **WHEN** `plugins.forgejo.webhookSecret.ref` is `k8s://forge webhooks/forgejo`
- **THEN** the control plane fails to start with a configuration error naming `webhookSecret`

### Requirement: Generated webhook secret
When generation is allowed and the referenced value does not exist, the control plane SHALL generate 32 random bytes, hex-encoded, and store them under the reference through create-if-absent. If another replica stored a value first, the control plane SHALL use that value. It SHALL never change an existing value.

#### Scenario: First start
- **WHEN** the control plane starts with generation allowed for `forgejo`, reference `k8s://df-webhook-forgejo/secret`, and Secret `df-webhook-forgejo` does not exist
- **THEN** Secret `df-webhook-forgejo` exists with key `secret` holding a 64-character hex value, labelled `app.kubernetes.io/managed-by: dark-factory` and `app.kubernetes.io/instance: <instanceName>`, and the control plane uses that value

#### Scenario: Restart keeps the secret
- **WHEN** the control plane restarts and `df-webhook-forgejo` exists
- **THEN** it uses the stored value and does not change the Secret

#### Scenario: Two replicas start together
- **WHEN** two replicas start, neither finds the Secret, and the second one's create fails because the Secret already exists
- **THEN** the second replica reads the Secret and both use the same value

#### Scenario: Generated Secret exists without the key
- **WHEN** generation is allowed and `df-webhook-forgejo` exists but has no key `secret`
- **THEN** startup fails naming `k8s://df-webhook-forgejo/secret`, and the Secret is not changed

### Requirement: Webhook secret failures stop startup
The control plane SHALL fail to start, naming the plugin setting and the secret reference, when a webhook secret cannot be read or created: a value that is missing while generation is not allowed, an empty value, a reference the secret store refuses, a denied request or any other secret store error.

#### Scenario: Existing Secret missing
- **WHEN** `plugins.forgejo.webhookSecret.ref` is `k8s://forge-webhooks/forgejo` without generation and Secret `forge-webhooks` does not exist
- **THEN** startup fails naming `plugins.forgejo.webhookSecret` and `k8s://forge-webhooks/forgejo`, and no Secret is created

#### Scenario: Create denied
- **WHEN** generation is allowed but the control plane may not create Secrets
- **THEN** startup fails naming `plugins.forgejo.webhookSecret` and the denied request

#### Scenario: Reference the store refuses
- **WHEN** `plugins.forgejo.webhookSecret.ref` is `bao://kv/forge#secret` and only the Kubernetes store is available
- **THEN** startup fails naming `plugins.forgejo.webhookSecret` and `bao://kv/forge#secret` as invalid for the secret store
