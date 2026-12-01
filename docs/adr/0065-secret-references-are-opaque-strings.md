# ADR-0065: Secret references are opaque strings

- **Status:** Accepted (amended by [ADR-0067](0067-secret-store-plugins-routed-by-scheme.md), proposed: stores routed by scheme, generated secrets in the default secret store)
- **Date:** 2026-11-29
- **Related:** [ADR-0020](0020-configuration-in-database.md), [ADR-0056](0056-control-plane-generates-missing-instance-secrets.md), [ADR-0063](0063-generated-per-persona-signing-keys.md)

## Context

The `SecretStore` seam took a `SecretKeyRef { name, key }`: the name and key of a Kubernetes Secret. The database stored the two parts in `credential_refs.secret_name` and `secret_key`, the instance configuration as `webhookSecret.{name, key}`, and `get_or_create` took Kubernetes labels. Every other secret store (OpenBao, Azure Key Vault, an out-of-tree WASM plugin) addresses a value differently: mount, path and field; vault and secret name; something only the plugin knows. A struct with Kubernetes fields cannot carry these addresses, and a struct with a field for each store would grow with every new store.

## Decision

- **One string per secret value.** A secret reference is `<scheme>://<path>[#<field>]`, for example `k8s://claude/token` or `bao://kv/forge/github#token`. The scheme selects the secret store. Path and field mean something only to that store. The core checks only a strict, shared grammar.
- **The host generates values; stores only keep them.** The seam has four operations: `get`, `create_if_absent(ref, value)`, `replace` and `delete`. The control plane makes random values and keys itself. A store never generates a secret and gets no store-specific arguments such as labels: the Kubernetes store sets its own labels.
- **Kubernetes stays the built-in store.** `k8s://<secret>/<key>` always addresses the instance namespace. A reference cannot name another namespace.
- **Stored as given.** References are not normalized. Two references are the same only if the strings are equal.

## Consequences

- A new secret store adds a scheme and an implementation of the seam. Database, configuration and UI stay the same (change 2: stores as WASM plugins).
- Board members enter one reference instead of a Secret name and a key. The form checks the shared grammar only, so a reference that is valid in the grammar but wrong for its store (an upper-case Kubernetes Secret name) fails when it is used, not when it is saved.
- Purpose labels on generated Kubernetes Secrets (`app.kubernetes.io/component=webhook-secret`, `dark-factory.io/plugin`, `dark-factory.io/persona-key`) go away. Generated Secrets carry the instance labels only.
- Where Dark Factory puts secrets it generates without an operator-given reference (persona signing keys) is fixed to the built-in store for now.

## Alternatives considered

- **A tagged enum with one variant per store** (`K8s { name, key }`, `Bao { mount, path, field }`): every new store changes `df-core`, the database schema and the forms, and out-of-tree stores are impossible.
- **A store name column plus a JSON locator**: two places that must agree, and a JSON form field for board members.
- **Full URIs with percent-encoding and query strings**: more than any known store needs, and decoding gives two spellings of one reference, which breaks equality and makes path checks harder.
- **Let stores generate values (`get_or_create`)**: every store, including untrusted plugins, would need a good random generator, and the host could not choose the value format (OpenSSH key, data key).
