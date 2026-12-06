# Design: OAuth for third-party MCP servers

## Context

See proposal.md, "Why". Changes 3 (`oauth-grant-storage`), 4 (`forge-auth-modes`) and 5 (`forgejo-oauth-app`) are implemented and archived on `main`. What this design builds on, as observed in the code on 2026-12-04:

- **Credential kinds** (`crates/df-core/src/seams.rs`): `CredentialKind::{Token { secret_ref }, GitHubApp { … }, OAuth { issuer: Option<ApiUrl> }}`; `CredentialKindName` with `is_connected_by_flow()` (true for `OAuth`) and `CredentialKind::is_token()`. `CredentialTokens` (`token`, `reject`) with `CredentialTokenError::{Secret, Invalid, NotConnected { reason: Option<AuthorizationNeededReason> }, Mint { retry: Option<MintRetry> }}`. `AuthorizationNeededReason::{RefreshRejected, KeyDiscarded}`.
- **OAuth storage and refresh**: `crates/df-db/src/oauth_clients.rs` (`Client { id, credential_ref_id, client_id, issuer: ApiUrl, authorization_endpoint, token_endpoint, resource: Option<String>, scopes, auth, secret, generation }`, `start_request()`; `ApiUrl` is normalized by `df_core::routing::normalize_api_url`, which drops a trailing `/`), `crates/df-db/src/oauth_grants.rs` (`store`, `set_account`), migrations `20261203000001_oauth_grants.sql` and `20261203000002_oauth_connect.sql` (`oauth_clients.issuer`, `authorization_endpoint`, `generation`; `credential_refs.authorization_needed_since` and `authorization_needed_reason`; `oauth_grants.account`, NULL "for clients without an account step"). `crates/df-orchestrator/src/oauth.rs` (`OAuthGrants`, `OAuthError`) and `crates/df-orchestrator/src/oauth/`: `endpoint.rs` (`TokenEndpoint` trait with `refresh` and `exchange`, `HttpTokenEndpoint` on `reqwest`, no redirects, 10 s; `RefreshRequest`, `ExchangeRequest` with `resource`), `connect.rs` (`exchange` sends `resource: client.resource`), `credential.rs` (the mapping to `CredentialTokens` errors; an expired grant without refresh token gives `OAuthError::Expired` → `Mint { retry: None }` and is neither deleted nor marked), `sweep.rs`. `dark-factory serve` wires `HttpTokenEndpoint::new()` (`crates/dark-factory/src/main.rs`).
- **Connect flow** (`openspec/specs/oauth-connect`, ADR-0069): `df_core::oauth_connect` (`start`, `PendingConnect { state, verifier, credential_id, client_id, issuer, generation, started_at }`); `crates/df-web/src/oauth_connect.rs` (routes `POST /credentials/{id}/connect`, `POST /credentials/{id}/disconnect`, `GET /oauth/callback`; trait `OAuthConnector { exchange, account, store }`, implemented in `crates/dark-factory/src/oauth_connect.rs`); `df_db::catalog::store_connected(pool, keys, actor, pending, tokens, account: &str)` and `disconnect_oauth_credential` (`crates/df-db/src/catalog/oauth.rs`). The connect start and the callback call `forgejo_route_exists` for every client; the callback accepts a missing `iss` only for a Forgejo route; the account step is mandatory.
- **Board alert**: `df_db::board_alerts`, rendered by `crates/df-web/src/layout.rs`, over every `oauth` reference with `authorization_needed_since`.
- **Credential form** (`crates/df-web/src/config_pages/credentials.rs`): kind select; the kind `oauth` is offered as "Forgejo OAuth application" (`OAUTH_KIND_LABEL`), validated by `validate_oauth` into `df_db::catalog::OAuthCredentialInput`.
- **MCP servers**: `crates/df-db/src/mcp_servers.rs` (saves publish `Notification::EgressPolicy`), `crates/df-db/src/catalog.rs` (MCP servers and model providers accept tokens only: `NOT_A_TOKEN`, "MCP server {name} uses this reference and accepts only tokens."), picker filter `c.kind.is_token()` in `crates/df-web/src/config_pages/mcp_servers.rs`, snapshot part `crates/df-gateway-control/src/mcp_servers.rs` (`credentials` reads token values through `inference_routes::credentials_for` with the secret store, not `CredentialTokens`).
- **Gateway**: `crates/df-gateway/src/mcp/` (`ClientError::Status(401 | 403)` → "upstream refused the credential (…)"); `BlockedRanges` in `crates/df-gateway/src/resolve.rs` (pure, on `ipnet`); `gateway.blockedCidrs` in the shared instance configuration. The lifecycle event delivery already checks outbound targets: `df_core::public_address` (`is_public`, `literal_host_is_public`) and, in `crates/dark-factory/src/lifecycle_events/client.rs`, a `reqwest` client with `no_proxy()` and the resolver `PublicOnly`. `KIND_FIXED` in `crates/df-db/src/catalog.rs` refuses kind changes to or from `oauth`.
- **Contract**: `contract/proto/darkfactory/gateway/v1/gateway.proto`, `service GatewayMcp { rpc Report(McpCallBatch) … }`.
- **e2e**: `fake-acp-agent --serve-fake-mcp` (`crates/fake-acp-agent/src/mcp_upstream.rs`); `crates/df-e2e/tests/mcp.rs`; the fake's URL is `http://` (`crates/df-e2e/src/data.rs`, `fake_mcp_url`), so the e2e instance runs with `network.allowPlainHttp`.
- **Tech debt** TD-140: `OAuthConnector::store` only forwards to `df_db::catalog::store_connected`.

External behavior was checked against the MCP authorization specification, version 2025-11-25 (modelcontextprotocol.io, "Authorization"), on 2026-12-02. Real servers (Linear, Sentry) were not checked: (unverified), task 1.1.

## Goals / Non-Goals

**Goals:**

- A board member creates and connects an OAuth MCP credential in under a minute, with dynamic client registration where the server offers it; an admin then picks it for the MCP server.
- No second connect flow, callback, state store or "authorization needed" mechanism: MCP extends change 5's.
- Tokens stay in the control plane and gateway memory, as fixed tokens do.

**Non-Goals:** (proposal, "Out of Scope", has the backlog targets)

- Per-user, per-project or per-persona grants; step-up at run time; Client ID Metadata Documents; RFC 7009; RFC 7592; `private_key_jwt`.

## Decisions

### D1: One grant per credential, for the factory (ADR-0070)

The grant's subject is `instance`, as for forges. Every run of every project that enables an MCP server using the credential acts with it, like a fixed token today (`iter4-mcp-gateway` Q5).

- The MCP authorization specification describes a client acting "on behalf of resource owners" and does not say whose identity. A run has no human user (tasks, webhooks, routines, delegation). A grant per user needs a rule that picks the user of a run and fails runs whose user has not connected. Rejected.
- Per project or per persona is a later layer on the same tables (another `subject`).
- The upstream sees every project as the account that connected. MCP has no standard way to read it (D5), so the docs say to connect as a dedicated service account where the server allows it.

### D2: The credential reference owns the OAuth client; the MCP server uses the reference

The model of change 3 holds unchanged: an `oauth` credential reference owns at most one OAuth client and its grant. An MCP server points at the reference through its existing `credential_ref_id`, as with a fixed token. Nothing on `mcp_servers` changes.

- **Binding to the server**: the OAuth client's `resource` is the MCP server's canonical URL (D3). An MCP server may use an `oauth` reference only if `resource` equals its own canonical URL. Checked by the MCP server picker and save (`df_db::catalog`, under the existing row lock on `credential_refs`) and again in the snapshot (D8), as forge credentials are checked against their route.
- **Which `oauth` references are MCP credentials**: those whose client has a `resource`. Forgejo clients have none. The forge picker and save check (`df_db::catalog`, "Forgejo OAuth credential as a project's forge credential") additionally require no resource.
- Several MCP servers may share one credential when their canonical URLs are equal (the same server with different query parameters). They share the grant, as the upstream sees one resource.
- `CredentialKind::OAuth { issuer }` gets `resource: Option<String>`, read with the same join on `oauth_clients`, so the pickers and the snapshot have it without another query.
- **Why not a server-owned grant** (the first version of this change): change 3 fixed the owner as a credential reference so that forges and MCP servers share one model, and change 5 built the connect flow, the credential page and "authorization needed" on that reference. The cost is one more step for the admin (create the credential, then pick it), the same as for fixed tokens.
- **Who does what**: board members create, connect and disconnect credentials (`require_board_member`); admins register MCP servers and pick their credential (`require_admin`).

### D3: Canonical URL and resource

`df_core::mcp::canonical_url(url) -> String`: without query and fragment, scheme and host lowercase, default port removed, one trailing `/` removed (the MCP specification's canonical server URI; RFC 8707 §2: "SHOULD NOT include a query component"). It is used **only to compare**: the protected resource metadata's `resource` with the server URL at save, and a credential's resource with each MCP server's URL. What is stored in `oauth_clients.resource` and sent as `resource` (refreshes, authorization requests and code exchanges already send the stored value) is the metadata's `resource` **as the server wrote it**, because RFC 9728 §3.3 has the client use the identifier the resource names. A server URL keeps its query for MCP requests. Servers whose metadata `resource` has a query are (unverified); they fail discovery with the mismatch message.

### D4: Credential form kind "MCP server OAuth" and discovery

The credential form's kind select gets a fourth choice "MCP server OAuth" (client choices: automatic registration, registered sign-in client, or client credentials, D12) (form value `mcp-oauth`, stored kind `oauth`); the existing `oauth` choice keeps its label "Forgejo OAuth application". On the edit form and the credential page, an `oauth` reference whose client has a resource is shown as "MCP server OAuth". Fields: MCP server URL, "Private network" (D6), Client (radio: "Register Dark Factory automatically" (default) / "Use a registered client": client ID, client authentication `none` / `client_secret_basic` / `client_secret_post`, client secret reference and authorization server URL for the last two (D13), the reference checked with `SecretStores::check` as the Forgejo kind does / "Client credentials (no sign-in)", D12), Scopes (optional, space-separated), and the redirect URI `<publicUrl>/oauth/callback` with copy button. The term in UI, specs and docs is "MCP server OAuth credential reference". Boards: `design-boards.md` (PenPot pages "Config - Credentials MCP OAuth" and "Config - MCP Servers").

Save, in this order; network calls happen before the transaction:

1. `df_orchestrator::oauth::discovery::resource(http, dest, url)`: `POST url` with an unauthenticated `initialize` (protocol version `2025-11-25`, empty capabilities, `Accept: application/json, text/event-stream`). `2xx` → "needs no OAuth". A `401` with a `Bearer` challenge that has `resource_metadata` → that URL (RFC 6750 §3 quoting; `scope` kept). Any other non-2xx answer, or a challenge without that parameter → `/.well-known/oauth-protected-resource<path>` (path not empty or `/`), then at the root; `404` moves on. Validate `resource` (D3) and non-empty `authorization_servers`.
2. `discovery::authorization_server(http, dest, issuer)` for the first entry of `authorization_servers`, or for the URL the person entered (D13): URL order of the specification (path insertion for RFC 8414, path insertion then appending for OpenID Connect); `issuer` equal to the URL **exactly** (RFC 8414 §3.3, no normalization; `https://tenant.idp.example/` keeps its slash); `authorization_endpoint` and `token_endpoint` absolute `https` (`http` with `network.allowPlainHttp`); `S256` in `code_challenge_methods_supported`; `code` in `response_types_supported` when present; `authorization_response_iss_parameter_supported` must be `true` (D5); for client credentials the sign-in requirements do not apply (D12).
3. Scopes: entered, else the header's `scope`, else `scopes_supported` of the protected resource metadata, else none.
4. Client: registered client as entered; or `df_orchestrator::oauth::registration::register(http, dest, endpoint, request)` (RFC 7591): `client_name: "Dark Factory"`, `redirect_uris: [<publicUrl>/oauth/callback]`, `grant_types: ["authorization_code", "refresh_token"]`, `response_types: ["code"]`, `token_endpoint_auth_method: "none"`, `scope` when set. Response: `client_id` required; a `client_secret` with `token_endpoint_auth_method` `client_secret_basic` or `client_secret_post` (default `client_secret_basic`) is stored sealed (change 3's registered secret); `client_secret_expires_at` other than 0 is logged at `warn`. No `registration_endpoint` → field error asking for a registered client.
5. One transaction in `df_db::catalog` (next to the Forgejo kind's save): `credential_refs` (kind `oauth`) and `oauth_clients` with `issuer` (as written), `authorization_endpoint`, `token_endpoint`, `resource` (as written), `scopes`, auth, secret, `block_private_addresses = !private_network`.

`df-web` reaches discovery and registration through two new methods of `OAuthConnector` (`discover`, `register`), implemented in `crates/dark-factory/src/oauth_connect.rs` over `df-orchestrator`, as `exchange` is. Errors render at the field they concern with a fixed text and the URL that failed, never a response body.

**Issuer as written.** `Client.issuer` is an `ApiUrl` today, and `ApiUrl` normalization (`df_core::routing::normalize_api_url`) removes a trailing `/`, while the callback compares the `iss` parameter exactly. `Client.issuer` becomes a `String` holding the column as stored; the Forgejo paths (`forgejo_route_exists`, the forge picker) parse it into an `ApiUrl` where they compare with routes, as they compare today. `CredentialKind::OAuth { issuer }` follows.

**Edit**: the canonical URL of a credential that an MCP server uses cannot change (field error naming the server), because the grant was issued for that resource. The edit locks the `credential_refs` row (`FOR UPDATE`) and checks the users again; an MCP server save reads the credential's resource under its existing `FOR SHARE` lock, so a URL edit and a server assignment cannot both pass. Other URL edits, a new client choice or new scopes run steps 1–4 again and replace the client; the replacement bumps `generation` and deletes the grant (change 5's rule for a new issuer or client ID). Changing only "Private network" or the client secret reference keeps client and grant.

**Kind fixed between Forgejo and MCP.** Both are stored kind `oauth`, and `KIND_FIXED` (`crates/df-db/src/catalog.rs`) only guards changes to or from `oauth`. The save also refuses a change between "Forgejo OAuth application" (client without resource) and "MCP server OAuth" (client with resource) with the same message, "Create a new credential reference for another kind.", so a forge credential never gets a resource and an MCP credential never loses it.

Alternative: discovery when connecting instead of when saving. Rejected: `oauth_clients.issuer`, `authorization_endpoint` and `token_endpoint` are NOT NULL, the credential page shows them, and a failure at save names the field to fix.

### D5: Changes to the connect flow

- **Forge-only checks become forge-only.** `connect` and `callback` in `crates/df-web/src/oauth_connect.rs` call `forgejo_route_exists` for every client today. They call it only for clients without a resource; an MCP client needs no route.
- **`iss` is required for MCP clients** (the review's blocker). The metadata of an MCP credential's authorization server comes from a remote server, and every client shares one callback. Without `iss`, a malicious MCP server can run a mix-up: its authorization endpoint relays the browser, with Dark Factory's `state` and PKCE challenge, to an honest server H (with Dark Factory's client at H, or a client the attacker registered at H with Dark Factory's redirect URI); H's code comes back to `/oauth/callback` with a valid state, and Dark Factory would send code and verifier to the attacker's token endpoint. With RFC 9207, H names itself (`iss=H`), which differs from the stored issuer, and the callback stops before any token request. So: a present `iss` must equal the stored issuer (as today); a missing `iss` is accepted only for a client **without resource** whose issuer is a Forgejo route (the Forgejo case of change 5, whose endpoints are operator configuration, not remote metadata); discovery refuses an authorization server that does not announce `authorization_response_iss_parameter_supported` (D4 step 2). A redirect URI per credential was considered and rejected: it stops a relay with Dark Factory's client at H, but not one with a client the attacker registered at H for that redirect URI. Cost: authorization servers without RFC 9207 cannot be used; task 1.1 records how common it is among real MCP servers.
- **No account step for MCP clients.** `callback` skips `OAuthConnector::account` for a client with a resource and stores the grant without account; the toast and page say "Connected". `store_connected` takes `account: Option<&str>`.
- **TD-140 fixed on the way.** `WebState` gets the `DataKeys`; `callback` calls `df_db::catalog::store_connected` directly; `store` leaves `OAuthConnector` and the `dark-factory` connector drops its `PgPool` and `DataKeys`. The task deletes `docs/tech-debt/TD-140.md`.
- **After connect and disconnect.** `store_connected` and `disconnect_oauth_credential` increase `config_version` of every MCP server whose `credential_ref_id` is the credential (gateways end their upstream sessions) and publish `Notification::EgressPolicy`, in their transaction. The same happens where a grant is lost (refresh `invalid_grant`, expiry, refused client credentials, discard), so the snapshot marks the server within a second instead of at the next 60 s rebuild.
- `resource` in the code exchange is already sent (`connect.rs`); this change adds it to the spec and a test.

### D6: Destination check in the control plane

One rule for "may this outbound target be reached", in one `df-core` module: `df_core::public_address` already has `is_public` (loopback, private, CGNAT, link-local, unique-local, unspecified, broadcast, documentation, IPv4-mapped forms) and `BlockedRanges::allows_literal`, used by the lifecycle event delivery. `BlockedRanges` (`crates/df-gateway/src/resolve.rs`) moves into that module and becomes "not public, or in `gateway.blockedCidrs`" (`ipnet` becomes a `df-core` dependency); `df-gateway` imports it. The gateway's check of public MCP servers then also refuses CGNAT and documentation ranges, which it let through before.

The client side reuses the delivery client's pattern (`crates/dark-factory/src/lifecycle_events/client.rs`): `reqwest` with `no_proxy()`, no redirects and a resolver (`PublicOnly`) that resolves on every connect and refuses the name unless **every** address passes; IP-literal hosts are checked with `BlockedRanges::allows_literal` before the request, because `reqwest` calls no resolver for them. `PublicOnly` and its `Lookup` move to a module shared by the delivery client and the OAuth client in `dark-factory`, take the `BlockedRanges`, and `dark-factory serve` builds the OAuth client pair once: the checked client and an unchecked one, both `no_proxy()`. `HttpTokenEndpoint` and the discovery and registration functions take the pair; discovery and registration choose by the form's switch, `RefreshRequest` and `ExchangeRequest` by `block_private_addresses` of the client.

- New column `oauth_clients.block_private_addresses BOOLEAN NOT NULL DEFAULT false`. Forgejo clients keep `false`: their URLs are operator configuration (plugin routes), like plugin hosts. MCP credentials set it to `true` unless "Private network" is on.
- The switch covers **every** request the control plane makes for the credential: the probe of the MCP server URL (D4 step 1), metadata, registration and token requests. Hint: "Allow the MCP server and its authorization server on private addresses. Only for servers in networks you control."
- **Admins only.** The MCP server's own "Private network" switch is admin-only; the credential's switch must be too, or a board member could make the control plane probe internal addresses and read from the errors what is reachable. For the same reason, only admins change the URL of a credential whose switch is on: a URL change runs discovery against the new destination with private addresses allowed. The form shows it (a checkbox, as in the MCP server form) read-only to board members without `admin`; the save handler refuses a change of the value by them and keeps the stored value otherwise.
- Checking each request, not only when an endpoint is stored, also covers a name that later resolves to an internal address (DNS rebinding).
- The credential's switch is separate from the MCP server's switch: the first governs the control plane's requests, the second the gateway's requests to the MCP server. They can differ (a public SaaS authorization server in front of an internal MCP server).

### D7: Status in the MCP server list and an expired grant

`df_db::mcp_servers::list_mcp_servers` returns for a server with an `oauth` credential its connection state from the existing columns (`Connected`: grant present; `AuthorizationNeeded`: `credential_refs.authorization_needed_since` set; `NotConnected` otherwise). The list and the form show it with a link to `/credentials/{id}`. The board alert already names the credential; there is no separate MCP alert.

**Expired without refresh token.** Today `OAuthGrants` returns `OAuthError::Expired` for such a grant (`crates/df-orchestrator/src/oauth.rs`) and keeps the grant, so nothing marks the credential: no board alert, and the lists keep showing "Connected", while the snapshot (D8) marks the server and agents are told to reconnect. This change deletes the grant and marks "authorization needed" with the new reason `expired` ("the token expired") in the same transaction, as `invalid_grant` does. **Clock skew**: replicas compare `expires_at` with their own clock, so a replica whose clock runs fast could delete a grant others still use. The grant is deleted and marked only when it expired more than 60 seconds ago; before that, `token` returns `Expired` (the server is marked in the snapshot, D8) and keeps the row. The 60 seconds are the same constant for every replica and every kind. `AuthorizationNeededReason` gets `Expired`; the migration widens the CHECK of `credential_refs.authorization_needed_reason`. Forgejo credentials without refresh token get the same behavior, which change 5's original design had planned.

### D8: Snapshot

`crates/df-gateway-control/src/mcp_servers.rs`:

- `credentials` gets the `Arc<dyn CredentialTokens>` the policy service already holds for forge credentials and asks it for each referenced credential of kind `token` or `oauth`, instead of reading token values with the secret store. `token` keeps its behavior (change 4 reads it through the secret store's `credentials` view).
- Per server with an `oauth` credential: if the credential's `resource` differs from the server's canonical URL, the server goes into the snapshot without credential and not marked, with a `warn` naming both URLs.
- `needs_authorization`: `NotConnected` (no client, no grant, or "authorization needed") and `Mint { retry: None }` (for example `OAuthError::Expired`) → `true`, credential left out. `Mint { retry: Some(_) }`, `Secret`, `Invalid` → credential left out with a warning, not marked (a passing outage). `OAuthGrants` returns the stored token while a refresh fails and the token has not expired.
- `oauth = true` and scheme `bearer` for servers with an `oauth` credential.

```proto
message McpServer {
  // ... existing fields 1-9 ...
  // The credential is an OAuth access token: the gateway reports a 401 (D9).
  bool oauth = 10;
  // OAuth credential without a usable grant: a board member must connect it. Credential absent.
  bool needs_authorization = 11;
}

enum McpCallOutcome {
  // ... existing values 0-7 ...
  MCP_CALL_OUTCOME_NOT_AUTHORIZED = 8;
}

service GatewayMcp {
  rpc Report(McpCallBatch) returns (ReportMcpCallsResponse);
  // The upstream of an OAuth server answered 401 to `rejected`. The control plane refreshes the
  // grant once if it still holds `rejected`, then publishes a policy notification.
  rpc RejectCredential(RejectMcpCredentialRequest) returns (RejectMcpCredentialResponse);
}

message RejectMcpCredentialRequest {
  string server_id = 1;
  string rejected = 2;   // the access token the upstream refused; never logged
}
message RejectMcpCredentialResponse {}
```

`McpCallOutcome::NotAuthorized` (`not-authorized`) joins `df_core::mcp::McpCallOutcome`; the migration replaces `mcp_calls_outcome_check`.

### D9: Gateway

- `needs_authorization` → the existing "credential missing" paths with outcome `not-authorized` and the message "MCP server `<name>` needs a board member to connect its credential again" for calls and `tools/list` records; open upstream sessions of the server end without `DELETE` (no token to send it with).
- `401` from a server with `oauth`: report at most once a minute per `(server id, SHA-256 of the token)` per pod (a set of at most 1,000 entries with their time, cleared for a server when its token in the snapshot changes; when it is full, the oldest entry is dropped, so that token may be reported again within the minute; the control plane's same-token check and 60-second guard (D10) still bound the refreshes), on a background task with one retry; the call gets the spec's message. A `403` is not reported: missing scope is not fixed by a refresh.
- The token goes back over the mTLS link it came from; the control plane holds it already. A digest was considered and rejected: it would need a second comparison path next to `OAuthGrants::refresh_rejected(grant, &SecretString)` for no gain.

### D10: `RejectCredential` in the control plane

`df-gateway-control`: authenticate the gateway peer (as `Report`); load the server; ignore with a `warn` (server id only) when unknown or not `oauth`; else `CredentialTokens::reject(credential, rejected)` (refresh only if the row still holds `rejected`, under a row lock) and publish `Notification::EgressPolicy`. **Refresh loop guard**, in `OAuthGrants::refresh_rejected` (the handler cannot see when a token was obtained; `CredentialTokens::reject` returns nothing): when the stored token is the rejected one but was obtained less than 60 s ago, no request is made and a `warn` names the credential. It applies to every `oauth` credential, so a forge `401` right after a refresh no longer causes a second refresh either (MODIFIED `oauth-grants` "Refresh after a rejected token"); an upstream that rejects every token (wrong audience, a broken server) then costs at most one refresh a minute, and the gateway reports the same token again after a minute (D9).

Why keep the RPC (review DF-60 asked whether it could move to the backlog): without it, a token revoked or invalidated before its expiry (a restarted authorization server, a rotated signing key, a revoked consent) fails every call until the renewal margin is reached, up to the token lifetime, often an hour; with it, the next minute. The cost is one RPC, a deduplication set in the gateway, and the token travelling back over the link it came on. Kept as decided in the alignment of this change; the board can still cut it (tasks 5.2, 6.2 and 7.3 go with it). The answer comes after the refresh, at most about 12 s (the lock timeout of `OAuthGrants`); the gateway does not wait on the call path.

### D11: e2e fake

`fake-acp-agent --serve-fake-mcp` gets an OAuth mode for paths `/mcp/oauth-<name>`: `401` with `WWW-Authenticate: Bearer resource_metadata=…`, protected resource metadata, authorization server metadata with `S256` and a registration endpoint, `POST /register`, `GET /authorize` that redirects at once to the `redirect_uri` with a code (checks `code_challenge`), `POST /token` (checks `code_verifier` and `resource`, short-lived tokens, rotated refresh tokens), `POST /revoke-all` for the `401` test. Plain HTTP in the cluster (see Context); the e2e credential has "Private network" on. The fake sends `iss` on its callback redirect and announces `authorization_response_iss_parameter_supported` (D5). Two addresses: the control plane reaches the fake by its service name (metadata, registration, token endpoint), the browser must reach `/authorize`. The authorization server metadata therefore names an `authorization_endpoint` the e2e browser reaches, set from the same configuration that publishes Forgejo to the browser for the Forgejo connect test; task 7.1 checks how that test reaches Forgejo before choosing the value.

Result of task 7.1: the e2e browser runs in the cluster (`playwright` namespace) and reaches Forgejo by its cluster name (`data::forgejo_web_url`, `http://<service>.<namespace>.svc:<port>`), as the control plane does. The fake's `authorization_endpoint` therefore is `http://fake-mcp.fake-upstream.svc:8081/authorize`; the fake builds every URL of its metadata from the `Host` header of the request, so no setting is needed, and the control plane and the browser both reach it by that name.

### D12: Client credentials

A third client choice, "Client credentials (no sign-in)", for MCP servers whose authorization server issues tokens to a machine client (RFC 6749 §4.4; MCP extension "OAuth Client Credentials", `modelcontextprotocol/ext-auth`, `specification/stable/oauth-client-credentials/2026-07-28`, checked 2026-12-04). It suits the factory identity (D1): no person signs in, and no account is involved. The extension says: credentials are pre-registered out of band, "Dynamic Client Registration is not used in this flow", clients authenticate with a JWT assertion (RFC 7523, recommended) or a client secret, and the authorization server metadata MUST list `private_key_jwt` or `client_secret_basic` in `token_endpoint_auth_methods_supported`.

- **Fields**: authorization server URL, client ID, client authentication `client_secret_basic` or `client_secret_post`, client secret reference (all required), scopes optional. `private_key_jwt` is a follow-up (proposal, Out of Scope).
- **Named authorization server** (D13): the secret only goes to the token endpoint of the authorization server the person typed.
- **Discovery differences**: no `authorization_endpoint`, `S256` or RFC 9207 requirement (no browser). `grant_types_supported`, when present, must list `client_credentials`. `token_endpoint_auth_methods_supported`, when present, must list the chosen method; when absent, Dark Factory accepts it (RFC 8414 §2 default `client_secret_basic`). That is a deliberate leniency against the extension's MUST: many identity providers publish OpenID metadata without the field, and refusing them gains nothing, because the token request fails anyway if the method is wrong.
- **Storage**: new column `oauth_clients.grant_type TEXT NOT NULL DEFAULT 'authorization_code' CHECK (grant_type IN ('authorization_code', 'client_credentials'))`. CHECK constraints: `grant_type = 'client_credentials' OR authorization_endpoint IS NOT NULL` (the column becomes nullable; `Client.authorization_endpoint: Option<String>`); `grant_type = 'authorization_code' OR (resource IS NOT NULL AND client_secret_ref IS NOT NULL AND token_endpoint_auth <> 'none')`. `df_core::oauth_connect::start` refuses a client without authorization endpoint (`ConnectError`), so the connect route cannot start a browser flow for it. The grant is a normal `oauth_grants` row (subject `instance`, sealed access token, no refresh token).
- **Every save requests a token.** The save (create or edit) discovers and requests a token before its transaction; a refusal is a field error at the client fields with the OAuth `error` code, and nothing is stored. A success runs one new `df_db::catalog` function, `store_client_credentials_grant`, in one transaction: lock the `oauth_clients` row, then the grant row (the lock order of `store_connected`), write reference, client and grant, clear "authorization needed", increase `config_version` of the MCP servers using the credential, publish `Notification::EgressPolicy`. So the credential is "Connected" at once, and a save is also how a person recovers after a refusal: there is no "Connect", "Get a token now" or "Disconnect" for this choice (the credential is deleted instead).
- **Tokens** (`OAuthGrants`): a client credentials client always has a grant while it is usable (stored at save). Without a grant, `access_token` returns `NotConnected` and makes no request (the grant is gone only after a refusal or a data key discard, both marked). With a grant that is not fresh by the renewal margin, it takes the existing grant lock (`oauth_grants::lock_for_refresh`, same lock timeout and fallback to the stored token) and requests a new token with `grant_type=client_credentials`, `resource` (as written, D3), `scope` and the client authentication through `TokenEndpoint` (new method `client_credentials`). A refresh token in the answer is ignored. `refresh_rejected` does the same for a rejected token, with the 60-second guard of D10.
- **Refresh sweep**: these grants have no refresh token, so the sweep's query does not pick them; tokens are renewed when used. The snapshot uses them while a run of a project that enables the server is active, about once a minute; without such a run, the stored token may expire and the credential page shows the past expiry. That is harmless: the next use requests a new token.
- **Refused**: `invalid_client`, `unauthorized_client`, `invalid_scope`, `invalid_target` (RFC 8707, the `resource` was refused) or `unsupported_grant_type` delete the grant and mark "authorization needed" with the new reason `client-rejected` ("the authorization server refused the client credentials") in one transaction, which also increases `config_version` of the servers using it and publishes (D5). While marked, `token` returns `NotConnected` without a request, so a wrong secret does not hammer the authorization server. Other failures (`5xx`, timeout, `429`) behave like a failed refresh: a token that has not expired is handed out, nothing is marked.
- **Next step in the UI**: the credential page shows the reason and "Edit and save to request a new token"; the board alert and the MCP server list link to the credential with "Open credential" instead of "Connect again".
- **Gateway and snapshot**: unchanged. The snapshot gets the token through `CredentialTokens`; `RejectCredential` works the same.
- Docs name the AgentGateway case: an MCP gateway in front of internal servers that validates tokens from an internal identity provider (for example Keycloak) is the typical user of this choice (unverified for AgentGateway's own configuration; the docs describe only the Dark Factory side).

### D13: The person names the authorization server when a client secret is given

Two client choices send a client secret that a person provides to a token endpoint: "Use a registered client" with a secret (in the code exchange and in refreshes) and "Client credentials". If the authorization server came from the MCP server's metadata, a malicious MCP server M could name its own server E; E publishes its own metadata and, for a sign-in client, answers the callback with `iss=E`, which matches the stored issuer. `iss` protects the code, not the secret: the secret registered at the honest server would go to E's token endpoint. (DF-61 review, finding 2.)

So for both choices the form asks for the authorization server URL. Dark Factory discovers the metadata from that URL (D4 step 2) and requires its `issuer` to equal it exactly. That is the defense: the secret only goes to the token endpoint that the typed server's own metadata names, and a metadata document can only come from the typed host. In addition, the URL must appear exactly as written in the protected resource metadata's `authorization_servers` (no canonicalization; the error lists the values the server names). That check is for consistency, so a person notices a wrong URL, not a defense. No request reaches any authorization server before it passes.

"Register Dark Factory automatically" keeps the first entry of `authorization_servers`: its client and any secret come from that server itself, so there is nothing to leak to it.

## Risks / Trade-offs

- [The upstream sees every project as the account that connected] → documented (D1); dedicated service accounts recommended.
- [A board member connects as themselves] → the credential form and page say that every MCP server using it acts as the connecting account; MCP has no account lookup to show it afterwards.
- [Two steps for an admin: credential, then server] → the same as for fixed tokens; the MCP server form links to "New credential reference" with the kind preselected.
- [Real servers deviate from the specification] → task 1.1; errors name the failing step and URL; a registered client covers servers without registration.
- [A slow authorization server delays the snapshot] → at most one 10 s refresh per due grant per build; the sweep refreshes earlier.
- [Running sessions keep a tool list without the server's tools after listing while not connected] → as for any server missing at session start (`iter4-mcp-gateway` D5); the run view shows `not-authorized`.
- [Authorization servers without RFC 9207 cannot be connected] → required against mix-up (D5); task 1.1 records how common support is; a registered client does not help, the board decides if a common server lacks it.

## Migration Plan

1. Migration: `oauth_clients.block_private_addresses` (default false, right for existing Forgejo clients); `oauth_clients.registered_automatically` (default false; tells the form and the credential page a client Dark Factory registered from one the person entered); `oauth_clients.grant_type` (default `authorization_code`), `authorization_endpoint` nullable for client credentials (D12); `expired` and `client-rejected` in the CHECK of `credential_refs.authorization_needed_reason`; `mcp_calls_outcome_check` with `not-authorized`. Forgejo grants without refresh token that already expired are marked on their next use. Existing MCP servers use `token` references and are unchanged.
2. Control plane and gateway deploy together (one chart). An old gateway ignores the new fields: a connected OAuth server works, without the `not-authorized` message and the `401` report. During a rolling update, an old gateway that gets a server marked `needs_authorization` (credential left out) treats it as before: as a server whose credential is missing, so its calls fail with "upstream credential unavailable" and outcome `upstream-error` without contacting the upstream, not with `not-authorized`.
3. Rollback: point MCP servers back to `token` references first (the older image refuses `oauth` references for MCP servers and its snapshot reads tokens with the secret store only). PRE MVP: no down migration.

## Open Questions

- Should the MCP credential page show which account authorized (a JWT `sub`, or OpenID `userinfo` when the authorization server is an OpenID provider)? No spec change needed; can be added later.

## Checks

Task 1.1, `curl` on 2026-12-05 against Linear (`https://mcp.linear.app/mcp`) and Sentry (`https://mcp.sentry.dev/mcp`):

- **`401`**: an unauthenticated `initialize` POST gets `401` with an empty body and `WWW-Authenticate: Bearer realm="OAuth", resource_metadata="https://<host>/.well-known/oauth-protected-resource/mcp"`. Linear adds `scope="read write"`; Sentry sends no `scope`.
- **Protected resource metadata**: `resource` equals the server URL as entered (no query, no trailing slash); `authorization_servers` is `["https://mcp.linear.app"]` and `["https://mcp.sentry.dev"]`, one entry each, without trailing slash; `scopes_supported` is present on both.
- **Authorization server metadata** (`/.well-known/oauth-authorization-server`, RFC 8414, issuer without path): `issuer` equals the `authorization_servers` entry exactly; `code_challenge_methods_supported` is `["S256"]`; `registration_endpoint` is present on both; `authorization_response_iss_parameter_supported` is `true` on both (RFC 9207 is supported by both servers checked, D5 refuses neither); `token_endpoint_auth_methods_supported` lists `none`, `client_secret_basic` and `client_secret_post`.
- No rule of this design contradicts these results. Not checked: an issuer with a trailing slash, a metadata `resource` with a query, and the `.well-known` fallback (both servers send `resource_metadata`).
