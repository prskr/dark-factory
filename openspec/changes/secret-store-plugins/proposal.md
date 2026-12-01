# Proposal: secret store plugins

## Why

Change `secret-store-opaque-ref` (DF-50) made the `SecretStore` seam neutral: an opaque secret reference and four operations. Operators still get only the built-in Kubernetes secret store. Each further store (OpenBao, Azure Key Vault, ...) would need a Dark Factory release and in-tree maintenance. This change lets such stores be written and maintained out of tree as WebAssembly components and used next to the Kubernetes store (change 2 of 6 of the secret storage plan; ADR-0067).

## What Changes

- New public WIT package `darkfactory:secret-store@0.1.0` in `contract/wit/secret-store/` with world `secret-store`: `get`, `create-if-absent`, `replace`, `delete` on an opaque reference string, and an `error` variant. No Kubernetes concept. The plugin never generates values (design D1).
- **Several secret stores at once, routed by scheme**: the built-in Kubernetes store always serves `k8s`, and each entry of `secretStore.plugins.<name>` serves its own `scheme` (for example `bao`). Each reference goes to the store of its scheme; a scheme no store serves is invalid. Schemes are unique. The instance configuration defines the stores, not the database (D2).
- **Default secret store** for secrets Dark Factory generates without an operator-given reference (persona signing keys; later the data key of change 3): the Kubernetes store with today's names, or, with `secretStore.generatedPrefix` (for example `bao://secret/dark-factory`), the plugin store of that scheme at `<generatedPrefix>/df-persona-key-<id>` (D8).
- A host adapter in `crates/df-plugins` (`PluginSecretStore`) implements `SecretStore` by calling the component: fresh instance per call, same limits and retries as forge plugins. A plugin that does not load stops startup; a backend that is down fails only its own references (D2, D3).
- Login: each plugin reads its own login settings through `wasi:config`. They come from files in its `settingsDir` (a mounted Kubernetes Secret, a projected service account token), read on every call. Trust rule, documented: whoever installs a secret store plugin trusts it with every secret stored through it and with its own login credential (D4).
- Network: only the authority of the plugin's `base-url` (plus `extraHosts`), like forge plugins; the host does not inject or strip headers (D5). HTTPS, except plain HTTP to a cluster-internal service name (`*.<ns>.svc…`): encrypting in-cluster traffic is left to the CNI or mesh (D2).
- Read cache in the host for every store, the Kubernetes store included: `get` results live `secretStore.cacheTtlSeconds` (default 30, `0` = off). Writes by the same replica drop the entry. Persona signing keys bypass the cache, enforced by type (D6).
- `SecretStore` gets a synchronous `check`, defined once for all stores: the router rejects unknown schemes, the Kubernetes store applies its full rules, a plugin store its scheme. The credential form gets a scheme choice when more than `k8s` is served (fixed `k8s://` otherwise, as today), with the default store preselected; its input is renamed `secret_ref_rest`; saving runs `check`; editing splits the stored reference by scheme. This replaces DF-50's "grammar only" rule (D7).
- Helm: new values `secretStore.cacheTtlSeconds`, `secretStore.generatedPrefix`, `secretStore.plugins.<name>.*` (image or path, scheme, settings, login Secret, projected service account token, limits) and `plugins.<name>.webhookSecret.ref`. A generated webhook secret goes to the default store (D9).
- Example plugin `plugins/openbao` (KV version 2; token and Kubernetes service account login) with its image, proving the contract (D10).
- Fixes tech debt before the third plugin image is added (D12). Tasks delete `docs/tech-debt/TD-77.md` and `docs/tech-debt/TD-39.md`.
  - **TD-77:** plugin images come from one `PLUGINS` list in `deploy/BUILD.bazel` and a `plugin_image` macro, so adding a plugin image is one list entry. `deploy/dev.sh` and `deploy/test_images.sh` take per-plugin arguments instead of fixed positions.
  - **TD-39:** the image test runs `wasm-tools validate` on every shipped component and checks its expected export. `wasm-tools` is added to the multitool.

## Capabilities

### New Capabilities

- `secret-store-plugin`: the `darkfactory:secret-store` contract, how the host loads and calls a secret store plugin (scheme, login settings, network, errors, retries), the trust rule, and the OpenBao example plugin.

### Modified Capabilities

- `secret-store` (created by `secret-store-opaque-ref`): routing by scheme over several stores, unique schemes, the read cache, the static reference check, and the default store for generated secrets.
- `credential-resolution`: values may be served from the read cache for up to its lifetime; an expired entry is never a fallback.
- `configuration-management`: the credential form's scheme choice and the check against the reference's store.
- `helm-deployment`: the chart configures secret store plugins and renders webhook secret references into the default store.

## Out of scope

- Turning the Kubernetes store off: rejected for now; an operator who does not want it uses no `k8s://` references.
- Moving values and credential references from one store to another in one step (a `dark-factory` command): backlog (proposed at archive). Moving them one by one works with this change.
- A plugin-defined static check of path and field (a `check-reference` WIT function): backlog (proposed at archive).
- A CA bundle for plugin hosts behind a private CA: backlog (proposed at archive). In-cluster stores can use plain HTTP to their service name instead (D2).
- Plain HTTP to cluster-internal hosts for forge plugins: backlog (proposed at archive).
- Plugin state across calls (reuse of a login token): backlog (proposed at archive).
- AppRole login for the OpenBao plugin: backlog (proposed at archive). Kubernetes service account login is the preferred way.
- An Azure Key Vault plugin: rejected for this repository; the contract allows it out of tree.
- OAuth grants, the data key and the first `delete` caller: change 3 of the secret storage plan, DF-52 (`oauth-grant-storage`).
- Tech debt on the paths this change names. `cargo xtask tech-debt for --change openspec/changes/secret-store-plugins` reports these entries besides TD-77 and TD-39 (its matching rules were applied by hand: the planning sandbox had no Rust toolchain). None is fixed here, and each stays for the reason given. TD-77 and TD-39 are fixed (What Changes).
  - TD-34 (`df-core` config defaults don't match the chart; `crates/df-core/src/config.rs`): the entry is about `runtime_image` and `issuer_name`. The new `secretStore` defaults (`cacheTtlSeconds` 30, `callTimeoutSeconds` 30, `memoryMib` 64) are the same in `df-core` and the chart, and the chart always renders them (task 8.1 "Default values"), so this change adds no new mismatch.
  - TD-115 (a failed webhook delivery is lost; `crates/dark-factory/src/forge.rs`): this change only moves webhook secret startup to `SecretStores::direct`; the delivery and reconcile path is untouched.
  - TD-137 (the e2e runner keeps its excluded tests by hand; `deploy/e2e/e2e-local.sh`): the change names the script only because its image loop keeps the `load_e2e_plugin_<name>` targets; the excluded-tests list is untouched.
  - TD-8 (provider teardown blocks the scheduler loop) and TD-26 (small duplicates; both `crates/df-orchestrator/src/scheduler.rs`): this change only changes the type of `OrchestratorContext.secrets` used by `sync_signing_key`; teardown and the stop helpers are untouched.
- Related entries outside the tool's hits, handled for the new code only: TD-135 (wit-bindgen lint opt-out on the whole plugin crate): the new crates `plugins/openbao` and `plugins/test-secret-store` put the `expect` on the bindings module from the start (tasks 2.1, 7.2).

## Impact

- **Code**: `contract/wit/secret-store/` (new), `df-plugins` (secret store host and adapter, policy without credential, loading for a second world), `df-core` (config `secretStore`, `SecretStore::check`, `SecretStoreRouter`, read cache, `SecretStores` and `GeneratedSecretStore`, generated references, `signing_key`), `df-k8s` (`check`), `dark-factory` (building the stores at startup), `df-web` (credential form; `AppState.secrets` becomes `SecretStores`), `df-db` (`persona_keys` takes `GeneratedSecretStore`), `df-orchestrator` and `df-agent-channel` (`OrchestratorContext.secrets` becomes `GeneratedSecretStore`), `df-gateway-control` (gets the cached store), `plugins/openbao` (new crate), `deploy/` (`plugin_image.bzl` and the `PLUGINS` list, `dev.sh`, `test_images.sh`, OpenBao plugin image, Helm values and templates), `tools/xtask` and `multitool.lock.json` (`wasm-tools`).
- **APIs**: new public WIT contract `darkfactory:secret-store@0.1.0`; `SecretStore` gains a synchronous `check`; new instance config section `secretStore`; Helm values `secretStore.*` and `plugins.<name>.webhookSecret.ref`. No protobuf change, no database change.
- **Operators**: nothing changes without `secretStore.plugins`, except that credential values are cached for 30 s (set `cacheTtlSeconds: 0` for the old behavior).
- **Domain model**: changes the glossary term **Secret store** (several per instance, one per scheme), adds **Secret store plugin** and **Default secret store** (`product/GLOSSARY.md`, "Secrets"). Adds ADR-0067 "Secret store plugins, routed by scheme", which amends ADR-0065 (generated secrets in the default store).
