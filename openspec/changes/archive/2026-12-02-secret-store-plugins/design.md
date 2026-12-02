# Design: secret store plugins

## Context

See proposal.md, "Why". This change builds on `secret-store-opaque-ref` (DF-50): `SecretRef` (`<scheme>://<path>[#<field>]`, strict grammar), the trait `SecretStore { get, create_if_absent, replace, delete }`, `SecretError { NotFound, InvalidReference, Backend }`, the Kubernetes store `k8s://<secret>/<key>`, `random_hex_secret()`. DF-50 is on `main` (`ebffcea`, archived in `9a1d882`); the specs below are written against its archived specs.

The credential form as DF-50 built it (`crates/df-web/src/config_pages.rs`): one field "Secret reference" with a fixed, non-editable `k8s://` segment (`SECRET_REF_PREFIX`) and one input `name="secret_ref"`. `validate_credential` joins `k8s://` and the input and checks only the grammar (`SecretRef::parse`). `credential_values` strips `k8s://` for the edit form, which works because every stored reference has that scheme. `CredentialForm.secret_ref` holds only the rest, while `CredentialRefInput.secret_ref` and `CredentialRef.secret_ref` hold the whole reference (naming finding R2-S2 of DF-50). The Kubernetes rules live in `df-k8s/src/secrets.rs` (`SecretKey::parse`), applied before every API call. The Kubernetes store answers every reference itself; nothing routes by scheme yet.

Current state of the plugin host (`crates/df-plugins`):

- `PluginHost::from_bytes` checks imports against `ALLOWED_IMPORTS`, detects capabilities and requires `pull-requests` or `issues` (`LoadError::NoCapability`); bindings come from `contract/wit/integrations` (world `forge-core`, `ci-provider`).
- `PluginHost::run` creates a fresh `Store` and instance per call, with epoch deadline, call timeout and memory limit. `State` carries the `HttpPolicy`, the `wasi:config` settings and the webhook.
- `HttpPolicy::for_base_url` allows HTTPS to one authority (plus `extraHosts` without credential) and always replaces `Authorization` with the host's credential.
- `retry::with_retries` retries `rate-limited` and `transport` at most 3 times.
- The control plane builds `K8sSecretStore` in `KubernetesBackend::start` (`crates/dark-factory/src/sandbox.rs`) and hands one `Arc<dyn SecretStore>` to the orchestrator, the web UI, gateway control, the forge client and the signing service. Forge plugins are loaded in `crates/dark-factory/src/forge.rs`.
- Persona signing keys: `df_db::persona_keys::sync_signing_key` reads the key and writes its public key to the database when they differ; `rotate_signing_key` replaces it.

## Goals / Non-Goals

**Goals:**

- A small public contract that an out-of-tree team can implement for OpenBao, Azure Key Vault or another store.
- Several secret stores at once: the Kubernetes store and any number of plugin stores, chosen per reference by its scheme. Moving from Kubernetes to OpenBao can happen one credential reference at a time.
- No change for installations without `secretStore.plugins`, apart from the read cache.
- The same sandbox for secret store plugins as for forge plugins, except for credential injection.

**Non-Goals:**

- Turning the Kubernetes store off: rejected for now; it is always there on Kubernetes, and an operator who does not want it simply uses no `k8s://` references. The control plane's Secret permissions stay (change 3 of the secret storage plan owns them, DF-52).
- A tool that moves values between stores in one step: backlog (proposed at archive).
- A plugin function that checks path and field statically: backlog (proposed at archive).
- A CA bundle for plugin hosts: backlog (proposed at archive). Plugins reach hosts with publicly trusted certificates, as forge plugins do today, and cluster-internal services also over plain HTTP (D2).
- Plain HTTP to cluster-internal hosts for forge plugins (a self-hosted Forgejo as a service in the same cluster): backlog (proposed at archive); same rule as D2, in the forge routing checks.
- Login tokens that outlive one call: backlog (proposed at archive).
- AppRole login for the OpenBao example: backlog (proposed at archive).
- An end-to-end test with OpenBao in the e2e environment: rejected for this change; the plugin is tested against a mock server and, when a container socket is available, a real OpenBao dev server (task 7.6).

## Decisions

### D1: WIT package `darkfactory:secret-store@0.1.0`

New directory `contract/wit/secret-store/` with `secret-store.wit` and a `deps/` copy of every file of `contract/wit/integrations/deps` (a test keeps them equal, task 1.2). All files are needed: `cli.wit` refers to `wasi:filesystem`, `wasi:sockets` and `wasi:random`, and WIT resolution fails without them. What a plugin may import is decided by the host's allow-list (D3), not by `deps/`. A separate package, not a world in `darkfactory:integrations`, so the public contract has its own version and does not change with forge interfaces.

```wit
package darkfactory:secret-store@0.1.0;

/// One secret store, e.g. OpenBao. The host checks every reference against the shared grammar
/// `<scheme>://<path>[#<field>]` and sends the plugin only references of its configured scheme.
/// Values are chosen by the host; the plugin never generates a secret.
interface store {
    variant error {
        /// The reference names no value.
        not-found,
        /// The store cannot use this path or field. Fixed text, never a value.
        invalid-reference(string),
        /// A concurrent change of the same stored item.
        conflict(string),
        /// Login failed or the store denied the operation.
        unauthorized(string),
        /// The store is unreachable, overloaded or the request timed out. The host retries.
        unavailable(string),
        /// A setting is missing or invalid. Names the setting, never its value.
        config(string),
        /// The store cannot do this operation safely, e.g. an atomic create-if-absent.
        unsupported(string),
        /// A bug in the plugin.
        internal(string),
    }

    /// The value `reference` names.
    get: func(reference: string) -> result<string, error>;
    /// Stores `value` when `reference` names nothing, and returns the stored value: `value`, or
    /// the value another writer stored first. Never changes existing data. Must be atomic: two
    /// concurrent calls with different values both return the one value that was stored. A store
    /// that cannot guarantee this returns `unsupported`.
    create-if-absent: func(reference: string, value: string) -> result<string, error>;
    /// Replaces the value of an existing `reference`. `not-found` when it names nothing.
    replace: func(reference: string, value: string) -> result<_, error>;
    /// Removes the value. Removing a value that does not exist succeeds.
    delete: func(reference: string) -> result<_, error>;
}

world secret-store {
    import wasi:http/outgoing-handler@0.2.12;
    import wasi:config/store@0.2.0-rc.1;
    import wasi:clocks/monotonic-clock@0.2.12;
    import wasi:clocks/wall-clock@0.2.12;
    import wasi:random/insecure-seed@0.2.12;
    import wasi:cli/stderr@0.2.12;
    // + the wasi:cli imports Rust std needs, as in world `plugin-base`.
    export store;
}
```

- The four functions map one-to-one to the trait (DF-50 design D2). The reference stays one string: the plugin parses path and field itself (`SecretRef` rules are documented in the WIT comment).
- Strings, not `list<u8>`: `SecretString` is UTF-8, and Kubernetes values are read as UTF-8 today.
- No `wasi:random/random`: the plugin has no source of strong randomness, which makes "the host generates values" hold by construction. Verified (task 1.1): a Rust `wasm32-wasip2` component built against this world (`plugins/test-secret-store`: `wasi:http`, `wasi:config`, `std` `HashMap`, string formatting, `forge-common`'s HTTP client) imports no `wasi:random/random`; it loads under the allow-list of `SECRET_STORE_IMPORTS` (`crates/df-plugins/tests/secret_store.rs`, "the test component loads"), which does not list it. If a future `std` or crate requires it, the world would import it and the allow-list and the spec requirement "Secret store plugin imports" would include it, and the rule would stay a contract rule in the WIT comment.
- Compatibility: within `0.1`, only additive changes. The host accepts components built against `0.1.0`.

Alternatives: a world in `darkfactory:integrations` (couples the public contract's version to forge changes); a resource with a login handle (state across calls; Non-Goals); `list<u8>` values (no current need, harder for plugin authors).

### D2: Configuration and routing by scheme

```rust
// df-core config, new top-level key `secretStore`
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SecretStoreConfig {
    #[serde(default = "default_cache_ttl")] // 30
    pub cache_ttl_seconds: u32,             // 0..=300
    /// Where generated secrets go: unset → the Kubernetes store with today's names; set → a
    /// reference prefix (no field) whose scheme is one of `plugins`.
    pub generated_prefix: Option<SecretRef>,
    /// Secret store plugins by name (log tag, Helm volume name), like the forge `plugins` map.
    #[serde(default)]
    pub plugins: BTreeMap<String, SecretStorePluginConfig>,
}

#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SecretStorePluginConfig {
    pub path: PathBuf,                   // component file
    pub scheme: String,                  // SecretRef scheme rules; not "k8s"; unique
    #[serde(default)] pub settings: BTreeMap<String, String>, // must contain base-url
    pub settings_dir: Option<PathBuf>,
    #[serde(default)] pub setting_files: BTreeMap<String, PathBuf>, // setting name → file, wins over settingsDir
    #[serde(default)] pub extra_hosts: Vec<String>,
    #[serde(default = "default_call_timeout")] pub call_timeout_seconds: u32, // 30, 1..=300
    #[serde(default = "default_memory")] pub memory_mib: u32,                 // 64
}
```

```yaml
secretStore:
  cacheTtlSeconds: 30
  generatedPrefix: bao://secret/dark-factory   # optional
  plugins:
    openbao:
      path: /secret-stores/openbao/plugin.wasm
      scheme: bao
      settingsDir: /etc/dark-factory/secret-stores/openbao
      settings: { base-url: https://bao.example.org, auth-method: kubernetes, role: dark-factory }
```

- **Routing.** New `df_core::secret_router::SecretStoreRouter` implements `SecretStore` over a map scheme → `Arc<dyn SecretStore>`. Every operation and `check` go to the store of `r.scheme()`. An unknown scheme is `InvalidReference { reason: "no secret store serves `<scheme>://` references" }`, without any store call. `schemes()` lists the active schemes in order: `k8s` first, then plugins by name.
- **The Kubernetes store is always registered** under `k8s`: `K8sSecretStore` with a cluster, `UnconfiguredSecretStore` without one, as today.
- **Startup checks**, before anything else uses the stores. Errors name the key: `secretStore.cacheTtlSeconds`; `secretStore.plugins.<name>.scheme` (grammar, `k8s`, or used by another plugin: "scheme `bao` is served by plugins `a` and `b`"); `secretStore.generatedPrefix` (a field, or a scheme no plugin serves; `k8s://…` is rejected too, because the Kubernetes store has fixed names); `secretStore.plugins.<name>.settings.base-url` (missing, not `https://`, userinfo, query or fragment); `secretStore.plugins.<name>.callTimeoutSeconds`.
- **Plain HTTP inside the cluster.** A `base-url` of `http://` is accepted without any flag when its host is a cluster-internal service name: at least three labels, the third one `svc` (`openbao.openbao.svc`, `openbao.openbao.svc.cluster.local`, any cluster domain). The policy then admits plain HTTP to that authority only. `extraHosts` stay HTTPS.
  - Plugin requests leave the control plane pod directly, not through the egress gateway, so they stay on the cluster network.
  - Encrypting in-cluster traffic is the job of the CNI or a service mesh (Cilium WireGuard or IPsec, Istio or Linkerd mTLS), not of Dark Factory. Writing `http://` in the configuration is the operator's explicit choice. The docs say this and recommend a NetworkPolicy that admits only the control plane to the store.
- `network.allowPlainHttp` (today: forge plugins may use `http://`, `config.rs`) also admits any other `http://` `base-url`, for development and tests against `bao server -dev` outside a cluster. Without it, such a `base-url` stops startup.
- An in-cluster store with HTTPS from an internal CA does not work yet: the host trusts the public web roots only (`webpki-roots` in `wasmtime-wasi-http`'s default sender). Use `http://` to the service, or see the Non-Goal "CA bundle for plugin hosts".
- **Load failures stop startup**, naming `secretStore.plugins.<name>`: a wrong component is a configuration error, and silently missing a store would turn into `InvalidReference` for its references. A store whose backend is down at runtime only fails its own references (`Backend`), the others keep working.
- New module `crates/dark-factory/src/secret_store.rs` builds the router: the Kubernetes store, then each plugin loaded with the `PluginEngine` that `serve` already creates before forge loading (`main.rs`). `KubernetesBackend::start` and the unconfigured backend still build the Kubernetes (or unconfigured) store, because only they hold the cluster client, and return it as `SandboxWiring.kubernetes_secrets`; `serve` then calls `secret_store::build` with it, so the stores exist before anything else uses them (webhook secrets, the web UI, gateway control, the orchestrator). The result is the same as handing the stores to the backend.
- `secretStore.generatedPrefix` is at most 512 bytes (the generated name is appended and the whole reference stays within the 1024-byte grammar limit) and has no field; `GeneratedSecrets::with_prefix` checks both, and `persona_key` takes only a checked prefix, so it cannot fail.

Alternatives: exactly one active store (the first board decision, revised on 2026-12-01: a switch would move every reference at once, and an OpenBao outage would take every credential with it); a `default` key naming a store plus a per-plugin prefix (two keys that must agree; `generatedPrefix` names both); selection in the database (start-up order problem, ADR-0067).

### D3: Host adapter `PluginSecretStore` (`crates/df-plugins/src/secret_store.rs`)

- Bindings: `wasmtime::component::bindgen!` for world `secret-store`, `exports: { default: async }`.
- Loading: `PluginHost` today hard-codes the forge world. Split it: a shared `PluginComponent::load(engine, name, bytes, allowed_imports)` (component, import check, linker, `InstancePre`, limits, `run`) used by the forge host and by the secret store host. The forge host keeps its capability check; the secret store host checks that `SecretStorePre::new` succeeds and fails with `LoadError::Invalid` naming the missing export `darkfactory:secret-store/store@0.1.0`. The secret store allow-list has no `darkfactory:integrations/*` and does not link `webhook-signature`.
- `PluginSecretStore { component, scheme, settings, settings_dir, policy }` implements `SecretStore`:
  1. `check(r)` (D7): scheme equal, else `InvalidReference { reason: "this secret store serves `<scheme>://` references" }`. The router already sends only this scheme; the check keeps the adapter safe on its own.
  2. Build `wasi:config` settings (D4), then run the call in a fresh instance.
  3. Map errors: `not-found` → `NotFound(r)`; `invalid-reference(t)` → `InvalidReference { reference: r, reason: clean(t) }`; others → `Backend("secret store plugin `<name>`: <variant>: <clean(t)>")`; a trap, timeout or memory limit → `Backend("secret store plugin `<name>`: <what>")`. `clean` replaces control characters with a space and cuts at 512 bytes on a character boundary.
  4. Retries: `unavailable` at most 3 times, 1 s apart; nothing else. A generic `retry` helper over a predicate replaces the forge-specific match, or the secret store gets its own 20-line loop; the implementer picks the smaller diff. Worst case for one operation: 4 × `callTimeoutSeconds` + 3 s (about 2 minutes with the default 30 s). A gateway snapshot build waits that long for an unreachable store. The docs state this bound and recommend a lower `callTimeoutSeconds` (for example 10 s) for secret stores.
- A secret store call outside a cache hit costs one instance creation (≈ the forge plugin's per-call cost) plus the plugin's HTTP round trips.

### D4: Login settings and the trust rule

- `wasi:config` for a call = `settings` from the configuration, then one entry per regular file (symlinks followed) directly in `settingsDir`, then one entry per `settingFiles` item (setting name → file path). Each later source overrides the earlier ones for the same name, so the precedence is fixed even when two sources name the same setting. Names starting with `.` are skipped (Kubernetes volume internals `..data`, `..2026_11_30…`). File content: UTF-8, at most 64 KiB, trailing `\n`/`\r\n` removed. A file named `base-url` fails the call before instantiation: the network policy is fixed at startup (D5), so the plugin must not see a different `base-url`.
- Read on every call (no cache): a projected service account token or a rotated token in a mounted Secret is picked up without restart. Errors name the directory or file, never content.
- Trust rule (docs and the WIT header): whoever installs a secret store plugin trusts it with every secret stored through it and with its own login credential. The plugin can read, change and leak them: it has network access to its backend host. The host cannot prevent this; it limits the plugin to the configured hosts and never sends it references of another scheme. This differs from forge plugins on purpose (ADR-0067).
- Values are never logged by the host. Plugin stderr goes through the same "plugin stderr" logging as forge plugins; a plugin that prints a value leaks it (part of the trust rule).

Alternatives: login settings in `settings` (they would sit in the ConfigMap and on the configuration view); host-side login flows (ADR-0067).

### D5: Network

`HttpPolicy` gets a mode without credential: `HttpPolicy::for_base_url_without_credential(base_url)` (or `credential: Option<…>`). In that mode `admit` checks scheme and authority as today, admits `extraHosts`, and leaves all headers as the plugin set them (no injection, no removal of `Authorization`). Each secret store plugin's `base-url` comes from its `settings` and is checked at startup (D2).

### D6: Read cache and the bypass for generated secrets

`df_core::secret_cache::ReadCache` wraps the router, so one cache covers every store, and hands out two views of the same cache:

- **Cached view** (`credentials`): `get` returns an entry younger than the TTL; otherwise the router's `get`, and an `Ok` value is stored with its read time. Errors pass through and are not stored. No stale fallback.
- **Uncached view** (`direct`, and inside `DefaultSecretStore`): `get` always asks the router and does not fill the cache.
- **Both views**: `create_if_absent`, `replace`, `delete` increase the cache's write counter and drop the affected entries, call the router, then increase the counter and drop the entries again. So a write through any handle of a replica is seen by the next cached read on that replica, as the spec "Read cache" requires. The value returned by `create_if_absent` is not cached. `check` delegates.
- **No stale fill**: a cached `get` notes the write counter before it asks the router and stores its result only if the counter is unchanged afterwards. A miss that read the old value while a write ran on this replica therefore cannot put the old value back. One counter for the whole cache, not one per reference: writes are rare, and a skipped fill only costs one more router call.
- **Affected entries**: a write drops every entry with the same scheme and path, whatever the field. References are compared as written (`secret-store`), but a store may treat two of them as one value (OpenBao: `bao://secret/x` and `bao://secret/x#value`). Dropping by scheme and path covers every such case without store knowledge. It drops a few unrelated fields of the same secret too, which costs only reads.
- Storage: `Mutex<HashMap<SecretRef, (Instant, SecretString)>>` plus the `u64` write counter, shared by both views, keyed by the whole reference, expired entries removed on access, at most 1024 entries (the oldest is dropped). `SecretString` zeroizes on drop.
- Scope: one cache per control plane replica. Other replicas see a write after at most one TTL.
- TTL `0`: no entries are kept; both views go straight to the router.
- Tests use `tokio::time::pause` / an injected clock, not sleeps (skill `rust`, CODING_STANDARDS "tests").

Where the cache is used, by the current users of `SecretStore`:

| User | Reads | Handle |
|---|---|---|
| `df-gateway-control` (`PolicySources`: inference routes, MCP servers, snapshot) | credential references | `credentials` (cached) |
| `df-plugins` forge client (`PluginForgeClient`) | forge tokens | `credentials` (cached) |
| `df-orchestrator` (`OrchestratorContext.secrets`, `scheduler.rs`: `sync_signing_key`) | signing keys | `default_store` |
| `df-agent-channel` (`ChannelContext` wraps `OrchestratorContext`; `signing.rs`: `SecretSigner`, `sync_signing_key`) | signing keys | `default_store` |
| `df-web` (`rotate_signing_key`, `sync_signing_key`, `signing_key::load`; the credential form's `check` and scheme list) | signing keys, checks | `default_store`, `SecretStores::check`, `SecretStores::schemes` |
| `dark-factory/src/forge.rs` (webhook secrets at startup) | webhook secrets | `direct` |

`sync_signing_key` compares the store with the database under a row lock. A stale read would write the old public key back after a rotation on another replica. Change 3's data key (DF-52) has the same need. Every secret Dark Factory generates therefore goes through one typed handle that only reads uncached, so the bypass holds by type, not by careful wiring:

```rust
// df-core
/// The secret stores of the instance. Built once at startup.
#[derive(Clone)]
pub struct SecretStores {
    /// Cached view: for credential resolution only.
    pub credentials: Arc<dyn SecretStore>,
    /// Uncached view, for writes and reads that must be current (webhook secrets at startup).
    pub direct: Arc<dyn SecretStore>,
    /// Generated secrets: persona signing keys; DF-52 adds the data key.
    pub default_store: DefaultSecretStore,
    schemes: Vec<String>,
}
impl SecretStores {
    /// Puts the read cache (TTL from the configuration) in front of `router`; `credentials` is
    /// its cached view, `direct` and `default_store` use its uncached view.
    pub fn new(router: SecretStoreRouter, cache_ttl: Duration, generated: GeneratedSecrets) -> Self;
    /// Active schemes, `k8s` first.
    pub fn schemes(&self) -> &[String];
    /// The served scheme when only one is (the Kubernetes store), `None` when there is a choice (D7).
    pub fn only_scheme(&self) -> Option<&str>;
    /// Static check through the router (D7).
    pub fn check(&self, r: &SecretRef) -> Result<(), SecretError>;
    /// The scheme of generated secrets: `k8s`, or the scheme of `generatedPrefix`.
    pub fn default_scheme(&self) -> &str;
}

/// The secrets Dark Factory generates, in the default secret store. Reads are never served from
/// the cache. It can only be built by `SecretStores::new` (and by `for_tests` behind the
/// `test-util` feature).
#[derive(Clone)]
pub struct DefaultSecretStore { store: Arc<dyn SecretStore>, generated: GeneratedSecrets }
impl DefaultSecretStore {
    /// The store (uncached view) and the reference of persona `id`'s signing key.
    pub fn persona_key(&self, id: PersonaId) -> (&dyn SecretStore, SecretRef);
    // DF-52 adds `data_key(id)` with the same shape.
}
```

- `df_db::persona_keys::{sync_signing_key, rotate_signing_key}`, `df_core::signing_key::load` and `SecretSigner` take `&DefaultSecretStore` instead of `&dyn SecretStore`. `OrchestratorContext.secrets` becomes `DefaultSecretStore`; `df_web::AppState.secrets` becomes `SecretStores` and passes `&state.secrets.default_store`. A cached store cannot reach them without a compile error.

Accepted staleness: a credential rotated in a store reaches other replicas (and this one, if changed outside Dark Factory) within the TTL.

Alternatives: cache in each consumer (several caches, different lifetimes); one cache per store (no benefit, the key is the whole reference); a cache that also serves expired values on backend errors (hides outages, conflicts with `credential-resolution`); no bypass for signing keys (the stale-write bug above).

### D7: Static reference check and the credential form

New synchronous trait method, defined once for all stores (DF-50 design D7 deferred it here; it replaces DF-50's "grammar only" rule):

```rust
/// Checks `r` without contacting the backend. `InvalidReference` when this store can never
/// serve it. Passing does not mean the value exists.
fn check(&self, r: &SecretRef) -> Result<(), SecretError>;
```

- Router: the store of the scheme, or `InvalidReference` for an unknown scheme.
- Kubernetes store: `SecretKey::parse` (scheme `k8s`, two segments, DNS subdomain, key length, no field), which every operation already calls.
- Plugin store: the scheme only. Path rules of a plugin apply at use time (a WIT `check-reference` is a Non-Goal).
- Cache wrapper and `DefaultSecretStore`: delegate. Fakes: accept every reference unless an error is set for it.

**Credential form.**

- The field "Secret reference" has a scheme part and an input renamed `secret_ref_rest` (struct field `CredentialForm.secret_ref_rest`, HTML `name`/`id` `secret_ref_rest`), so that `secret_ref` again means a whole reference everywhere (fixes R2-S2; the glossary rules out "secret path").
- Scheme part: with one active scheme (no plugins), the fixed segment `k8s://` as today. With several, a `select` `secret_ref_scheme` in the same place, options `<scheme>://` from `SecretStores::schemes()`, preselected: the default scheme (`SecretStores::default_scheme()`) for a new reference, the stored scheme when editing.
- Save: `validate_credential` takes the scheme (the fixed one, or the submitted `secret_ref_scheme`, which must be one of `schemes()`, else an error at the field), joins `<scheme>://` and the rest, parses with `SecretRef::parse` (grammar errors as today), then calls `state.secrets.check(&r)` and shows the `InvalidReference` reason at the field. The reason is fixed text from the store or the router, never plugin output. A rest that itself contains `x://` fails the grammar (`:` is not a segment character), so a forged scheme cannot slip in.
- Edit: `credential_values` splits the stored reference with `SecretRef::scheme()`. If the scheme is active, the scheme part shows it and the input the rest. A stored reference of a scheme no store serves (a plugin was removed) gives an empty input, the default scheme, and a note at the field: "`<stored reference>` is not served by any secret store of this instance. Enter a new reference." The stored reference passed the grammar, so it is safe to show.
- Hint: with only `k8s`, "Secret name and key in the instance namespace, for example claude/token." as today. With a `select`, one static hint: "k8s: Secret name and key in the instance namespace, for example claude/token. Other schemes: as the secret store plugin describes it." No client-side switching.
- A stored reference of a scheme no store serves gets the same note in both shapes: with the fixed `k8s://` segment (the last plugin was removed) and with the `select`.
- `docs/content/using/setup.md`, section "Credential references": the scheme choice, and the form checks the store's rules when saving (replaces "The form stores `k8s://` followed by what you enter and checks only this grammar …").

Alternatives: one free-text field for the whole reference (simplest server code, but every board member types the scheme, and typos in it are the most common mistake; rejected); always a `select`, also with one scheme (a control with one option; rejected).

### D8: Generated references

```rust
// df-core
pub enum GeneratedSecrets {
    /// The Kubernetes store: today's names.
    Kubernetes,
    /// A plugin store: `<prefix>/<name>`.
    Prefix(GeneratedPrefix), // only `with_prefix` builds one: no field, at most 512 bytes
}
impl GeneratedSecrets {
    pub fn with_prefix(prefix: &SecretRef) -> Result<Self, PrefixError>;
    pub fn from_config(prefix: Option<&SecretRef>) -> Result<Self, PrefixError>;
    pub fn persona_key(&self, id: PersonaId) -> SecretRef;
    // Kubernetes: k8s://df-persona-key-<id>/id_ed25519
    // Prefix:     <prefix>/df-persona-key-<id>
}
```

- `secretStore.generatedPrefix` decides: unset → `Kubernetes`, set → `Prefix`. The store that holds generated secrets is the **default secret store** (glossary).
- No field for plugin stores: a field means something only to a plugin; the plugin's default field applies (OpenBao: `value`).
- `persona_keys` gets the reference through `DefaultSecretStore::persona_key` (D6), which holds the uncached view and `GeneratedSecrets`.
- Change 3 (DF-52) adds `data_key(id)` here with the same rule (`k8s://df-db-key-<id>/key` or `<prefix>/df-db-key-<id>`); whichever change merges second wires it (handover `DF-51/handover-DF-52.md`).
- Webhook secrets have operator-given references (`webhookSecret.ref`); the Helm chart derives them from the prefix (D9). The control plane does not derive them.
- A store whose plugin answers `create-if-absent` with `unsupported` cannot be the default store: the control plane generates persona keys and webhook secrets with `create-if-absent`. The failure names the reference and `unsupported`; the docs say so.
- Changing the default store (setting, changing or removing `generatedPrefix`) changes the references of everything generated:
  - **Persona keys** (`k8s://df-persona-key-<id>/id_ed25519` → `<prefix>/df-persona-key-<id>`): without a copy, every persona gets a new key on first use. `sync_signing_key` creates it and logs the reconcile audit entry. Commits signed later carry the new keys, which must be registered on the forge again (`verify-persona-commits.md`).
  - **Generated webhook secrets** (`k8s://<fullname>-webhook-<name>/secret` → `<prefix>/<fullname>-webhook-<name>`, rendered by the chart): without a copy, startup generates a new value while the forge still signs with the old one, and deliveries fail. The operator then sets the new value in the forge's webhook settings (shown to admins on the project settings page) and redelivers failed deliveries.
  - **To keep the values**, the operator copies each one from the old reference to the new one before the change. This is the recommended way.
  - `docs/content/operations/secret-stores.md` documents both ways for both kinds. Credential references are not affected: they keep their own schemes.

### D9: Helm

```yaml
secretStore:
  cacheTtlSeconds: 30
  generatedPrefix: ''        # e.g. bao://secret/dark-factory; empty: Kubernetes store
  plugins: {}
  # plugins:
  #   openbao:
  #     image: {repository: ghcr.io/prskr/dark-factory/plugin-openbao, tag: '', digest: ''}
  #     path: ''             # required without image (clusters below Kubernetes 1.36)
  #     scheme: bao
  #     settings: {base-url: https://bao.example.org, auth-method: kubernetes, role: dark-factory}
  #     existingSecret: ''   # login settings, e.g. a static `token`
  #     serviceAccountToken:
  #       audience: ''       # set: projected token as file `jwt` (OpenBao Kubernetes login)
  #       expirationSeconds: 3600
  #     extraHosts: []
  #     callTimeoutSeconds: 30
  #     memoryMib: 64
```

- Each entry with an image is an image volume `secret-store-<name>` at `/secret-stores/<name>` (same mechanism and Kubernetes version rule as `plugins.*`); without an image, `path` names the component in a custom control plane image, as for `plugins.<name>.path`. Only the control plane mounts the volumes.
- `existingSecret` is a Secret volume `secret-store-<name>-settings` at `/etc/dark-factory/secret-stores/<name>`, rendered as that entry's `settingsDir`.
- The service account token gets its own projected volume `secret-store-<name>-token` at `/var/run/secrets/dark-factory/secret-stores/<name>/jwt`, rendered as `settingFiles: {jwt: <that path>}` (D4). It is not in the same directory as the Secret's keys. A Secret key `jwt` therefore cannot collide with the token file: Kubernetes does not reject two sources that write the same file name, so a shared directory would give an undefined winner. With separate paths, the token wins by the precedence of D4, and the docs say so.
- Names: lowercase DNS labels of at most 40 characters, so `secret-store-<name>-settings` and `-token` stay valid DNS labels.
- `plugins.<name>.webhookSecret`: `ref` (new) wins and renders `generate: false`; else `existingSecret` renders `k8s://<existingSecret>/<key>` read only, as today (the Kubernetes store is always active); else the generated reference: `k8s://<fullname>-webhook-<name>/secret` without `generatedPrefix`, `<generatedPrefix>/<fullname>-webhook-<name>` with it, both with `generate: true`.
- Values schema: `scheme` required (non-empty, not `k8s`) per entry, and `image` or `path`. That `generatedPrefix` names a configured scheme and that schemes are unique is checked by a template `fail` (the schema cannot compare entries) and again by the control plane.
- Image: `//deploy:plugin_openbao_image` (`ghcr.io/prskr/dark-factory/plugin-openbao`), built like the Forgejo plugin image, released with the chart. The chart configures no secret store plugin by default.

### D10: OpenBao example plugin (`plugins/openbao`)

Settings: `base-url`, `mount` is not a setting (the first path segment is the mount), `auth-method` (`token` | `kubernetes`; AppRole is a Non-Goal), `token`, `role`, `jwt`, `kubernetes-mount` (default `kubernetes`), `namespace` (optional, sent as `X-Vault-Namespace`).

OpenBao API used (task 7.1: checked against `bao server -dev` of OpenBao 2.7.3, container `openbao/openbao`, with `curl`; the observed requests and answers are in `plugins/openbao/README.md`; the Kubernetes login answer was not exercised live, it needs a TokenReview against a cluster, and is taken from the answer shape of the token API):

| Operation | Requests |
|---|---|
| login | `token`: none. `kubernetes`: `POST /v1/auth/<kubernetes-mount>/login {role, jwt}` → `auth.client_token` |
| get | `GET /v1/<mount>/data/<path>` → `data.data.<field>`; `404` → `not-found`; field missing → `not-found` |
| create-if-absent | `POST /v1/<mount>/data/<path> {options: {cas: 0}, data: {<field>: value}}`; check-and-set failure (`400` with "check-and-set parameter did not match") → `GET`: the field exists → return its value; the latest version is empty (all fields deleted) → the same write with `cas: <version>`, once; other fields but not this one → `not-found` |
| replace | `GET` (version `data.metadata.version`, all fields) → field missing: `not-found`; else `POST … {options: {cas: <version>}, data: <fields with new value>}`; check-and-set failure → `conflict` |
| delete | `GET` (version `v`, all fields); missing secret or field → ok. Else `POST … {options: {cas: v}, data: <fields without this one>}` (possibly empty); check-and-set failure → read again and retry, at most 3 times, then `conflict`. After the write succeeded: `POST /v1/<mount>/destroy/<path> {versions: [1..=v]}` destroys the old versions that held the value. |

- Delete never removes the metadata: `DELETE /v1/<mount>/metadata/<path>` has no check-and-set. A field another writer added between the read and the delete would be lost with all its versions. The check-and-set write keeps such a write: the write fails, and the retry reads it. Destroying versions `1..=v` touches only versions up to the one read, never a newer one. A secret whose last field was deleted stays as an empty latest version; `get` of any field answers `not-found`, and `create-if-absent` on it is a check-and-set write against that version (`cas: v`), not `cas: 0`.
- Status mapping: `403` → `unauthorized`, `429`/`5xx`/transport → `unavailable`, other non-success → `internal` with status only.
- Messages never contain values or tokens; tests check this.
- Login on every call (Non-Goals). Docs recommend `token_type=batch` for the Kubernetes role, so logins create no stored tokens (verified in task 7.1: the role accepts `token_type=batch` and reads it back; batch tokens start with `b.` and have no accessor).
- A latest version that was destroyed answers `GET` with `404` and a body that still carries `data.metadata.version` (`data.data` is `null`); the plugin treats it as an empty version of that number, so `create-if-absent` writes against it. Destroying versions that are already destroyed succeeds.
- HTTP through `wasip2` (the workspace dependency the forge plugins use). `plugins/forge-common/src/http.rs` is reused if it has no forge types; otherwise the plugin keeps its own small client. It does not depend on the forge interfaces of `darkfactory:integrations`.

### D11: Docs

- New page `docs/content/operations/secret-stores.md`: the Kubernetes store and plugin stores side by side, routing by scheme, the default secret store and `generatedPrefix`, configuring a plugin (instance config and Helm), login settings directory, trust rule, network, cache, worst-case call time, moving credential references to another store one by one, changing the default store (persona keys: copy or regenerate).
- New contract reference for plugin authors: `crates/df-plugins/docs/secret-store-plugins.md` (the four functions, reference rules, errors, retries, settings directory, network, trust rule, versioning, atomic `create-if-absent`, soft-delete stores), mounted at `content/integrations/secret-stores` (with a new `_index.md` there) by a new mount in `docs/config/_default/module.yaml`, like `configuration.md`.
- `plugins/openbao/README.md`: settings, OpenBao policy example, Kubernetes role, batch tokens.
- Updates:
  - `crates/df-plugins/README.md` (secret store host) and `crates/df-plugins/docs/configuration.md` (pointer to section `secretStore`);
  - `deploy/helm/dark-factory/README.md` (`secretStore.*`, `webhookSecret.ref`);
  - `docs/content/using/setup.md` (scheme choice, credential form checks);
  - `docs/content/operations/upgrades.md` (cache default);
  - `docs/content/operations/backup.md` (every configured store needs its own backup; with `generatedPrefix`, persona keys and generated webhook secrets live in the default store);
  - `docs/content/integrations/forges/webhooks.md` (`webhookSecret.ref`, generation in the default store);
  - `docs/content/security/_index.md` (the trust rule of secret store plugins);
  - `docs/content/using/verify-persona-commits.md` (the key is kept in the default secret store, not always a Kubernetes Secret);
  - `docs/architecture.md` (`df-plugins` hosts secret store plugins; `df-core` routes by scheme; `plugins/openbao`).
  - `docs/development.md` ("Pinned linters": `wasm-tools`) and `deploy/README.md` (adding a plugin image is one list entry, D12).

### D12: Plugin images from one list, validated components (TD-77, TD-39)

The OpenBao image would be the third copy of the per-plugin targets, and at least two more plugins are planned. This change fixes both tech-debt entries before adding it.

Today, `deploy/BUILD.bazel` repeats for each plugin:
- `<name>_plugin` (`optimized`), `plugin_<name>_layer`, `_manifest`, `_image`, `_digest`, `_oci_layout`;
- `push_plugin_<name>`;
- an entry in `push_images`, `load_e2e_*`, and the `args`/`data` of `//deploy:dev` and `:images_structure_test`.

`deploy/test_images.sh` picks a plugin's directory with an `if` on its name and checks only size and the `\0asm` magic. `deploy/dev.sh` takes each plugin digest as a positional argument (`shift 12`).

**Macro.** A new `deploy/plugin_image.bzl` holds `plugin_image(name, src, repository)`. It creates:
- `<name>_plugin` (`optimized`);
- `plugin_<name>_layer`, `_manifest`, `_image` (index for `LINUX_MUSL_PLATFORMS`), `_digest`, `_oci_layout`;
- `push_plugin_<name>`.

Target names stay as today, so `deploy/e2e/e2e-local.sh`, `release.yaml` and the docs keep working. `e2e-local.sh` keeps its own image list: it loads only the plugin images `deploy/values-e2e.yaml` uses (Forgejo and GitHub), so a new plugin is added there only when the e2e release configures it.

**One list.** `deploy/BUILD.bazel` gets one list:

```python
# name, source package, export the shipped component must have, Helm key (None: not set by dev.sh)
PLUGINS = [
    ("forgejo", "//plugins/forgejo", "darkfactory:integrations/pull-requests", "plugins.forgejo"),
    ("github", "//plugins/github", "darkfactory:integrations/pull-requests", "plugins.github"),
    ("openbao", "//plugins/openbao", "darkfactory:secret-store/store", None),
]
```

List comprehensions over it create:
- the `plugin_image` calls;
- the `push_images` operations and the `load_e2e_plugin_<name>` entries;
- the trailing arguments of `//deploy:dev` and `:images_structure_test`.

Adding a plugin image is then one list entry.

**`test_images.sh`.** Fixed arguments first (`jq`, `wasm-tools`, the control plane, runtime and test project layouts). Then one `name=dir=export` triple per plugin. For each plugin and architecture it checks:
- the layer holds only `plugin.wasm`;
- the size is below 1 MiB;
- `wasm-tools validate` passes;
- `wasm-tools component wit` lists `export <export>@…`.

The name `if` goes away. Verified with wasm-tools 1.263.0 on the optimized Forgejo component (WASI 0.2.12): plain `wasm-tools validate <file>` accepts it (exit 0, no flags) and rejects a truncated file (exit 1); `wasm-tools component wit <file>` prints one indented line per export, `  export darkfactory:integrations/pull-requests@0.1.0;`, so the check greps for `export <export>@`.

**`wasm-tools` in multitool.** A new entry `wasm-tools` in `TOOLS` (`tools/xtask/src/main.rs`): repository `bytecodealliance/wasm-tools`, asset `wasm-tools-<v>-<cpu>-<os>.tar.gz` with the binary at `wasm-tools-<v>-<cpu>-<os>/wasm-tools`. Verified against release 1.263.0: assets `wasm-tools-<v>-{x86_64,aarch64}-{linux,macos}.tar.gz`, the binary at `wasm-tools-<v>-<cpu>-<os>/wasm-tools` (Bazel fetched and ran it from the lock file). The tool is also added to `//:bazel_env`, and `multitool.lock.json` is regenerated with `cargo xtask update-tools`. The version must be ≥ 1.245 for WASI 0.2.12 (`contract/README.md`).

**`dev.sh`.** Takes the fixed arguments, then `name=helmkey=digestfile` triples for every plugin with a Helm key. It loops over them to emit `--set <helmkey>.image.repository=${REGISTRY}/plugin-<name>` and `--set <helmkey>.image.digest=<digest>`, and drops the `PLUGIN_<NAME>_*` variables and their positional indices. The OpenBao image has no Helm key: the dev release configures no secret store plugin by default. It is still pushed with `push_images`.

**Result.** The change deletes `docs/tech-debt/TD-77.md` and `docs/tech-debt/TD-39.md`. The test that fails without the fix is `:images_structure_test` with the new checks. Shown by hand (task 0.3): an expected export the component lacks fails with "does not export …", and a `plugin.wasm` cut to 5000 bytes fails `wasm-tools validate` with `unexpected end-of-file`. A plugin layout with a broken component, for example a truncated `plugin.wasm`, fails `wasm-tools validate`; task 0.3 shows this once by hand and records it in the task.

Alternatives:
- A Starlark macro without the list, one call per plugin: the `dev`, test and `push_images` wiring would still be repeated per plugin.
- A `rules_img` feature for multi-image sets: none exists for this case.
- Validating only in `df-plugins` tests: those read `target/` builds, not the shipped opt-mode component (the point of TD-39).

## Risks / Trade-offs

- [`wasm-tools` release assets change name] → the daily `update-tools` workflow fails visibly; fix the `TOOLS` entry (`docs/development.md`).

- [A plugin leaks secrets] → trust rule in docs and WIT; network limited to configured hosts; the router sends each plugin only its own scheme's references and values.
- [Kubernetes login per cache miss loads OpenBao] → 30 s cache; batch tokens; state across calls is a Non-Goal.
- [Stale credential for up to 30 s after rotation] → documented; `cacheTtlSeconds: 0` turns it off; signing keys bypass.
- [A plugin is removed while references still use its scheme] → those references fail with `InvalidReference` naming them, at use and in the edit form; the others keep working.
- [Changing `generatedPrefix` on a running instance] → persona keys regenerate and generated webhook secrets change unless copied first (D8); documented with both ways.
- [Board members pick the wrong scheme] → the default scheme is preselected for new references; the store's static check runs on save.
- [The OpenBao API differs from D10] → task 7.1 verifies against a real OpenBao before the plugin is written.
- [The contract proves too small for Azure Key Vault] → Key Vault secret names fit the grammar (`azkv://<vault>/<name>`), login via workload identity fits `settingsDir` (federated token file) plus `extraHosts` for the login host; additive changes stay possible within `0.1`. Two Key Vault properties are (unverified), from memory of its REST API, and are left to the out-of-tree plugin:
  - "Set Secret" has no conditional create, so `create-if-absent` cannot be atomic. Read-then-set would let two replicas store different generated values, which breaks the contract (D1). Such a plugin answers `create-if-absent` with `unsupported`. It can still serve operator-given references (`get`, `replace`, `delete`), but it cannot be the default store or hold a webhook secret with `generate: true` (D8). An atomic variant (for example a lock in another system) is the plugin author's choice, not part of the contract.
  - Soft delete keeps a deleted name reserved: a `create-if-absent` after `delete` fails until the secret is purged. A plugin maps that to `conflict` (or purges in `delete`, if its login may). The contract reference names this case.
- [A plugin store down at startup] → if a webhook secret references it, `serve` exits, as with an unreachable Kubernetes API today; other references fail only when used.

## Migration Plan

1. Deploy the new version: nothing changes without `secretStore.plugins`, except the 30 s cache.
2. Add OpenBao: configure the plugin (image, scheme `bao`, login), then create new credential references as `bao://…` or edit existing ones one at a time; `k8s://` references keep working.
3. Optional: set `generatedPrefix` to move generated secrets to OpenBao. Copy persona keys and generated webhook secrets to their new references first (D8).
4. Rollback of a plugin:
   - If `generatedPrefix` uses its scheme, first copy the generated values back to their Kubernetes references (`k8s://df-persona-key-<id>/id_ed25519`, `k8s://<fullname>-webhook-<name>/secret`), or accept new persona keys and new webhook secrets (D8).
   - Then remove `generatedPrefix`. Startup rejects a prefix whose scheme no store serves, so it must go first or together with the plugin entry.
   - Then remove the plugin entry. Credential references with its scheme fail as invalid until they are changed back to `k8s://`.

## Open Questions

None that change specs, approach or tasks. For the board, on the pull request: D2 (several stores at once, board revision of 2026-12-01), D8 (generated secrets go to the default store chosen by `generatedPrefix`), D6 (generated secrets bypass the cache by type), and the delivery in two pull requests (tasks.md, "Delivery").
