# Spec Delta

## ADDED Requirements

### Requirement: Secret stores routed by scheme
An instance SHALL use the built-in Kubernetes secret store for scheme `k8s` and, at the same time, every configured secret store plugin for its own scheme. Each operation SHALL go to the store of the reference's scheme. A scheme no store serves SHALL fail as invalid for the store without calling any store. The instance configuration, not the database, SHALL define the stores.

#### Scenario: Default stores
- **WHEN** the instance configuration has no `secretStore` section and `k8s://claude/token` is read
- **THEN** the built-in Kubernetes secret store answers

#### Scenario: Two stores at once
- **WHEN** a plugin serves scheme `bao` and a run needs `k8s://claude/token` and `bao://secret/forge#token`
- **THEN** the Kubernetes store answers the first and the plugin the second, and neither store receives the other's reference

#### Scenario: Scheme no store serves
- **WHEN** `azkv://vault/github-pat` is read and no store serves `azkv`
- **THEN** the read fails as invalid for the store, naming `azkv://vault/github-pat`, and no store is called

### Requirement: Unique store schemes
Each secret store plugin SHALL serve exactly one scheme. A plugin with the scheme `k8s`, or two plugins with the same scheme, SHALL stop startup with an error naming the plugins and the scheme.

#### Scenario: Scheme of the built-in store
- **WHEN** `secretStore.plugins.openbao.scheme` is `k8s`
- **THEN** `serve` exits at startup with an error naming `secretStore.plugins.openbao.scheme`

#### Scenario: Scheme used twice
- **WHEN** plugins `a` and `b` both have scheme `bao`
- **THEN** `serve` exits at startup with an error naming `a`, `b` and `bao`

### Requirement: Read cache
The control plane SHALL keep a successful read for `secretStore.cacheTtlSeconds` (default 30, from 0 to 300; 0 turns the cache off) for every secret store. Failed reads SHALL NOT be cached. A write or delete through any handle of a control plane replica SHALL drop that replica's entries with the same scheme and path, whatever the field, and a read that ran during the write SHALL NOT be cached. Each replica has its own cache.

#### Scenario: Second read within the lifetime
- **WHEN** `bao://secret/forge#token` is read twice within 30 s
- **THEN** the secret store is asked once

#### Scenario: Read after the lifetime
- **WHEN** a value is read at 0 s, changes in the store at 10 s, and is read again at 31 s with no read in between
- **THEN** the new value is returned

#### Scenario: Not found is not cached
- **WHEN** a read fails as not found and the value is then created in the store
- **THEN** the next read returns the value

#### Scenario: Own write
- **WHEN** a replica replaces `k8s://grants/a` and then reads it
- **THEN** it reads the new value from the store, not the cached one

#### Scenario: Same value under another spelling
- **WHEN** `bao://secret/x#value` is cached and the replica replaces `bao://secret/x`
- **THEN** the next read of `bao://secret/x#value` asks the store

#### Scenario: Read during a write
- **WHEN** a cache miss for `k8s://grants/a` reads the old value, a replace of it completes on the same replica, and only then the miss finishes
- **THEN** the old value is not cached, and the next read asks the store

#### Scenario: Cache off
- **WHEN** `secretStore.cacheTtlSeconds` is `0` and a reference is read twice
- **THEN** the secret store is asked twice

### Requirement: Signing keys bypass the read cache
Reads of secrets the control plane generates, such as persona signing keys, SHALL always ask the secret store, so that a replica never compares the database with a stale key.

#### Scenario: Rotation on another replica
- **WHEN** replica A rotates a persona's signing key and replica B reads that key within the cache lifetime
- **THEN** B gets the new key and does not write the old public key back to the database

### Requirement: Static reference check
Each secret store SHALL check a reference without contacting its backend: the Kubernetes store its scheme, name and key rules, a secret store plugin its scheme only; its own path rules apply at use time. A reference of a scheme no store serves SHALL fail the check.

#### Scenario: Kubernetes rules
- **WHEN** `k8s://Claude/token` is checked
- **THEN** the check fails as invalid for the store, and no Kubernetes API request is made

#### Scenario: Plugin store checks the scheme
- **WHEN** a plugin serves `bao` and `bao://anything/goes#x` and `azkv://vault/a` are checked
- **THEN** the first passes without a plugin call and the second fails as invalid for the store

### Requirement: Generated secrets in the default store
Secrets the control plane generates without an operator-given reference SHALL go to the default secret store. Without `secretStore.generatedPrefix` it is the Kubernetes store, and a persona's signing key stays at `k8s://df-persona-key-<id>/id_ed25519`. With it, the key SHALL be at `<generatedPrefix>/df-persona-key-<id>`; the prefix SHALL have no field and a scheme a plugin serves.

#### Scenario: Persona key in OpenBao
- **WHEN** `generatedPrefix` is `bao://secret/dark-factory` and persona `0193…` gets its signing key
- **THEN** the key is created through create-if-absent at `bao://secret/dark-factory/df-persona-key-0193…`

#### Scenario: Prefix for a scheme no plugin serves
- **WHEN** `generatedPrefix` is `azkv://vault/df` and no plugin serves `azkv`
- **THEN** `serve` exits at startup with an error naming `secretStore.generatedPrefix`

#### Scenario: Prefix with a field
- **WHEN** `generatedPrefix` is `bao://secret/df#value`
- **THEN** `serve` exits at startup with an error naming `secretStore.generatedPrefix`
