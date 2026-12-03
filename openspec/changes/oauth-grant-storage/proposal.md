# Proposal: encrypted OAuth grants in PostgreSQL

## Why

Forgejo OAuth apps and MCP servers with OAuth (changes 5 and 6 of the secret storage plan) need **OAuth grants** that Dark Factory refreshes itself, often every hour. A secret store is made for values an operator provides, not for tokens that change on every refresh. This change stores OAuth grants encrypted in PostgreSQL, with refresh, on top of the backend-neutral secret store of `secret-store-opaque-ref` (DF-50, change 1) and the credential kinds of `forge-auth-modes` (change 4). It is change 3 of 6.

## What Changes

- **The rule** (ADR-0066): the database holds only credentials Dark Factory obtains through a flow and refreshes or keeps itself: OAuth grants and client secrets from dynamic client registration. If they are lost, a human connects again in the UI. Credentials an operator provides (personal access tokens, OAuth client secrets typed in by an operator, the GitHub App private key, webhook secrets, the data key) stay in the secret store. The schema enforces it: no generic "store any secret" table or function.
- New credential kind `oauth` (the kinds come from change 4): an `oauth` credential reference has no secret reference and owns at most one **OAuth client**. Projects, MCP servers and model providers keep choosing a credential; none accepts `oauth` yet (changes 5 and 6).
- New tables `oauth_clients` (owned by a credential reference, with RFC 8707 `resource`, client authentication, and the client secret as a secret reference or, when registered, encrypted) and `oauth_grants` (one per OAuth client and subject, encrypted tokens) (design D1). Queries only in `df-db`.
- Encrypted values use a self-describing string `$<algorithm>$k=<key id>$<nonce>$<ciphertext>`, bound by associated data to algorithm, key ID, table, the grant's OAuth client and subject (or the client's row ID) and column (D2, D3). A grant keeps its ID when it is stored again. A `CHECK` constraint rejects anything else, so no plaintext can be written.
- Algorithms `xchacha20poly1305` (default) and `aes-256-gcm`, chosen in the new instance configuration section `dataKey` (`id`, `algorithm`, `discardUnreadable`) (D4). New writes use the configured key; rows move to it when written next.
- **Data key**: 32 random bytes the control plane generates and stores with `create_if_absent` in the **default secret store** of `secret-store-plugins` (change 2): `k8s://df-db-key-<id>/key` with the Kubernetes store, `<secretStore.generatedPrefix>/df-db-key-<id>` otherwise. Every data key read and write goes through the uncached `DefaultSecretStore` (new method `data_key(id)`), never through the read cache (D5).
- **Start-up check**: for each key ID in use, decrypt a few values; if none decrypts, the control plane does not start. Listing a key ID in `dataKey.discardUnreadable` discards its grants, registered clients and data key instead, so the control plane can start with a new key under a new `dataKey.id`; a discarded key ID is never used again (D7). A store outage never leads to a discard. This is the first caller of the secret store's `delete`.
- **Tokens through the `CredentialTokens` seam** of change 4: `oauth` credentials get their token from this change's implementation; the binary wires it in (D6). The encrypted rows are the cache.
- **Refresh**: one renewal margin for all credential kinds (change 4's helper): a token inside 10 minutes of expiry (at most half its lifetime) is refreshed before it is handed out. Refresh on use below that margin, a leader-only sweep every minute below 15 minutes, both under a row lock. After an upstream `401`, a conditional forced refresh runs only if the stored token is still the rejected one. A rejected refresh token (`invalid_grant`) deletes the grant. A plain-HTTP token endpoint is refused unless `network.allowPlainHttp` is set (D8, D9).
- Credentials list shows `oauth` references (D10). Helm: values `dataKey.id`, `dataKey.algorithm`, `dataKey.discardUnreadable`; the control plane's instance Role gets `delete` on Secrets (D11).
- Docs: a database backup without the data key in the default secret store loses all OAuth grants. Changing the default secret store needs the data keys copied first, as for persona keys.

## Capabilities

### New Capabilities

- `oauth-grants`: what the database may hold, OAuth clients and grants, the encrypted value format, data keys and their start-up check, discard, token renewal and refresh.

### Modified Capabilities

- `helm-deployment`: `Least-privilege RBAC` (Secret `create`, `update` and now `delete` in the instance namespace) and new data key values.
- `configuration-management`: the credentials list shows `oauth` credential references; the form does not create them.
- `secret-store`: `Generated secrets in the default store` names the data key next to the persona signing key.

## Out of scope

The first four items are changes 5 and 6 of the secret storage plan. They have no Kaneo key yet: backlog (proposed at archive) unless their tasks exist by then.

- The authorization flow (redirect, PKCE, callback), dynamic client registration and Client ID Metadata Documents, UI to connect, re-connect or revoke: changes 5 (Forgejo OAuth apps) and 6 (MCP OAuth) of the secret storage plan.
- Managing a registration (RFC 7592 `registration_client_uri`, `registration_access_token`): change 6; design D1 shows where the columns go.
- Checking that an MCP server's `oauth` credential has the server's URL as resource: change 6.
- Accepting `oauth` credentials for projects and MCP servers: changes 5 and 6.
- A FIPS build (`aws-lc-rs` with `fips` for the whole binary, including `rustls`): backlog (proposed at archive), "FIPS build".
- A background job that re-encrypts rows after a key change: rejected (board decision; refresh rewrites rows).
- A table of data keys or a stored key fingerprint: rejected (ADR-0066).
- An in-memory cache for OAuth access tokens: rejected; the encrypted rows are the cache.
- TD-17 (tool-call timeouts and drain budgets): the change only adds wiring to `crates/dark-factory/src/main.rs` (start-up check, `OAuthGrants`, refresh sweep); tool-call timeouts and drain budgets in `df-agent-channel` are unrelated.
## Impact

- **Code**: `df-core` (new `sealed` module; config section `dataKey`; `CredentialKind::OAuth` in `seams.rs`; `data_key(id)` on `GeneratedSecrets` and `DefaultSecretStore`), `df-db` (migration, new modules `oauth_clients`, `oauth_grants`, `data_keys`, `catalog.rs` for the kind, `.sqlx/`), `df-orchestrator` (new `oauth` module: token endpoint client, `OAuthGrants` behind `CredentialTokens`, sweep), `df-web` (credentials list), `dark-factory` (start-up check, seam composition, sweep wiring), Helm chart (values, schema, `configmap.yaml`, `rbac.yaml`, tests).
- **Dependencies**: new workspace dependencies `chacha20poly1305` and `aes-gcm` (`aes-gcm` is already in `Cargo.lock` as a transitive dependency); `reqwest` in `df-orchestrator`.
- **Depends on**: `secret-store-opaque-ref` (change 1), `secret-store-plugins` (change 2: default secret store, `DefaultSecretStore`) and `forge-auth-modes` (change 4: credential kind, `CredentialTokens`) are implemented first. Design D1 and D6 follow change 4's column names and seam as they stand on its branch.
- **APIs**: instance configuration section `dataKey`; `CredentialRef` gets the kind `OAuth`. No protobuf or WIT change.
- **Operators**: a new generated secret `df-db-key-<id>` in the default secret store (created at the first encrypted write), which must be backed up with the database; the Role grants `delete` on Secrets.
- **Domain model**: adds the glossary terms **OAuth client**, **OAuth grant** and **Data key** (`product/GLOSSARY.md`, section "Secrets"); uses **credential kind** from change 4. Adds ADR-0066 "OAuth grants encrypted in the database".
