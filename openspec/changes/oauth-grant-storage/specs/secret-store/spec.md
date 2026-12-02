# Spec Delta

## MODIFIED Requirements

### Requirement: Generated secrets in the default store
Secrets the control plane generates without an operator-given reference SHALL go to the default secret store. Without `secretStore.generatedPrefix` it is the Kubernetes store: a persona's signing key stays at `k8s://df-persona-key-<id>/id_ed25519`, data key `<n>` is at `k8s://df-db-key-<n>/key`. With it, they SHALL be at `<generatedPrefix>/df-persona-key-<id>` and `<generatedPrefix>/df-db-key-<n>`; the prefix SHALL have no field and a scheme a plugin serves.

#### Scenario: Persona key in OpenBao
- **WHEN** `generatedPrefix` is `bao://secret/dark-factory` and persona `0193…` gets its signing key
- **THEN** the key is created through create-if-absent at `bao://secret/dark-factory/df-persona-key-0193…`

#### Scenario: Data key in OpenBao
- **WHEN** `generatedPrefix` is `bao://secret/dark-factory` and the first OAuth grant is stored with `dataKey.id` 1
- **THEN** the data key is created through create-if-absent at `bao://secret/dark-factory/df-db-key-1`

#### Scenario: Prefix for a scheme no plugin serves
- **WHEN** `generatedPrefix` is `azkv://vault/df` and no plugin serves `azkv`
- **THEN** `serve` exits at startup with an error naming `secretStore.generatedPrefix`

#### Scenario: Prefix with a field
- **WHEN** `generatedPrefix` is `bao://secret/df#value`
- **THEN** `serve` exits at startup with an error naming `secretStore.generatedPrefix`
