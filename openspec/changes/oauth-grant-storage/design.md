# Design: encrypted OAuth grants in PostgreSQL

## Context

See proposal.md, "Why". This change builds on three changes that must be implemented first:

- `secret-store-opaque-ref` (DF-50, change 1, archived): `SecretRef`, the four-operation `SecretStore` (`get`, `create_if_absent`, `replace`, `delete`), `random_hex_secret()` and the Kubernetes `delete`.
- `secret-store-plugins` (DF-51, change 2, ADR-0067, implemented and archived): routing by scheme, the read cache with its cached view `SecretStores::credentials` and uncached view `SecretStores::direct`, the **default secret store** (`secretStore.generatedPrefix`), and in `crates/df-core/src/secret_stores.rs` the enum `GeneratedSecrets { Kubernetes, Prefix(GeneratedPrefix) }` and the typed handle `DefaultSecretStore` (field `SecretStores::default_store`; `persona_key(id) -> (&dyn SecretStore, SecretRef)`; `for_tests(store, generated)` behind `test-util`). `GeneratedPrefix` is a reference without field, at most 512 bytes. `serve` builds `SecretStores` after connecting to the database (`dark-factory/src/main.rs`); `OrchestratorContext.secrets` is a `DefaultSecretStore`; `df_db::persona_keys` takes `&DefaultSecretStore`. The spec `secret-store`, "Generated secrets in the default store", names only persona keys; this change adds the data key.
- `forge-auth-modes` (change 4): the **credential kind** of a credential reference (`token`, `github-app`) and the seam `CredentialTokens` in `df_core::seams` ("the token for this credential now"; change 4 widens its `ForgeTokens` to it). This change adds the kind `oauth` and its implementation behind that seam. Change 4 is planned in parallel (DF-53); where this design states what it needs from change 4, change 4's proposal is updated to match.

Current state:

- No OAuth tables exist. `credential_refs` is shared by projects, model providers and MCP servers. Forges have no database row: a forge is a plugin entry `plugins.<name>` in the instance configuration.
- Every SQL query is in `df-db` (`AGENTS.md`, "Database access"). `df-db` already uses the `SecretStore` seam for persona signing keys (`persona_keys.rs`), the model for data keys here.
- Leader-only loops get an `is_leader` watch from the leader election in `dark-factory/src/sandbox.rs`, as `df_orchestrator::retention::Retention` does. Without a cluster (`--no-cluster`) there is no leader election.
- The control plane's instance Role (`deploy/helm/dark-factory/templates/rbac.yaml`) allows `get`, `create` and `update` on Secrets.
- `aes-gcm` 0.11 and `aead` 0.6 are in `Cargo.lock` as transitive dependencies; `chacha20poly1305` is not. `base64`, `getrandom`, `secrecy` and `reqwest` (rustls) are workspace dependencies.

## Goals / Non-Goals

**Goals:**

- A storage and refresh API for OAuth grants that changes 5 (Forgejo OAuth apps) and 6 (MCP OAuth) use without schema changes, apart from the registration management columns of change 6 (D1).
- One ownership model for forges and MCP servers: an OAuth client belongs to a credential reference.
- A wrong or missing data key stops the control plane at start, never silently.

**Non-Goals:**

Changes 5 (Forgejo OAuth applications; change 4 calls it backlog row "OAuth grant credentials for forges") and 6 (MCP OAuth) of the secret storage plan have no Kaneo key yet: backlog (proposed at archive) unless their tasks exist by then.

- Authorization flows, PKCE, dynamic client registration and Client ID Metadata Documents, UI to connect, re-connect or revoke: changes 5 and 6 of the secret storage plan.
- Managing a registration (RFC 7592 `registration_client_uri`, `registration_access_token`): change 6; D1 shows where the columns go.
- Checking that an `oauth` credential's resource matches the MCP server URL: change 6 (MCP server form).
- Revocation at the OAuth server (RFC 7009) when a grant is deleted: changes 5 and 6.
- An in-memory token cache for OAuth access tokens: rejected; the encrypted rows are the cache (change 4 keeps its in-memory cache for GitHub App tokens only).
- Metrics for refreshes: rejected for now; refresh failures are logged (D9).
- FIPS: backlog (proposed at archive), "FIPS build".

## Decisions

### D1: Schema

New migration `crates/df-db/migrations/<timestamp>_oauth_grants.sql` (timestamp after the migrations of changes 1 and 4 when implemented). `<sealed>` stands for the pattern `'^\$(xchacha20poly1305|aes-256-gcm)\$k=[1-9][0-9]{0,8}\$[A-Za-z0-9+/]+\$[A-Za-z0-9+/]+$'`.

```sql
-- Credential kind `oauth`. Column and constraint names are fixed by change 4 (its design D1).
-- An `oauth` credential reference has no secret reference: its client secret, if any, is on its OAuth client.
-- The replacement keeps every condition of change 4's `credential_refs_kind`.
ALTER TABLE credential_refs ALTER COLUMN secret_ref DROP NOT NULL;
ALTER TABLE credential_refs DROP CONSTRAINT credential_refs_kind,
    ADD CONSTRAINT credential_refs_kind CHECK (
        (kind = 'token' AND secret_ref IS NOT NULL
            AND github_app_id IS NULL AND github_installation_id IS NULL AND github_api_url IS NULL)
     OR (kind = 'github-app' AND secret_ref IS NOT NULL
            -- IS NOT NULL first, as change 4 has it: a comparison with NULL is NULL, and a CHECK accepts NULL.
            AND github_app_id IS NOT NULL AND github_installation_id IS NOT NULL AND github_api_url IS NOT NULL
            AND github_app_id > 0 AND github_installation_id > 0
            AND github_api_url ~ '^https?://' AND octet_length(github_api_url) <= 2048)
     OR (kind = 'oauth' AND secret_ref IS NULL
            AND github_app_id IS NULL AND github_installation_id IS NULL AND github_api_url IS NULL)),
    ADD CONSTRAINT credential_refs_id_kind UNIQUE (id, kind);

CREATE TABLE oauth_clients (
    id                  UUID PRIMARY KEY,
    credential_ref_id   UUID NOT NULL UNIQUE,
    credential_kind     TEXT NOT NULL DEFAULT 'oauth' CHECK (credential_kind = 'oauth'),
    client_id           TEXT NOT NULL CHECK (client_id <> '' AND octet_length(client_id) <= 2048),
    token_endpoint      TEXT NOT NULL
        CHECK (token_endpoint ~ '^https?://' AND octet_length(token_endpoint) <= 2048),
    -- RFC 8707 resource indicator, sent in token requests; NULL when the server needs none.
    resource            TEXT CHECK (resource ~ '^https?://[^#]*$' AND octet_length(resource) <= 2048),
    scopes              TEXT[] NOT NULL DEFAULT '{}',
    token_endpoint_auth TEXT NOT NULL,
    -- Client secret an operator provides: a secret reference.
    client_secret_ref   TEXT CHECK (octet_length(client_secret_ref) <= 1024),
    -- Client secret Dark Factory obtained by registration: sealed (D2).
    client_secret       TEXT CONSTRAINT oauth_clients_client_secret_sealed CHECK (client_secret ~ <sealed>),
    created_at          TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT oauth_clients_owner FOREIGN KEY (credential_ref_id, credential_kind)
        REFERENCES credential_refs (id, kind) ON DELETE CASCADE,
    CONSTRAINT oauth_clients_auth CHECK (
        (token_endpoint_auth IN ('client_secret_basic', 'client_secret_post')
            AND num_nonnulls(client_secret_ref, client_secret) = 1)
        OR (token_endpoint_auth = 'none' AND client_secret_ref IS NULL AND client_secret IS NULL))
);

CREATE TABLE oauth_grants (
    id              UUID PRIMARY KEY,
    oauth_client_id UUID NOT NULL REFERENCES oauth_clients(id) ON DELETE CASCADE,
    subject         TEXT NOT NULL CHECK (subject <> '' AND octet_length(subject) <= 512),
    access_token    TEXT NOT NULL CONSTRAINT oauth_grants_access_token_sealed CHECK (access_token ~ <sealed>),
    refresh_token   TEXT CONSTRAINT oauth_grants_refresh_token_sealed CHECK (refresh_token ~ <sealed>),
    -- When the current tokens were obtained; with expires_at it gives the lifetime (D8).
    obtained_at     TIMESTAMPTZ NOT NULL,
    expires_at      TIMESTAMPTZ NOT NULL,
    scopes          TEXT[] NOT NULL DEFAULT '{}',
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT oauth_grants_one_key CHECK (refresh_token IS NULL
        OR split_part(refresh_token, '$', 2) || split_part(refresh_token, '$', 3)
         = split_part(access_token, '$', 2) || split_part(access_token, '$', 3)),
    CONSTRAINT oauth_grants_lifetime CHECK (expires_at > obtained_at),
    CONSTRAINT oauth_grants_client_subject UNIQUE (oauth_client_id, subject)
);

CREATE INDEX oauth_grants_refresh_due ON oauth_grants (expires_at) WHERE refresh_token IS NOT NULL;
```

- **Owner is a credential reference** (requested in the planning of change 4). The composite foreign key `(credential_ref_id, credential_kind) → credential_refs (id, kind)` makes the database refuse an OAuth client on a `token` or `github-app` reference, without a trigger. A credential reference has at most one OAuth client. An `oauth` reference without one is "not connected" (the state between creating the credential and finishing the flow in changes 5 and 6, or after a discard, D7). Deleting the credential reference deletes its client and grants. Projects, model providers and MCP servers keep `RESTRICT` on their credential FKs, so a used credential cannot be deleted, as today. This replaces the board's "one nullable owner FK per owner kind" and removes the forge owner column that could not exist yet (forges have no table).
- **The rule by schema.** Sealed values exist in exactly three columns: `oauth_grants.access_token`, `refresh_token` and `oauth_clients.client_secret`. All three are values Dark Factory obtains through a flow. An operator-provided client secret has only a secret reference column. `df-db` has typed functions for clients and grants only; there is no "encrypt this value" store function. A new sealed column needs its own change and is listed in `df_db::sealed_columns` (D7).
- **Registered client secret** (OAuth 2.1 dynamic client registration returns `client_secret` for confidential clients). Exactly one of `client_secret_ref` and `client_secret` is set for `client_secret_basic`/`client_secret_post`; neither for `none` (public clients with PKCE, the usual case for registered MCP clients).
- **Resource** (RFC 8707). The MCP authorization specification (version 2025-11-25, "Resource Parameter Implementation") says the `resource` parameter "MUST be included in both authorization requests and token requests", identifies the MCP server by its canonical URI (no fragment), and is sent "regardless of whether authorization servers support it". A refresh is a token request, so it is stored on the client and sent in every refresh request when set. The same specification says authorization servers MUST rotate refresh tokens for public clients, which is why D8 refreshes a grant at most once under its row lock.
- **Client ID Metadata Documents.** The same specification prefers, in this order: a pre-registered client, a Client ID Metadata Document, dynamic client registration. A metadata document client ID is an `https` URL with a path, hosted by the client. So `client_id` allows 2048 bytes. Such a client may also authenticate with `private_key_jwt`; this change does not support it (the `oauth_clients_auth` CHECK lists `client_secret_basic`, `client_secret_post` and `none`). Change 6 adds it if needed, with the key in the secret store.
- **Room for registration management** (RFC 7592). Change 6 adds `registration_client_uri TEXT` and `registration_access_token TEXT CHECK (… ~ <sealed>)` with a both-or-neither CHECK, and adds the column to `sealed_columns`. Nothing in this change prevents it. Not added now: no code would write or read them, and an empty column is not tested.
- **FK name.** `oauth_grants.oauth_client_id`, because `oauth_clients.client_id` is the OAuth client ID string.
- **Subject** is the identity the grant belongs to. This change uses `instance` for the one grant behind an `oauth` credential (D6); per-user subjects are for later changes. Opaque otherwise.
- **Refresh token optional.** Some servers issue none. A grant without one is used until it expires or is rejected, then needs a new authorization.

### D2: Sealed value format

```
$<algorithm>$k=<key id>$<nonce>$<ciphertext>
```

- `algorithm`: `xchacha20poly1305` or `aes-256-gcm`. `key id`: 1 to 999999999, no leading zero. `nonce`: 24 bytes (XChaCha20-Poly1305) or 12 bytes (AES-256-GCM), random per value from `getrandom`. `ciphertext`: ciphertext with the 16-byte tag. Both base64, standard alphabet, no padding (as in PHC strings).
- The **header** is `$<algorithm>$k=<key id>`.
- Parsing is strict: exactly five `$`-separated parts with an empty first part, the known algorithm, the nonce length of that algorithm, ciphertext at least 16 bytes, at most 64 KiB in total. Anything else is `SealError::Malformed` (no input in the message).

New module `crates/df-core/src/sealed.rs` (pure, no I/O):

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Algorithm { #[serde(rename = "xchacha20poly1305")] XChaCha20Poly1305, #[serde(rename = "aes-256-gcm")] Aes256Gcm }

/// 1..=999_999_999.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct KeyId(NonZeroU32);

/// 32 key bytes; Debug shows id and algorithm only; zeroized on drop.
pub struct DataKey { id: KeyId, algorithm: Algorithm, bytes: SecretBox<[u8; 32]> }

/// Where a value belongs: the associated data (D3). Parts must not contain NUL.
pub struct Place<'a> { pub table: &'a str, pub key: &'a [&'a str], pub column: &'a str }

pub struct Header { pub algorithm: Algorithm, pub key_id: KeyId }

impl DataKey {
    pub fn from_hex(id: KeyId, algorithm: Algorithm, hex: &SecretString) -> Result<Self, SealError>;
    pub fn seal(&self, place: &Place<'_>, plaintext: &SecretString) -> Result<String, SealError>;
    pub fn open(&self, place: &Place<'_>, sealed: &str) -> Result<SecretString, SealError>;
}
pub fn header(sealed: &str) -> Result<Header, SealError>;
```

`open` fails with `SealError::WrongKey` when the header names another key ID or algorithm, and `SealError::Unreadable` when authentication fails. Error messages never contain the sealed text or plaintext.

Crates: `chacha20poly1305` (new workspace dependency, `XChaCha20Poly1305`) and `aes-gcm` (`Aes256Gcm`), both RustCrypto on `aead` 0.6, default features off except what `encrypt`/`decrypt` with `alloc` needs. Versions are chosen when implemented (skill `rust`).

Alternatives: `ring` (no XChaCha20), `aws-lc-rs` (the FIPS follow-up; a C build for a few columns now), a binary `bytea` column (not self-describing in SQL, no CHECK on the format).

### D3: Associated data

```
<header> NUL <table> NUL <key part> [NUL <key part>…] NUL <column>
```

| Column | Key parts |
|---|---|
| `oauth_grants.access_token`, `refresh_token` | `oauth_client_id` (lowercase hyphenated UUID), `subject` |
| `oauth_clients.client_secret` | `oauth_clients.id` |

PostgreSQL `text` cannot hold NUL, so the parts cannot run into each other. `seal` and `open` return `SealError::Malformed` (no panic) if a part passed in contains NUL, because `subject` will come from the flows of later changes. Effects:

- Copying a sealed access token into the refresh token column, or into the grant of another client or subject, fails to open.
- Changing `xchacha20poly1305` to `aes-256-gcm` or `k=1` to `k=2` in the header fails to open, even with the right key bytes.
- **The grant ID never changes.** The grant is bound to `(oauth_client_id, subject)`, which is unique, not to its row ID. Storing a grant again for the same pair is `INSERT … ON CONFLICT (oauth_client_id, subject) DO UPDATE SET access_token = …, refresh_token = …, …` and keeps `id`, so references to a grant stay valid. (Requested in the planning of change 4; the first version of this design changed the ID on every store.)
- **Threat model.** The encryption protects tokens and registered client secrets against readers of the database and its backups. It does not protect against a database **writer**: such a writer could put back an older sealed token, or change `oauth_clients.token_endpoint` so that the next refresh sends the decrypted refresh token and client secret to their server. Binding the endpoint into the associated data would not stop a writer either (they can change every other configuration row of the instance, for example forge routes and credential references). This is accepted and stated in ADR-0066; write access to the database is equal to control of the instance.

### D4: Configuration `dataKey`

```yaml
dataKey:
  id: 1                         # key ID for new writes; default 1
  algorithm: xchacha20poly1305  # or aes-256-gcm; default xchacha20poly1305
  discardUnreadable: []         # key IDs whose sealed values may be discarded at start (D7)
```

`df_core::config::DataKeyConfig { id: KeyId, algorithm: Algorithm, discard_unreadable: Vec<KeyId> }`, `deny_unknown_fields`, in `InstanceConfig` as `data_key` with `#[serde(default)]`. An unknown algorithm or a key ID of 0 fails parsing naming `dataKey`.

- **Two algorithms** are a board decision (XChaCha20-Poly1305 as default, AES-256-GCM as the choice for operators who require AES; the FIPS-validated build is a separate follow-up). The review of DF-58 (M6) proposed shipping one; kept as decided.
- **One key per algorithm.** At start, the control plane refuses to start if any key ID in use appears with two algorithms, or if key `id` is in use with another algorithm than `algorithm`: `` `dataKey`: key ID 1 is used with xchacha20poly1305; a new algorithm needs a new `dataKey.id` ``. `DataKeys` records the algorithm of each key ID it has checked or created; `for_header` returns `WrongKey` for a header whose algorithm differs, so key bytes are never used with two algorithms.
- **New writes** (store, refresh, registration) seal with key `id`. **Rotation**: set a new `id` (and optionally a new `algorithm`). Older rows move to the new key when written next: every refresh rewrites the grant's tokens, and re-seals the client's registered `client_secret` in the same transaction when its key is not the current one. Grants without refresh token (or with `NO_EXPIRY`) stay on their key until they are connected again. Old data keys must stay until no sealed value uses their key ID (the docs show the query).
- No background re-encryption (board decision, ADR-0066).

### D5: Data keys

A data key is a generated secret, so it lives in the **default secret store**, by the rule of the spec `secret-store`, "Generated secrets in the default store" (this change extends that requirement):

| `secretStore.generatedPrefix` | Secret reference of key ID `n` |
|---|---|
| unset (Kubernetes store) | `k8s://df-db-key-<n>/key` |
| set, for example `bao://secret/dark-factory` | `<prefix>/df-db-key-<n>`, for example `bao://secret/dark-factory/df-db-key-1` (no field; the plugin's default field applies) |

The value is `random_hex_secret()` (change 1: 32 bytes from `getrandom`, hex, 64 characters). Reading a value that is not 64 hex characters fails, naming the reference.

The types in `crates/df-core/src/secret_stores.rs` get the data key next to the persona key, with the same shape:

```rust
impl GeneratedSecrets {
    /// Kubernetes: `k8s://df-db-key-<id>/key`. Prefix: `<scheme>://<path>/df-db-key-<id>`,
    /// built like `persona_key` from the checked `GeneratedPrefix`.
    pub fn data_key(&self, id: KeyId) -> SecretRef;
}
impl DefaultSecretStore {
    /// The store (uncached view) and the reference of data key `id`.
    pub fn data_key(&self, id: KeyId) -> (&dyn SecretStore, SecretRef);
}
```

With a prefix of at most 512 bytes and a key ID of at most 9 digits, the reference stays within the grammar's 1024 bytes, so `data_key` can `expect` a valid reference like `persona_key` does.

New module `crates/df-db/src/data_keys.rs`:

```rust
pub struct DataKeys { store: DefaultSecretStore, config: DataKeyConfig, keys: RwLock<BTreeMap<KeyId, DataKey>> }

impl DataKeys {
    /// The start-up check (D7). Returns the keys of every key ID in use.
    pub async fn check(pool: &PgPool, store: &DefaultSecretStore, config: DataKeyConfig) -> Result<Self, DataKeyError>;
    /// The key for new writes: loaded; else `get` when sealed values with key `id` exist,
    /// `create_if_absent` when none do (first write, also after a key change).
    pub async fn current(&self) -> Result<DataKey, DataKeyError>;
    /// The key a sealed value names: loaded, else `get`.
    pub async fn for_header(&self, header: &Header) -> Result<DataKey, DataKeyError>;
}
```

- **Never cached.** Every data key operation (`get` in the check and in `for_header`, `create_if_absent` in `current` after a key change, `delete` in the discard) goes through `DefaultSecretStore::data_key`, which hands out the uncached view only. `DataKeys` holds a `DefaultSecretStore`, never `SecretStores::credentials`, so a cached read cannot reach it without a compile error (the same guard `persona_keys` uses). Writes through the uncached view also drop the affected entries of the read cache on this replica (`secret_cache.rs`). Why it matters: after a discard on replica A, a cached read on replica B could still return the old key for one TTL and seal new rows with it.
- `DataKeys` keeps the keys it has read in its own map for the life of the process. That is not the read cache: a key with a given ID never changes while rows use it (`create_if_absent` never overwrites, and a discard happens only at start).
- The current key is created lazily at the first write. A control plane with no sealed values never calls the secret store for data keys, so `--no-cluster` and every existing test keep working.
- Two replicas that create the first key at once converge through `create_if_absent` (it returns the stored value). The default store must support `create-if-absent`: a plugin that answers `unsupported` (WIT `darkfactory:secret-store@0.1.0`) fails the first write with a `Backend` error naming the reference, as it already fails persona keys.
- With a store plugin, one secret store operation can take up to 4 × `callTimeoutSeconds` + 3 s with retries (`docs/content/operations/secret-stores.md`, "Calls, errors and worst-case time"). The start-up check makes one `get` per key ID in use, normally one or two.
- When sealed values already use the current key ID, `check` and `current` load it with `get`, never with `create_if_absent`: a lost key must not be replaced by a new one while rows still need the old one. `current` checks this with one `EXISTS` query per sealed column the first time it needs the key, so a replica that started before any row existed cannot create a second key under a used ID later.
- Kubernetes store: labels of the built-in store (change 1, D4); the Secret is named `df-db-key-<n>`; one instance per namespace (`docs/content/operations/multiple-instances.md`), so names do not collide. Plugin store: the operator gives each instance its own `generatedPrefix`.
- **Changing the default store** (setting, changing or removing `generatedPrefix`) changes the reference of every data key. The start-up check then finds no key at the new reference and refuses to start, as for a lost key (D7). The operator copies each `df-db-key-<n>` to the new reference before the change (recommended, as for persona keys), or discards (D7). `docs/content/operations/secret-stores.md` ("Change the default store", "Roll a plugin back", "Backup") and the new OAuth page say so.

### D6: `CredentialTokens` for `oauth` credentials

The seam is defined in `df_core::seams` by change 4 (its design D2, on branch `factory/task/DF-53`):

```rust
pub struct CredentialToken { value, expires_at: Option<Timestamp>, git_username: Option<&'static str>, bot_login: Option<String> }
trait CredentialTokens {
    async fn token(&self, credential: &CredentialRef) -> Result<CredentialToken, CredentialTokenError>;
    async fn reject(&self, credential: &CredentialRef, rejected: &SecretString);   // returns nothing
}
enum CredentialTokenError { Secret { .. }, Invalid { .. }, Mint { credential, reason, retry: Option<MintRetry> } }
enum MintRetry { RateLimited { retry_after_seconds: Option<u32> }, Unavailable { retry_after_seconds: Option<u32> } }   // as built by change 4; this change sets None
```

Change 4's `CredentialRef` carries the kind (`CredentialKind::Token`, `GitHubApp`; this change adds `OAuth`, with no secret reference; D1). `CredentialKind::secret_ref()` and `CredentialRef::secret_ref()` therefore return `Option<&SecretRef>` (`None` for `OAuth`).

`df_orchestrator::oauth::OAuthGrants` (needs `PgPool`, `reqwest`, the data keys, `network.allowPlainHttp`, and the cached view `SecretStores::credentials` for operator-provided client secrets, which are credentials like any other) implements `CredentialTokens` for `OAuth` credentials. It looks up the credential's OAuth client and its grant with subject `instance`:

- `token` returns `CredentialToken { value: <access token>, expires_at: Some(expires_at), git_username: None, bot_login: None }`. `expires_at` is always `Some`, also for `NO_EXPIRY`: change 4's plugin host calls `reject` after a `401` only for tokens with an expiry, so an access token without expiry must still reach `refresh_rejected`. `git_username` and `bot_login` stay `None` until change 5 needs them for Forgejo.
- `reject(credential, rejected)` calls `refresh_rejected` and returns nothing, as change 4 defines it. An error is logged at `warn` (grant, client, error kind) and dropped; the caller's next `token` reports the state, for example `NotConnected` after an `invalid_grant` deleted the grant.
- Error mapping to `CredentialTokenError`:

| `OAuthError` | `CredentialTokenError` |
|---|---|
| `Refresh` after a timeout, a connection error or HTTP `5xx` | `Mint { retry: Some(Unavailable) }` |
| `Refresh` after HTTP `429` | `Mint { retry: Some(RateLimited) }` |
| `Refresh` for any other reason, `Expired`, `ReauthorizationNeeded`, `Unreadable` | `Mint { retry: None }` (needs a person: connect again) |
| `PlainHttpRefused` (D8), when no unexpired stored token stands in | `Invalid` naming `network.allowPlainHttp` |
| client secret from the secret store fails | `Secret` |
| no OAuth client or no grant | `NotConnected` (new variant, as change 4 D2 foresees) |

`reason` is fixed text plus the HTTP status, never a token or a response body.

`dark-factory serve` combines the implementations by kind in change 4's `CredentialTokensByKind` (`token` and `github-app` to change 4's `HostCredentialTokens`, `oauth` to `OAuthGrants`) and passes the one `Arc<dyn CredentialTokens>` to the plugin host and the gateway snapshot. No consumer accepts `oauth` credentials yet: changes 5 and 6 allow them for projects and MCP servers.

```rust
impl OAuthGrants {
    /// A token valid for at least the renewal margin; refreshes first when it is due.
    pub async fn access_token(&self, grant: GrantId) -> Result<AccessToken, OAuthError>;
    /// After an upstream rejected `rejected`: refreshes only if the stored access token is still `rejected`.
    pub async fn refresh_rejected(&self, grant: GrantId, rejected: &SecretString) -> Result<AccessToken, OAuthError>;
    /// Refreshes one grant if it is due by the sweep margin; used by the sweep (D9).
    pub async fn refresh_if_due(&self, grant: GrantId, now: Timestamp) -> Result<(), OAuthError>;
}
```

No in-memory cache: the encrypted row is the cache. A use reads one row and decrypts it; that is cheap next to the upstream request it serves.

### D7: Start-up check and discard

`serve` runs `DataKeys::check(&pool, &secrets.default_store, config)` right after `secret_store::build` (which already runs after the database connection in `dark-factory/src/main.rs`), before it serves requests or starts runs. Every secret store call below goes through `DefaultSecretStore::data_key` (D5), never through the cached view. `df_db::sealed_columns` lists the sealed columns (`oauth_grants.access_token`, `oauth_clients.client_secret`; `refresh_token` shares the access token's header by CHECK). In one transaction that holds `pg_advisory_xact_lock(<constant for data keys>)`, so replicas check one after the other:

0. Before any query: `dataKey.id` listed in `dataKey.discardUnreadable` refuses to start (`` `dataKey.id` 1 is listed in `dataKey.discardUnreadable`; a discarded key ID is never used again, set a new `dataKey.id` ``). A discarded key ID is never reused, so a pod that still holds the old key (a `RollingUpdate` starts the new pod while the old one runs) cannot seal under the same ID as the new key. Its later writes under the old ID fail the next check as that ID, separately.
1. For each sealed column: `SELECT split_part(col,'$',2), split_part(col,'$',3), count(*) … WHERE col IS NOT NULL GROUP BY 1, 2`. Nothing in use ends the check.
2. A key ID in use with two algorithms, or key `id` in use with another algorithm than configured: refuse (D4).
3. For each key ID in use: `get` its key. `NotFound` or a malformed value marks the key ID **unreadable**. Any other store error (`Backend`, for example a store plugin that is down, or `InvalidReference`) refuses to start naming the reference and the error, and never counts as unreadable: a store outage must not lead to a discard. Otherwise open up to 5 values of that key ID across the sealed columns, newest `updated_at` first. The first success marks it readable. If all fail, it is unreadable.
4. An unreadable key ID listed in `dataKey.discardUnreadable`: `delete` its data key in the default secret store, then, in the transaction, delete the grants sealed with it and the OAuth clients whose `client_secret` is sealed with it (their grants go with them; their `oauth` credential references stay, not connected). Log `warn` with key ID and the numbers. An unreadable key ID not listed: refuse to start with an error naming each unreadable key ID, its number of grants and clients, its secret reference, and both ways out: restore the data key at that reference, or add the key ID to `dataKey.discardUnreadable`.
5. A listed key ID that is readable or not in use: nothing is deleted.
6. While `dataKey.discardUnreadable` is not empty, every start logs one `warn` naming the listed key IDs and saying to remove the setting.

- **Why this order in step 4**: the data key goes first. If the `delete` fails (no RBAC, or a store plugin that refuses it), the control plane stops with nothing changed. If the commit fails after the `delete`, the next start finds the rows without a key and discards again.
- **Not safe to leave set.** Discard happens only for a key ID that fails the check, so good grants with a readable key are never deleted. But a listed key ID that becomes unreadable later is discarded without asking: after a later loss of that key, and also after a change of the default secret store without copying the keys (D5), where the intact key still sits in the old store. Hence the `warn` at every start (step 6), and the docs say: remove the setting right after the discard, and before changing `secretStore.generatedPrefix`.
- **Continue with a new key.** The operator sets a new `dataKey.id` together with the discard (step 0 enforces it). The next write creates the new key through `create_if_absent`. The discarded ID stays listed until the operator removes the setting; it is not used again.
- A single value that does not open later (for example a corrupted row) does not stop anything: reading it fails with `OAuthError::Unreadable` for that grant or client, and changes 5 and 6 show "connect again".
- This is the first caller of `SecretStore::delete`.

Alternative admin path: a CLI subcommand `dark-factory discard-oauth-grants --key-id <n>`. Rejected: it needs the control plane's configuration, database password and service account in a one-off pod while the Deployment cannot start; a Helm value reaches all of them with `helm upgrade`.

### D8: Refresh and renewal margin

**Renewal margin** (requested in the planning of change 4, one margin for all credential kinds): a token is refreshed before it is handed out when it is inside the margin, so it normally stays valid for at least 10 more minutes, because the gateway snapshot is rebuilt at most every 60 s and Git operations take time. When no refresh is possible (no refresh token, or the refresh failed), a token that has not expired is still handed out (steps 3 and 4 below).

- Lifetime = `expires_at − obtained_at` (`oauth_grants_lifetime` keeps it positive).
- **Due on use** = `!is_fresh(obtained_at, expires_at, now)`, change 4's helper in `df-core` (`renewal_margin` = min(10 min, lifetime / 2); fresh while `expires_at − now > margin`). The same code for every kind, so the boundary is the same.
- **Due for the sweep**: the same rule with a 15-minute cap, written once in the D9 query (SQL cannot call the Rust helper). A unit test compares the query with `is_fresh` for a 15-minute cap at a few boundary values.
- The cap at half the lifetime keeps short-lived tokens (for example 10 minutes) from being refreshed on every use.

`access_token`, in one transaction:

1. Read the grant. Not due: return the stored token (no lock, no endpoint call).
2. Due: `SELECT … FOR UPDATE`. Not due any more (another replica refreshed it): return the stored token. The lock wait times out (`lock_timeout`, below): return the token read in step 1 if it has not expired, else the `Refresh` error (retry `Unavailable`).
3. No refresh token: if not yet expired, return the stored token; else `OAuthError::Expired` (connect again).
4. Refresh (below). Success: return the new token. `invalid_grant`: the grant is deleted, `ReauthorizationNeeded`. Any other failure: if the stored token has not expired, log `warn` and return it; else return the `Refresh` error.

`refresh_rejected(grant, rejected)`, in one transaction (requested in the planning of change 4):

1. `SELECT … FOR UPDATE`; decrypt the stored access token.
2. It differs from `rejected` (constant-time comparison): another replica already refreshed; return the stored token.
3. It equals `rejected`: without refresh token, `ReauthorizationNeeded` (the grant stays; a `401` alone is not proof that it is dead). With refresh token, refresh now, regardless of `expires_at`.

So several replicas that see the same `401` refresh once, which matters for servers that rotate refresh tokens.

Refresh:

0. **Plain HTTP**: a `token_endpoint` with `http://` is refused before any request unless `network.allowPlainHttp` is set (the same switch that admits plain HTTP for forge plugins, secret store plugins and change 4's GitHub App minter). `OAuthError::PlainHttpRefused` names the OAuth client and `network.allowPlainHttp`. It is a failed refresh like any other (step 4 of `access_token`): a stored token that has not expired is still returned, with the `warn` log naming the setting; an expired one gives the error. The refresh token and client secret never travel in clear text by a typo. The database CHECK still accepts `http://`, because the switch is instance configuration, not data.
1. Load the client; get the client secret: `SecretStore::get(client_secret_ref)` through the cached view, or open `client_secret`. A registered `client_secret` sealed with an older key is re-sealed with the current key in the same transaction (D4, rotation).
2. POST to the token endpoint: `grant_type=refresh_token`, `refresh_token`, `resource` when the client has one, client authentication by `token_endpoint_auth` (`client_secret_basic`: HTTP Basic with form-encoded ID and secret, RFC 6749 §2.3.1; `client_secret_post`: both in the body; `none`: `client_id` in the body). No `scope` parameter: the server keeps the granted scopes.
3. Success: seal the new access token, and the new refresh token or else the old one, with the **current** key (rows move to it); set `obtained_at = now`, `expires_at`, `scopes` (the response's `scope` split on spaces, else unchanged), `updated_at`; commit.
4. `400` with `error=invalid_grant`: delete the grant, commit. Other failures: roll back; the row stays and the next use or sweep tries again.

Token responses (RFC 6749 §5.1):

- `access_token` required, 1 to 16 KiB. `token_type` must be `bearer` (any case). `refresh_token` optional, at most 16 KiB. `expires_in` optional, at most 10 years in seconds; a value below 60 counts as 60, so a grant is not due on every use and `expires_at > obtained_at` holds.
- **No `expires_in`**: the token has no known lifetime. `expires_at` is set to `9999-01-01T00:00:00Z` (`NO_EXPIRY`); it is never due. A `401` from the upstream reaches `refresh_rejected`, which refreshes it if it has a refresh token. (`expires_at` stays `NOT NULL` as the board decided; see Open Questions.)

HTTP client: `reqwest` (rustls), timeout 10 seconds, no redirects, response body at most 64 KiB, `Accept: application/json`. The row lock is held during the call (at most the timeout); concurrent users of the same grant wait instead of refreshing twice. Each waiter holds a pooled database connection while it waits, so `access_token` and `refresh_rejected` set `SET LOCAL lock_timeout = '12s'`: a waiter gives up after the HTTP timeout plus a margin instead of holding a connection longer, and then behaves as after a failed refresh: the token it read before is returned if it has not expired, else `Refresh` (retry `Unavailable`). `refresh_rejected` has no usable token to fall back to (the stored one was rejected), so its waiter fails as `Refresh` (retry `Unavailable`).

Errors and logs never contain a token, a client secret or a response body. `TokenEndpointError` carries the HTTP status and, from an error response, the `error` code only if it matches `[a-z_]{1,64}`.

`df_db::oauth_grants::store(tx, keys, client, subject, TokenSet)` for new grants (changes 5 and 6) uses the D3 upsert, sealed with the current key. `df_db::oauth_clients::create` takes the client secret as an enum `ClientSecret::{None, Reference(SecretRef), Registered(SecretString)}` and seals a registered one.

Alternative: the `oauth2` crate. It needs `chrono` (RUSTSEC ignore in `deny.toml`) and wraps a single form POST.

### D9: Sweep

`df_orchestrator::oauth::RefreshSweep::run(is_leader, stop)`, like `Retention`: every 60 seconds while leader, `df_db::oauth_grants::refresh_due(pool, now, limit 100)`:

```sql
WHERE refresh_token IS NOT NULL
  AND expires_at < $now + interval '15 minutes'               -- uses the partial index
  AND expires_at - LEAST(interval '15 minutes', (expires_at - obtained_at) / 2) < $now
ORDER BY expires_at LIMIT 100
```

then `refresh_if_due` for each, one after the other. Failures are logged at `warn` with grant ID, OAuth client ID and error kind, and do not stop the sweep. Without a cluster (no leader election) the sweep does not run; refresh on use still works.

### D10: Credential list

The credential form does not offer the kind `oauth`: changes 5 and 6 create such references through their "Connect" step. The credentials list must still render them: the row shows the name, the kind "OAuth" and the client's full resource URL, or the host of its token endpoint when it has no resource, or "not connected" without a client. Pickers of projects, model providers and MCP servers do not offer `oauth` references until changes 5 and 6. Nothing edits such a reference in the form either: its edit route answers "not found", and saving it as another kind is refused ("This credential reference is connected through OAuth; its kind cannot change."), because a kind change would drop its client and grants. `CredentialKindName::is_connected_by_flow` names this rule once.

### D11: Helm

- Values `dataKey.id` (integer, default 1), `dataKey.algorithm` (enum, default `xchacha20poly1305`), `dataKey.discardUnreadable` (list of integers, default `[]`), with schema; `configmap.yaml` renders the `dataKey` section into the instance configuration.
- `rbac.yaml`: the Secret rule becomes `create`, `update`, `delete`. Like `create`, `delete` cannot be limited by name: Kubernetes `resourceNames` has no patterns. The comment names its use (discarded data keys). The Kubernetes store is always active (change 2), and the Kubernetes store is the default store unless `generatedPrefix` is set, so the verb is granted always, like `create` (change 2 leaves the Secret permissions to this change). With a plugin as default store, the plugin's own `delete` and its backend permissions apply instead. Startup RBAC checks (`df-k8s`) do not check `delete`: it is needed only for a discard, which reports the error itself.
- The `Least-privilege RBAC` requirement is out of date today (it says `create` only while a plugin generates a webhook secret; the chart has granted `create` and `update` always since persona signing keys). The modified requirement states what the chart grants.

## Risks / Trade-offs

- [Database restored without the data keys] → all grants and registered client secrets unreadable, start refused with a message naming the way out; users connect again. Docs (backup page): a database backup without the data key in the default secret store loses all OAuth grants; back up `df-db-key-*` there together with the database.
- [Discard while an old pod still runs] → a pod that started earlier keeps key `n` in memory (D5), and a `helm upgrade` with `RollingUpdate` starts the new pod while the old one runs, even at one replica. Because a discarded ID is never reused (D7, step 0), the new pod writes under the new `dataKey.id`; rows the old pod writes under `n` until it stops fail the next check as key `n` and are discarded again while `n` is listed. At most the grants written in that overlap are lost.
- [Default secret store changed without copying the data keys] → the start-up check refuses to start, naming the new reference (D5); copy the keys, or discard.
- [A default store plugin is down at start while sealed values exist] → the check cannot read the key and refuses to start, naming the store error. Unlike a lost key, this is never discarded, even when the key ID is in `discardUnreadable` (D7, step 3); the operator waits for the store or fixes it. An instance without sealed values starts without the store (D5).
- [`discardUnreadable` left set] → values of a listed key ID are discarded without asking after a later loss of that key or a change of the default secret store without copying (D7, "Not safe to leave set"); the log warns at every start while the list is not empty, and the docs say to remove it right after use and before changing `secretStore.generatedPrefix`.
- [Random nonces with AES-256-GCM] → safe up to about 2³² values per key; at two values per refresh per hour, 1,000 grants use 1.8 × 10⁷ per year. XChaCha20-Poly1305 (default) has 192-bit nonces. Docs advise a new key ID per year for AES-256-GCM.
- [Row lock held during an HTTP call] → at most 10 seconds per refresh; only users of the same grant wait, but each waiter holds a pooled connection. `lock_timeout` 12 s bounds the wait (D8); a burst on one `oauth` credential can still use several connections for that long.
- [A database writer redirects the token endpoint] → accepted (D3, threat model; ADR-0066): write access to the database is control of the instance.
- [Token endpoint is a URL from the database, called by the control plane directly] → written by board members or by the flows of changes 5 and 6; change 6 must check endpoints learned from server metadata (private addresses) before storing them.
- [A grant that keeps failing to refresh for other reasons than `invalid_grant`] → retried every minute by the sweep and logged each time; the stored token is used while it is valid.
- [Change 4 and this change both edit the credential kind] → this change's migration runs after change 4's and replaces `credential_refs_kind` keeping all of change 4's conditions (D1); D6 follows change 4's seam as it stands on its branch. Task 1.2 checks both again against what change 4 built.
- [`delete` on all Secrets of the instance namespace] → the control plane can already replace any of them (`update`); `delete` adds the loss of a Secret, not access to values.

## Migration Plan

1. `migrate` creates the two tables (empty), adds the kind `oauth` and makes `credential_refs.secret_ref` nullable for it. Existing references are `token` or `github-app` and keep their secret reference.
2. The new control plane starts with no sealed values: the check passes without the secret store. The first sealed write creates data key 1 in the default secret store (`k8s://df-db-key-1/key` or `<generatedPrefix>/df-db-key-1`).
3. The chart's Role adds `delete`.
4. Rollback: the old image ignores the new tables; no `oauth` reference exists before changes 5 and 6. PRE MVP, no down migration.

## Open Questions

Recorded for the board on the pull request; none changes specs, approach or tasks:

- `expires_at NOT NULL` with the `NO_EXPIRY` sentinel for tokens without `expires_in` (D8). Alternative: allow `NULL` for "no known expiry".
- `token_endpoint_auth`, `resource` and the two client secret columns are additions to the board's column list (D1).
- A discard now needs a new `dataKey.id` (D7, step 0, from review DF-58 M3). This keeps the board's decision that the discard path deletes the key; it only forbids reusing the discarded ID.
