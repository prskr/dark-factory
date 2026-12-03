# secret-store Specification

## Purpose
Defines how Dark Factory names and keeps secret values independent of where they are stored: the secret reference grammar, the four secret store operations, and the built-in Kubernetes secret store.

## Requirements

### Requirement: Secret reference grammar
A secret reference SHALL be `<scheme>://<path>[#<field>]`, at most 1024 bytes. The scheme SHALL be 1 to 32 characters of `a-z`, `0-9` and `-`, starting with a letter. The path SHALL be one or more segments separated by `/`, each of one or more ASCII letters, digits, `-`, `.` or `_`, and neither `.` nor `..`. The optional field SHALL use the segment characters. Any other string SHALL be rejected.

#### Scenario: Valid references
- **WHEN** `k8s://claude/token` and `bao://kv/forge/github#token` are checked
- **THEN** both are accepted, with schemes `k8s` and `bao`

#### Scenario: Traversal segment
- **WHEN** `k8s://../token` is checked
- **THEN** it is rejected

#### Scenario: Encoded or spaced input
- **WHEN** `k8s://claude/to%6Ben`, `k8s://claude/ token` or `k8s://claude//token` is checked
- **THEN** each is rejected

#### Scenario: Upper-case scheme
- **WHEN** `K8S://claude/token` is checked
- **THEN** it is rejected and not converted to lower case

#### Scenario: Too long
- **WHEN** a reference of 1025 bytes is checked
- **THEN** it is rejected

### Requirement: Rejections never echo the input
A string rejected by the secret reference grammar SHALL produce an error that names the broken rule and SHALL NOT contain the rejected text. Errors of a secret store about a reference that passed the grammar SHALL name that reference.

#### Scenario: Control characters in a reference
- **WHEN** a reference containing a line break and `<script>` is rejected by the grammar
- **THEN** the error message contains neither the line break nor `<script>`

#### Scenario: Store error names a valid reference
- **WHEN** the Kubernetes store refuses `k8s://Claude/token`
- **THEN** the error message contains `k8s://Claude/token`

### Requirement: References are compared as written
Secret references SHALL be stored and compared exactly as written, without normalization. Two references SHALL name the same value only if their strings are equal.

#### Scenario: Stored as written
- **WHEN** credential reference `claude` is saved with `k8s://claude/token`
- **THEN** it reads back as exactly `k8s://claude/token`

### Requirement: Secret store operations
A secret store SHALL offer exactly four operations on a secret reference: read the value, create it with a given value if absent, replace an existing value, and delete it. A secret store SHALL NOT generate values; the control plane SHALL generate every random value it stores.

#### Scenario: Generated webhook secret
- **WHEN** the control plane generates a webhook secret
- **THEN** it creates the random value itself and passes it to the secret store's create-if-absent operation

### Requirement: Create if absent never overwrites
Create-if-absent SHALL store the given value only when the reference names nothing yet, and SHALL return the value that is stored afterwards. It SHALL never change an existing value. When another writer stored a value first, it SHALL return that value.

#### Scenario: Value exists
- **WHEN** create-if-absent is called for a reference that holds `old` with the value `new`
- **THEN** it returns `old` and the store still holds `old`

#### Scenario: Lost create race
- **WHEN** two replicas call create-if-absent for the same missing reference with different values
- **THEN** both get the same value, the one stored first

### Requirement: Replace needs an existing value
Replace SHALL change the value of an existing reference and SHALL fail as not found when the reference names nothing. A concurrent change of the same stored item SHALL make replace fail instead of overwriting it.

#### Scenario: Replace a missing value
- **WHEN** replace is called for a reference that names nothing
- **THEN** it fails as not found and nothing is created

#### Scenario: Replace a missing Kubernetes key
- **WHEN** replace is called for `k8s://grants/a` and Secret `grants` holds only key `b`
- **THEN** it fails as not found and `grants` still holds only `b`

### Requirement: Delete is idempotent
Delete SHALL remove the value a reference names. Deleting a value that does not exist SHALL succeed.

#### Scenario: Delete twice
- **WHEN** delete is called twice for `k8s://grant-1/token`
- **THEN** both calls succeed and a later read fails as not found

### Requirement: Kubernetes secret references
The built-in Kubernetes secret store SHALL serve the scheme `k8s` with exactly two segments, `k8s://<secret>/<key>`, and no field: `<secret>` a DNS-1123 subdomain of at most 253 characters, `<key>` at most 253 characters. It SHALL address the Secret in the instance namespace only. Other references SHALL fail as invalid for the store, naming the reference, before any Kubernetes API call.

#### Scenario: Reference in the instance namespace
- **WHEN** `k8s://claude/token` is read and the instance namespace is `dark-factory`
- **THEN** key `token` of Secret `claude` in namespace `dark-factory` is returned

#### Scenario: Third segment
- **WHEN** `k8s://other-ns/claude/token` is read
- **THEN** it fails as invalid for the store, and no Kubernetes API request is made

#### Scenario: Other scheme
- **WHEN** `bao://kv/forge#token` is read from the Kubernetes store
- **THEN** it fails as invalid for the store, naming `bao://kv/forge#token`

#### Scenario: Upper-case Secret name
- **WHEN** `k8s://Claude/token` is read
- **THEN** it fails as invalid for the store, and no Kubernetes API request is made

### Requirement: Kubernetes create keeps existing Secrets
The Kubernetes store's create-if-absent SHALL create a missing Secret with the one key, without an owner. It SHALL NOT change an existing Secret: an existing Secret without the key SHALL fail as not found. A create rejected because the Secret already exists SHALL read that Secret instead.

#### Scenario: Secret exists without the key
- **WHEN** create-if-absent is called for `k8s://df-webhook-forgejo/secret` and the Secret exists without key `secret`
- **THEN** it fails as not found and the Secret is unchanged

#### Scenario: Create conflict
- **WHEN** the create of `df-webhook-forgejo` is answered with `409 AlreadyExists`
- **THEN** the store reads the Secret and returns its value

### Requirement: Kubernetes labels of created Secrets
Every Secret the Kubernetes store creates SHALL carry exactly the labels `app.kubernetes.io/name: dark-factory`, `app.kubernetes.io/managed-by: dark-factory` and `app.kubernetes.io/instance: <instanceName>`. Callers SHALL NOT pass labels.

#### Scenario: Persona key Secret
- **WHEN** the control plane creates the signing key of a persona in instance `df`
- **THEN** the Secret has these three labels with instance `df`, and no `dark-factory.io/persona-key` label

### Requirement: Kubernetes delete removes one key
The Kubernetes store's delete SHALL remove only the referenced key and keep the Secret's other keys. When no key is left, it SHALL delete the Secret. A missing Secret or key SHALL succeed without change.

#### Scenario: Other keys stay
- **WHEN** `k8s://grants/a` is deleted and Secret `grants` holds keys `a` and `b`
- **THEN** `grants` holds only `b`

#### Scenario: Last key
- **WHEN** `k8s://grants/b` is deleted and `b` is the only key of `grants`
- **THEN** Secret `grants` is deleted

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
