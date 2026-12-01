# ADR-0067: Secret store plugins, routed by scheme

- **Status:** Proposed (change `secret-store-plugins`)
- **Date:** 2026-12-01
- **Related:** [ADR-0002](0002-wasi-plugins-wasmtime-component-model.md), [ADR-0028](0028-integrations-wit-capability-interfaces.md), [ADR-0056](0056-control-plane-generates-missing-instance-secrets.md), [ADR-0065](0065-secret-references-are-opaque-strings.md)

## Context

ADR-0065 made secret references opaque strings with a scheme, so that other secret stores (OpenBao, Azure Key Vault) can serve them. Operators want such stores without a Dark Factory release for each one. Forge plugins already run as WebAssembly components in the control plane (ADR-0002, ADR-0028), with the rule that a plugin never sees a credential: the host injects it. A secret store cannot follow that rule: it must log in to its backend, and every backend logs in differently (Vault token, AppRole, Kubernetes or Azure workload identity).

## Decision

- **Secret stores as WebAssembly components.** A secret store plugin implements the public WIT package `darkfactory:secret-store` (world `secret-store`): `get`, `create-if-absent`, `replace`, `delete` on an opaque reference string, and an error variant. Nothing Kubernetes-specific. The host checks the reference grammar before it calls the plugin. The host generates every random value; the plugin only stores what it gets.
- **Several stores at once, one per scheme.** The built-in Kubernetes store always serves `k8s`; each configured plugin serves its own scheme. Every reference goes to the store of its scheme. The instance configuration, not the database, defines the stores. (The board first decided on exactly one active store and revised it on 2026-12-01.)
- **One default secret store for generated secrets.** Secrets Dark Factory generates without an operator-given reference (persona signing keys, the data key of change 3) go to the Kubernetes store with fixed names, or, with `secretStore.generatedPrefix`, below that prefix in the plugin store of its scheme.
- **The plugin holds its own login.** Its login settings reach it through `wasi:config`, read from files the operator mounts. Trust rule: whoever installs a secret store plugin trusts it with every secret stored through it, its own login credential included.
- **Same network limits as forge plugins.** Only the host of its `base-url` (plus configured extra hosts); the host does not touch its headers. HTTPS, except plain HTTP to a cluster-internal service name: in-cluster traffic is trusted as far as the cluster network is, and encrypting it is the job of the CNI or a service mesh.
- **One read cache in the host.** Reads are cached for a short time (default 30 s) for every store. Reads of generated secrets (persona signing keys, the data key) bypass the cache.

## Consequences

- A new secret store is a component and a configuration entry; Dark Factory does not change. The WIT package is a public contract: changes must stay additive within `0.1`.
- No start-up order problem: no store depends on settings in the database or in another store.
- Moving from Kubernetes to OpenBao can happen one credential reference at a time. An outage of one store affects only references with its scheme.
- The Kubernetes store and the control plane's Secret permissions stay, even on an instance that keeps everything in OpenBao.
- Board members choose a scheme per credential reference; the default store is preselected.
- Changing the default store regenerates persona keys unless their values are copied first.
- A plugin instance lives for one call, so a plugin that logs in with a service account token logs in on every call that misses the cache. OpenBao should issue batch tokens for this role. (The OpenBao example in this repository supports token and Kubernetes login only.)
- A rotated value can be up to one cache time old on another replica.

## Alternatives considered

- **Exactly one store per instance** (the first board decision): a switch moves every reference at once, and one store's outage takes every credential with it. Revised by the board on 2026-12-01.
- **Store selection in the database:** the control plane needs the stores before it can read settings that may name secrets. Rejected.
- **Host-injected credentials, as for forge plugins:** each backend has another login flow and token lifetime; the host would have to know all of them. Rejected.
- **Built-in OpenBao and Azure Key Vault clients:** every new store needs a release and Dark Factory maintains each client. Rejected; the OpenBao plugin lives in this repository only as the example.
- **No cache:** every credential use costs a backend round trip and a backend login. Rejected by the board.
