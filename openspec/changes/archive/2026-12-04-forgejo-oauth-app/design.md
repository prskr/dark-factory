# Design: Forgejo OAuth applications as forge credentials

## Context

See proposal.md, "Why". This change builds on two changes:

- `forge-auth-modes` (change 4, DF-53, ADR-0068), **built and archived** (`openspec/changes/archive/2026-12-03-forge-auth-modes`). On `main`:
  - `df_core::seams`: `CredentialRef { id, name, kind }` (`kind` flattened); `CredentialKind::{Token { secret_ref }, GitHubApp { secret_ref, app_id, installation_id, api_url: ApiUrl }}` with `#[serde(tag = "kind", rename_all = "kebab-case")]` and an explicit `#[serde(rename = "github-app")]`; `CredentialKindName` (`token`, `github-app`; `as_str`, `label`); `ApiUrl` (normalized like a route's `apiUrl`, `parse` accepts `http://`); `CredentialToken { value, expires_at, git_username, bot_login }`; `CredentialTokens { token, reject }`; `CredentialTokenError::{Secret, Invalid, Mint { retry }}`; `MintRetry`.
  - `df_core::renewal::{renewal_margin, is_fresh}`.
  - `df_core::routing`: the rule `github_app_fits(forge, base_url, api_url)`, used by `Resolved::serves_github_app` and `RoutingTable::serves_github_app`; `RoutingTable::api_urls(kind)` lists the distinct API URLs of the routes of one forge kind.
  - Users of the rule: `df_plugins::forge::check_route` (plugin calls, `IntegrationError::Config` naming the credential and both URLs), `df_gateway_control::snapshot::fitting_credential` (per Git route, warning, route without credential), `df_plugins::auth::github_app::check_api_url` (before a mint).
  - `dark-factory/src/credential_tokens.rs`: `CredentialTokensByKind { host }`.
  - `df_db::catalog::save_credential_ref` locks the `credential_refs` row (`FOR UPDATE`) and refuses a kind its users do not accept (`check_users_accept_only_tokens`, from `credential_users`); consumer saves take `lock_token_credential` (`FOR SHARE`).
  - `crates/df-web/src/config_pages/credentials.rs`: list, modal form with kind select (`CredentialKindName`), `GET /credentials/new`, `GET /credentials/{id}/edit`, `POST /credentials` and `POST /credentials/{id}`. There is no credential detail page.
- `oauth-grant-storage` (change 3, DF-52, ADR-0066), built and archived (2026-12-03): credential kind `oauth` (no secret reference), `oauth_clients` (owned by a credential reference; `client_id`, `token_endpoint`, `resource`, `scopes`, `token_endpoint_auth`, `client_secret_ref` or a registered `client_secret`), `oauth_grants` (one per client and subject, sealed tokens, `obtained_at`, `expires_at`), `OAuthGrants` in `df-orchestrator` behind `CredentialTokens` (refresh on use, after a rejected token, leader-only sweep); `invalid_grant` deletes the grant; the start-up discard deletes grants of an unreadable data key and OAuth clients whose registered `client_secret` uses it; `CredentialTokenError::NotConnected`; the hand-written token endpoint client (`reqwest`, 10 s, no redirects, 64 KiB, plain HTTP only with `network.allowPlainHttp`). Its D10 renders `oauth` rows in the credentials list.

Other code on `main`:

- Forges have no database row. A Forgejo instance is a route: a plugin entry `plugins.<name>` with `hosts`; `df_core::routing` builds `Route { plugin, api_url, auth_scheme }` per host. For the Forgejo plugin `api_url` is the instance's base URL (`https://<host>` for a bare host entry, or the normalized `apiUrl` of a host entry), and the plugin appends `/api/v1/...`. `ForgeKind::from_plugin` tells Forgejo from GitHub.
- `df-web` login: `openidconnect` 4 (`crates/df-web/src/auth/oidc.rs`), state, nonce and PKCE verifier in the server-side session (`tower_sessions`, `PgSessionStore`, key `SESSION_LOGIN`), checked in `auth::callback`. Session cookie `SameSite=Lax`, `HttpOnly`, `Secure` unless `publicUrl` is `http://`. CSRF: `auth::csrf_guard` rejects non-GET requests without the htmx header (ADR-0011). Pages sit behind `auth::require_board_member`; `publicUrl` is required with `auth`, and `auth` is always on.
- The plugin host sets `Authorization: <authScheme> <token>` (`crates/df-plugins/src/policy.rs`); the Forgejo plugin's `whoami` is `GET /api/v1/user` → `login` (`plugins/forgejo/src/api/feedback.rs`).
- Audit entries: `df_db::audit::write_audit_entry`. There is no instance-wide message to board members; requests and notices are task-scoped.
- The e2e suite runs Forgejo 15.0.11 (chart 17.3.2) with `ROOT_URL` `http://forgejo-http.forgejo.svc:3000/`; the plugin README states Forgejo 15 as verified, `ci.job-log` needs v16.

### Forgejo behavior this design relies on

Checked on 2026-12-03 against Forgejo's documentation and source discussions, then against the e2e Forgejo 15.0.11 on 2026-12-03 (task 1.1, `curl` on the forwarded port) where an item says so.

- F1: Forgejo is an OAuth2 provider with the authorization code grant and PKCE (`S256` and `plain`); endpoints `/login/oauth/authorize` and `/login/oauth/access_token` below the instance URL; confidential and public clients; a user registers an application under `/user/settings/applications` with exact redirect URIs. Source: [OAuth2 provider](https://forgejo.org/docs/latest/user/authentication/oauth2-provider/) (v15 and v17 pages).
- F2: defaults `[oauth2] ACCESS_TOKEN_EXPIRATION_TIME = 3600` (seconds), `REFRESH_TOKEN_EXPIRATION_TIME = 730` (hours), `INVALIDATE_REFRESH_TOKENS = true` ("Check if a refresh token has already been used"). Source: [Configuration Cheat Sheet](https://forgejo.org/docs/latest/admin/config-cheat-sheet/), same values in the [v15.0 cheat sheet](https://forgejo.org/docs/v15.0/admin/config-cheat-sheet/) (checked 2026-12-03; its `[oauth2]` section does not list `ENABLE_ADDITIONAL_GRANT_SCOPES`, see F3). Checked against Forgejo 15.0.11 on 2026-12-03: every token response (code exchange and refresh) has a refresh token; each refresh returns a new refresh token with a new 730-hour lifetime (rolling) and a one-hour access token; a refresh token that was already used is refused with `400` and `error=unauthorized_client` ("token was already used"), and the newer refresh token stays valid (no reuse invalidation of the grant); an unknown refresh token is also refused with `unauthorized_client`; a refresh after the user revoked the application is refused with `400` and `error=invalid_grant`.
- F3: the documentation says "OAuth2 scopes are not yet implemented" and that tokens can execute any action of the user. Forgejo PR [#4449](https://codeberg.org/forgejo/forgejo/pulls/4449) (merged 2024-08-16) added scopes for OAuth2 grants with the names of access token scopes (`read:repository`, `write:issue`, …), behind the setting `[oauth2] ENABLE_ADDITIONAL_GRANT_SCOPES`, default off; without it, or when only OIDC scopes are requested, the token has full access. Issue [#15073](https://codeberg.org/forgejo/forgejo/issues/15073) (2026-10-28) notes they are undocumented; issue [#4052](https://codeberg.org/forgejo/forgejo/issues/4052) notes the consent screen still says "full access" when scopes are requested. Checked against Forgejo 15.0.11 on 2026-12-03: a grant with `read:user write:repository write:issue` is refused (403) on `GET /api/v1/notifications` (needs `read:notification`) whether `ENABLE_ADDITIONAL_GRANT_SCOPES` is unset, `false` or `true`; a grant with only `openid` has full access. Forgejo 15.0.11 thus enforces requested access token scopes without the setting. Repository-specific token limits exist only for personal access tokens (Forgejo 15), not for OAuth.
- F4: OAuth access tokens are accepted with `Authorization: Bearer` on the API. Source: [API Usage](https://forgejo.org/docs/v15.0/user/api/usage/). For Git over HTTP, the OAuth access token as Basic password with any user name. Checked against Forgejo 15.0.11 on 2026-12-03: clone and push over HTTP work that way with a token scoped `read:user write:repository write:issue`; every API call of `plugins/forgejo` works with those scopes; `GET /api/v1/version` needs no scope.
- F5: the token endpoint accepts the client secret in the body (`client_secret_post`, documented example) (F1) and as HTTP Basic (`client_secret_basic`, checked against Forgejo 15.0.11 on 2026-12-03). A public client with PKCE alone works (same check).
- F6: Forgejo has no token revocation endpoint (RFC 7009; checked against Forgejo 15.0.11 on 2026-12-03: 404); a user revokes an authorized application under `/user/settings/applications`.
- F7: an OAuth2 application can be created through `POST /api/v1/user/applications/oauth2` with `name`, `redirect_uris` and `confidential_client` (checked against Forgejo 15.0.11 on 2026-12-03; used only by the e2e setup).
- F8: the authorization response carries no RFC 9207 `iss` parameter (checked against Forgejo 15.0.11 on 2026-12-03); D3 step 5a accepts it because the issuer is a Forgejo route's API URL.

## Goals / Non-Goals

**Goals:**

- A board member connects a Forgejo instance with a registered OAuth application in a few clicks, without copying any token.
- A flow that change 6 reuses for MCP servers without a second callback route or a second state store.
- A lost grant is visible at once to every board member, and the forge calls that fail name the credential.

**Non-Goals:**

- MCP OAuth (discovery, dynamic client registration, Client ID Metadata Documents, `resource` check): change 6 of the secret storage plan, backlog DF-184.
- A separate Forgejo URL for browsers (when the route's `apiUrl` is a cluster-internal address): backlog DF-186, "Forgejo URL for browsers"; this change requires a route URL that browsers reach (D1).
- Revoking at Forgejo on disconnect: no endpoint (F6); backlog DF-187 if Forgejo adds one.
- Creating the application in Forgejo from Dark Factory: backlog DF-188, "Forgejo OAuth application created by Dark Factory".
- A lifecycle event for "authorization needed": backlog DF-189, "Lifecycle event for credentials that need authorization".
- Enforcing an expected account at connect: rejected for now (proposal, Out of scope).
- Live update of the board alert without a page load: rejected for now; it shows on every full page load, which is enough for an event that happens about once a month at most.

## Decisions

### D1: A Forgejo OAuth credential is an `oauth` credential reference bound to a Forgejo route

The forge instance is the Forgejo route (plugin entry and host) that serves the project's repository. Forges have no table, so the binding is a value: the OAuth client's **issuer**, the normalized API URL of the Forgejo route. Endpoints and scopes are derived from it when the credential is saved:

| Column | Value |
|---|---|
| `issuer` (new) | the route's `api_url`, for example `https://git.example.org` |
| `authorization_endpoint` (new) | `<issuer>/login/oauth/authorize` |
| `token_endpoint` | `<issuer>/login/oauth/access_token` |
| `scopes` | `{read:user, write:repository, write:issue}` (D8) |
| `token_endpoint_auth` | `client_secret_post` with a client secret, `none` without (F5) |
| `client_secret_ref` | the operator's secret reference, or `NULL` |
| `resource` | `NULL` (Forgejo has no resource indicators) |

- **One URL for browser and control plane.** The browser opens the authorization endpoint and the control plane calls the token endpoint, and both come from the route's `apiUrl`. The route's `apiUrl` must therefore be a URL that board members' browsers reach, and Forgejo's `ROOT_URL` should be the same URL (Forgejo builds its own links from it). The form, the docs page and the requirement "Forgejo OAuth application credentials" say so. A cluster-internal route URL (for example `http://forgejo-http.forgejo.svc:3000`) does not work with this credential kind; a separate browser URL is a backlog item (Non-Goals).
- `issuer` is the identity of the authorization server (RFC 8414 `issuer`); change 6 stores the same for an MCP server's authorization server. **Where a token may go is decided per consumer**, not by the issuer alone: a forge token goes to the route whose `api_url` equals `issuer`, because Forgejo is both the authorization server and the API; an MCP token (change 6) goes to the server named by the client's `resource` (RFC 8707), which is usually another host than the issuer.
- The Forgejo values above come from a pure function in `df_core::forge` (`forgejo_oauth_client(api_url, has_client_secret)` → endpoints, scopes, client authentication), called by the credential form; `df-db` stays generic. Change 3's `df_db::oauth_clients::NewClient` (taken by `create`) gets the two new fields `issuer` and `authorization_endpoint`, and `NewClient::public(credential_ref_id, client_id, issuer)` takes the issuer; their callers and tests change with it.
- `CredentialKind::OAuth` (change 3 adds it without fields) becomes `OAuth { issuer: Option<ApiUrl> }` with `#[serde(rename = "oauth")]` (as `GitHubApp` has `rename = "github-app"`; `kebab-case` alone would write `o-auth`), read with a `LEFT JOIN oauth_clients` in every query that builds a `CredentialRef` (`catalog.rs`, `projects.rs`, `egress.rs`, `mcp_servers.rs`, `model_providers.rs`). `None` is a reference without client (change 3's "not connected" after a discard of a registered client). It serializes flat (`"kind": "oauth", "issuer": "https://git.example.org"`).
- **Use only on its route**: change 4's rule `github_app_fits` becomes `credential_fits(forge, base_url, kind) -> bool` in `df_core::routing`, one rule for every kind: `Token` fits everywhere, `GitHubApp` fits a GitHub route with its `api_url`, `OAuth` fits a Forgejo route whose `base_url` equals `issuer` (`OAuth { issuer: None }` fits nowhere). `Resolved::serves_github_app` and `RoutingTable::serves_github_app` become `fits` / `serves` over the kind. The three users of change 4 (`forge::check_route`, `snapshot::fitting_credential`, `github_app::check_api_url`) call it: the plugin host refuses a call with `IntegrationError::Config` naming the credential and both URLs, and requests no token; the gateway snapshot leaves only that Git route without credential and logs a warning naming the credential and both URLs (the Git client gets no `config` error, so the warning is the diagnosis). A route `apiUrl` change in the instance configuration therefore stops the credential until a board member edits it.
- The kind of a reference cannot change to or from `oauth`: the form shows the kind of an `oauth` reference as text, and `catalog::save_credential_ref` refuses a change in either direction ("Create a new credential reference for another kind."). Converting would leave an OAuth client and grant behind or need one from nothing; a new reference is clearer.
- Editing the Forgejo instance or the client ID of an `oauth` reference deletes its grant in the same transaction, bumps `oauth_clients.generation`, under the `oauth_clients` row lock that the connect also takes before it stores a grant (D3 step 9; the old grant belongs to another client), and clears an "authorization needed" mark (no grant is expected any more; the credential is "Not connected"). The form says so next to the save button. Changing only the client secret reference keeps the grant.
- An issuer change is refused while a project uses the credential and its repository is not served by a Forgejo route with the new issuer ("Project `<key>` is on another forge."). `save_credential_ref` checks it with `credential_users` under its existing `FOR UPDATE` lock. This still allows the recovery after a route's `apiUrl` changed: the projects are then on the route with the new URL.

Migration `crates/df-db/migrations/<timestamp>_oauth_connect.sql` (after change 3's):

```sql
ALTER TABLE oauth_clients
    ADD COLUMN issuer TEXT NOT NULL
        CHECK (issuer ~ '^https?://' AND octet_length(issuer) <= 2048),
    ADD COLUMN authorization_endpoint TEXT NOT NULL
        CHECK (authorization_endpoint ~ '^https?://' AND octet_length(authorization_endpoint) <= 2048),
    -- Bumped by a disconnect and by an issuer or client ID change; a connect stores its grant only
    -- if it is unchanged since the connect started (D2, D3 step 9).
    ADD COLUMN generation BIGINT NOT NULL DEFAULT 0;

-- On the credential reference, not the OAuth client: change 3's discard can delete the client (D6).
ALTER TABLE credential_refs
    ADD COLUMN authorization_needed_since TIMESTAMPTZ,
    ADD COLUMN authorization_needed_reason TEXT
        CHECK (authorization_needed_reason IN ('refresh-rejected', 'key-discarded')),
    ADD CONSTRAINT credential_refs_authorization_needed CHECK (
        (authorization_needed_since IS NULL) = (authorization_needed_reason IS NULL)
        AND (authorization_needed_since IS NULL OR kind = 'oauth'));

CREATE INDEX credential_refs_authorization_needed_idx
    ON credential_refs (authorization_needed_since) WHERE authorization_needed_since IS NOT NULL;

ALTER TABLE oauth_grants
    -- Login of the account the grant acts as, from the forge (D5); not a secret. NULL for
    -- clients without an account step (change 6).
    ADD COLUMN account TEXT CHECK (account ~ '^[A-Za-z0-9._-]{1,255}$');
```

`NOT NULL` without default is safe: change 3 creates no OAuth client (no UI), so the table is empty when this migration runs.

### D2: Connect flow (generic over the OAuth client)

New module `crates/df-web/src/oauth_connect.rs` (routes) over `df_orchestrator::oauth::connect` (protocol). Nothing in either is Forgejo-specific except the account step (D5).

```
Board member            df-web                         Forgejo
  │ POST /credentials/{id}/connect (htmx)
  │──────────────────────▶ check (D3) · new state + PKCE verifier
  │                        session["oauth_connect"] = PendingConnect
  │◀── HX-Redirect: <authorization_endpoint>?response_type=code&client_id&redirect_uri
  │                          &scope&state&code_challenge&code_challenge_method=S256
  │────────────────────────────────────────────────────────▶ login as bot, consent
  │◀──────────── 302 <publicUrl>/oauth/callback?code&state ─┘
  │ GET /oauth/callback ──▶ take PendingConnect (single use) · checks (D3)
  │                        POST token_endpoint (grant_type=authorization_code, code,
  │                          redirect_uri, code_verifier, client auth)
  │                        account step with the new token (D5) ──▶ GET /api/v1/user
  │                        lock client · re-check · store grant with account
  │                          · clear "authorization needed" · audit
  │◀── 303 /credentials/{id}  (toast "Connected as df-bot")
```

- **Routes**: `POST /credentials/{id}/connect`, `POST /credentials/{id}/disconnect`, `GET /oauth/callback`, and the new detail page `GET /credentials/{id}` (D7; today the path has only `POST` for the update), all behind `require_board_member`. The POSTs pass `csrf_guard` (htmx header). The callback is a GET from a top-level redirect; the `SameSite=Lax` session cookie is sent with it, and the state check protects it.
- **Redirect URI**: one for all OAuth clients, `<publicUrl>/oauth/callback` (ADR-0069). Operators register it once per OAuth application; change 6 uses the same.
- **PendingConnect** `{ state, verifier, credential_id, client_id, issuer, generation, started_at }` in the session under `oauth_connect`, like `SESSION_LOGIN` (`client_id`, `issuer` and `oauth_clients.generation` as read at the start, for D3 steps 5a, 7 and 9). One pending connect per session: a new start replaces the old one (a second tab's callback then fails the state check and says to start again). `Debug` hides `state` and `verifier`.
- **State**: 32 bytes from `getrandom`, base64url without padding. **PKCE**: verifier 32 bytes from `getrandom`, base64url (43 characters, RFC 7636 §4.1); challenge `BASE64URL(SHA-256(verifier))`, always `S256`, also for confidential clients.
- **Authorization URL** built with `url::Url::query_pairs_mut` on the stored `authorization_endpoint` only; nothing from the request goes into it. `scope` is the client's scopes joined by spaces. `resource` is added when the client has one (change 6).
- **Code exchange** `df_orchestrator::oauth::connect::exchange(client, code, verifier, redirect_uri) -> TokenSet`: change 3's token endpoint client and response checks (its D8: `token_type` bearer, sizes, `expires_in` rules, no redirects, plain HTTP only with `network.allowPlainHttp`), with `grant_type=authorization_code`, `code`, `redirect_uri`, `code_verifier` and the client authentication of `token_endpoint_auth`. It stores nothing.
- **Store** `df_orchestrator::oauth::connect::store(pending, token_set, account)`, in one transaction (D3 step 9): lock the `oauth_clients` row (`SELECT … FOR UPDATE`; no row means the credential was deleted during the exchange: refuse like a change), check its client ID, issuer and `generation` against `PendingConnect`, `df_db::oauth_grants::store(.., subject = "instance", ..)` with the account, and clear both `credential_refs.authorization_needed_since` and `authorization_needed_reason` (setting both to `NULL` also holds for a first connect). No row lock is held during a request to Forgejo: the exchange and the account step run before the lock.
- **Why not the `openidconnect`/`oauth2` crate for the flow**: change 3 decided against `oauth2` (it needs `chrono`) and already has the token endpoint client; the flow adds state, PKCE and a URL, about 60 lines with tests. `openidconnect` stays for login only.

### D3: Callback checks (agent- and attacker-controlled input)

The callback URL can be opened by anyone who sends a board member a link, and its parameters come from the browser, so every parameter is untrusted (`CODING_STANDARDS.md`, Security: validate before use, check the form that is used). In this order:

1. Take `oauth_connect` out of the session before anything else (single use, also on failure), atomically across concurrent requests and replicas: under `PgSessionStore::lock(session id, "oauth_connect")` (the row lock `refresh_user` already uses), read the value, save `null` and commit, and remove it from the request's in-memory session too, so the response does not write it back. Two callbacks of one session cannot both get it: the second waits for the lock and finds nothing. The clear is committed before any token request.
2. None → 400 page "This authorization was not started here or was already used. Start it again from the credential."
3. `started_at` older than 10 minutes → 400 "The authorization took too long. Start it again."
4. `state` missing or not equal to the stored one (constant-time comparison) → 400 "The authorization state does not match. Start it again."; logged at `warn` without the values.
5. `error` present → 400 with a fixed text: `access_denied` → "Authorization was refused at the authorization server." (the callback serves every OAuth client, so the text names no forge); another value matching `^[a-z_]{1,64}$` → "The authorization server answered `<error>`."; anything else → "The authorization server refused the request." `error_description` and `error_uri` are never shown, logged or followed.
5a. `iss` present (RFC 9207) and not equal to the issuer in `PendingConnect` → 400 "The answer came from another authorization server. Start it again." `iss` missing: accepted only when the client's issuer is the API URL of a forge route in the instance configuration, refused otherwise ("The authorization server did not identify itself. Start it again."). Why: the mix-up attack (RFC 9700 §4.4) needs an attacker-controlled authorization server among the client's servers. Forge routes are written by the operator, who already decides where every forge token goes; a route to an attacker is a compromised configuration, not something this flow can defend. Authorization servers that change 6 discovers from MCP server metadata are not trusted that way, so for them a callback without `iss` is refused (or change 6 gives them distinct redirect URIs). Forgejo sends no `iss` (F8); its connects pass the configured-route branch.
6. `code` missing, longer than 4096 bytes or with characters outside `[\x21-\x7E]` → 400 "The authorization server sent no usable code."
7. Reload the credential reference by `credential_id` from the pending state (never from the query): it must still exist, be `oauth` and have the client ID and issuer stored in `PendingConnect`; for a Forgejo client the issuer must still be the API URL of a Forgejo route. Otherwise 409 "The credential changed during the authorization. Start it again."
8. Exchange (D2). Token endpoint errors give a fixed text with the HTTP status and the OAuth `error` code under change 3's rule (`[a-z_]{1,64}`), never the response body.
8a. Account step (D5) with the new access token. A failure drops the tokens, stores nothing and shows the fixed text of D5.
9. Store under the client's row lock (D2): if the row is gone, or the client ID, issuer or `generation` differs from `PendingConnect` now, a board member edited, disconnected or deleted the credential during the exchange; the tokens are dropped, nothing is stored, and the page shows the 409 text of step 7. The credential save handler (D1) and disconnect (D4) take the same row lock, bump `generation` and delete the grant, so an edit or a disconnect and a store cannot interleave: either the store sees the new generation and refuses, or the edit or disconnect runs after the store and deletes the grant. A connect started after a disconnect reads the new generation and succeeds.

The connect start (`POST /credentials/{id}/connect`) checks the same credential conditions as step 7 and refuses a plain-HTTP `authorization_endpoint` unless `network.allowPlainHttp` is set, so a typo never sends a board member's browser to a plain-HTTP consent page. It is refused for a reference whose issuer has no Forgejo route ("No Forgejo route has this URL any more.").

Why the session and not a signed cookie or a table: the login already keeps its state there (one mechanism), the session store is PostgreSQL so every replica sees it, and the state is bound to the board member who started it, which a table keyed by state would have to add.

### D4: Disconnect

`POST /credentials/{id}/disconnect` locks the `oauth_clients` row, bumps `generation`, deletes the grant and clears "authorization needed" in one transaction (a person chose this; it is "Not connected", no alert). It is offered when the credential is connected and when it needs authorization, so a board member can end the alert of a credential nobody will connect again while a project still references it. It writes an audit entry. It does not revoke at Forgejo (F6); the confirmation dialog says "Dark Factory forgets the token. Projects that use <name> cannot reach Forgejo until someone connects it again." and "To revoke it, remove the application under Settings → Applications of the account in Forgejo."

### D5: Account step: the connected account

Before the grant is stored, the callback reads the account the new token acts as. For an issuer that is a Forgejo route: `ForgeRouter::whoami_with(route, credential, token)` (new in `df-plugins`). It runs the D1 `credential_fits` check (no request on a mismatch), builds a target with the route, the credential and the given token but no repository, and runs the plugin's existing `whoami` export with that token in the host's `Authorization` header (`Bearer`, D9). The token is passed in, not read through `CredentialTokens`, because no grant is stored yet; the Forgejo API stays inside the plugin. The login must match `^[A-Za-z0-9._-]{1,255}$`.

- **A failure fails the connect**: the tokens are dropped, nothing is stored, and the page shows a fixed text with the error kind and HTTP status only, never text from Forgejo's response: "Dark Factory could not read the account with the new token (HTTP 403). Check that the Forgejo application grants `read:user`, then start again." The full error is logged at `warn`. So a connect also proves that the scoped token works, and there is no "connected, account unknown" state. A short Forgejo outage costs one more connect.
- The detail page and list show "Connected as `df-bot`". This is the safeguard against a board member who authorizes as themselves instead of the bot: the account is visible and in the audit entry.
- Change 6 adds an account step for MCP clients, or none; without one, `oauth_grants.account` stays `NULL`.
- Alternative: OIDC `userinfo` with scope `openid`. Rejected: Forgejo-specific knowledge would move into `df-web`, and MCP authorization servers need not be OIDC providers.

### D6: Authorization needed and the board alert

"Authorization needed" is a state of an `oauth` credential reference: its grant was lost without a person asking for it. The mark lives on `credential_refs` (D1), not on `oauth_clients`, because change 3's discard deletes OAuth clients whose registered client secret used the lost data key (change 6); the credential reference survives it, and so does the mark.

| Event (change 3 code path) | Reason |
|---|---|
| Refresh answered `400` with `invalid_grant` or `unauthorized_client`, grant deleted (`OAuthGrants`, its D8 step 4) | `refresh-rejected` |
| Start-up discard deletes grants of an unreadable data key, or OAuth clients whose registered secret used it (`DataKeys::check`, its D7 step 4) | `key-discarded` |

- The mark is set in the same transaction as the delete (`df_db::catalog::mark_authorization_needed(tx, credential, reason, now)`), so no lost grant goes unmarked and no replica marks twice. The discard marks the credential references of the deleted grants and of the deleted clients.
- **`unauthorized_client`**: Forgejo answers a refresh token that was already used with `400 unauthorized_client` and keeps the newer one valid (F2). Without this rule, a refresh response lost after Forgejo rotated the token leaves a grant that can never refresh and never raises the alert. So change 3's check of a rejected refresh (`TokenEndpointError::is_invalid_grant`, `oauth-grants` "Rejected refresh token deletes the grant") matches `400` with `invalid_grant` or `unauthorized_client`. RFC 6749 §5.2 defines `unauthorized_client` as a client that may not use this grant type; a new connect is the fix there too, so the rule is not Forgejo-specific.
- A grant without refresh token that expires is not handled here: Forgejo always issues a refresh token (F2), and change 3 keeps such a grant and reports `Expired`. Change 6 decides whether that becomes a mark for MCP servers.
- The transition logs one `warn` with credential name and reason.
- **Effect on use**: `token` on a marked credential returns `CredentialTokenError::NotConnected { credential, reason }` (change 3 added the variant without a reason; this change adds `reason: Option<AuthorizationNeededReason>`, `None` for a credential that was never connected) with the reason "needs authorization: the refresh token was rejected" (or "…: the data key was discarded"). The call that itself gets the rejected refresh returns the same error, not change 3's `Mint { retry: None }` mapping of `ReauthorizationNeeded` (which stays for a `401` on a grant without refresh token; the deleted grant is the new `OAuthError::AuthorizationNeeded(reason)`), so the first failing call already says "needs authorization". The plugin host maps `NotConnected` to `IntegrationError::Config` (not retried). The gateway leaves the credential out of the snapshot with a warning.
- **Board alert** (new, generic): `df_db::board_alerts::list(pool)` returns the open alerts, today only the credential references marked "authorization needed" (name, id, reason, since). The shell (`crates/df-web/src/layout.rs`: `Shell` gets a field `alerts`; its `FromRequestParts` extractor, which every page already uses, becomes async and loads them; `layout` renders them) renders them on every authenticated full page above the main content as one `role="alert"` banner: "Credential `forgejo-app` needs authorization." with a link "Connect again" to `/credentials/{id}`; with more than one: "3 credentials need authorization." with a link "Review" to `/credentials`. One query on the partial index per full page load. Change 6 and later sources add rows to the same list.
- Connecting again (D2) and disconnecting (D4) clear the mark; deleting the credential reference removes it with the row.

### D7: Credential form, detail page, list and picker

- **Kind select** (change 4's `CredentialKindName` select): `CredentialKindName` gets `OAuth` (`oauth`) from change 3; this change offers it with the label "Forgejo OAuth application", only when `RoutingTable::api_urls(&ForgeKind::Forgejo)` is not empty. Fields, in this order: Name, Kind, **Forgejo** (select of those API URLs, hint "Board members' browsers must reach this Forgejo URL.", D1), **Client ID** (text, 1–255 printable characters), **Client secret** (the existing secret reference field with scheme choice and `SecretStores::check`, optional, hint "Leave empty for a public client; PKCE protects it."), and a read-only **Redirect URI** `<publicUrl>/oauth/callback` with a copy button and the hint "Register this URI in the Forgejo application." Below: the requested scopes with the hint "Forgejo limits the token to these scopes." (D8).
- Saving a new reference writes `credential_refs` (kind `oauth`) and its `oauth_clients` row (D1) in one transaction (`catalog::save_credential_ref`), audits both, and opens the detail page with the state "Not connected" and the button "Connect".
- **Detail page** `GET /credentials/{id}` (new; today only `/credentials/{id}/edit` opens the modal): name, kind chip, the values the list shows, and for an `oauth` reference the state line ("Not connected" / "Connected as `df-bot` · token valid until 14:32" / "Authorization needed since 3 Dec, 09:12: the refresh token was rejected."), buttons "Connect" (or "Connect again"), "Disconnect" (when connected or when authorization is needed, with confirmation, D4) and "Edit" (the existing modal). List rows of `oauth` references link to it; other kinds keep opening the modal.
- **List row** (change 3 D10 rendering): the chip "OAuth", second line `<issuer host> · <state>`; "Authorization needed" uses the failed tone chip.
- **Project forge credential picker** offers `oauth` references whose `credential_fits` the route that serves the project's repository URL; the project save handler checks it again under `lock_token_credential`'s row lock and fails at the field with "This credential belongs to another forge." Model providers and MCP servers still refuse `oauth` (`check_users_accept_only_tokens`; change 6 changes that for MCP).

### D8: Scopes and Forgejo version

- **Minimum version**: Forgejo 15 (current LTS, the version the plugin is verified against). OAuth2 grant scopes exist since PR #4449 (F3), which is older than 15, so no further version check. The docs page states Forgejo 15 or later.
- **Requested scopes**: `read:user` (`whoami`, `GET /api/v1/user`), `write:repository` (contents, pull requests, branches, commit statuses, Actions runs and logs, collaborator permission, merge), `write:issue` (issues, comments, labels). Task 1.1 checked them against Forgejo 15.0.11: every plugin call, Git over HTTP and `GET /api/v1/version` (no scope needed) work with them (F4).
- **Enforcement**: Forgejo 15.0.11 limits the token to the requested scopes whether `ENABLE_ADDITIONAL_GRANT_SCOPES` is unset, `false` or `true` (F3). Decision: request the scopes, require no Forgejo setting, and require a bot account that is not a Forgejo administrator (an administrator's token reaches every repository of the instance). The e2e test of the spec scenario "Scopes enforced on the e2e Forgejo" catches a pinned Forgejo version that stops enforcing them.
- **Lifetimes** (F2): the one-hour access token is refreshed by change 3's sweep from 10 minutes before expiry. Refresh tokens roll, so a grant lives as long as Dark Factory refreshes at least every 30 days; after a longer outage of the control plane, a person connects again.

### D9: Plugin host and Git proxy

- An `OAuth` credential's token is sent as `Authorization: Bearer <token>` (F4, RFC 6750), whatever the route's `authScheme` (`token` stays the scheme for fixed tokens). `PluginForgeClient` passes `AuthScheme::Bearer` to `HttpPolicy::for_base_url` for `OAuth`. This avoids relying on Forgejo accepting `token <oauth token>`.
- `CredentialToken` for `oauth`: `git_username: None` (the instance's `agent.gitUsername`; F4), `bot_login: None` (the Forgejo plugin's `whoami` finds the account itself).
- The plugin host's `401` retry (change 4 D6) applies: an `oauth` token has an expiry, so a `401` calls `reject`, which reaches change 3's `refresh_rejected`.
- `CredentialTokensByKind` (`dark-factory/src/credential_tokens.rs`) routes `OAuth` to change 3's `OAuthGrants`; change 3 adds that arm.
- The Git proxy gets the OAuth access token as password from the snapshot (`ForgeCredential { username, password }`), only for routes that `credential_fits` (D1). Snapshots are rebuilt at least every 60 s and the token has at least the renewal margin left, as for GitHub Apps.

### D10: Docs

New page `docs/content/integrations/forges/forgejo-oauth.md`: why an OAuth application, requirements (Forgejo 15+, the route's `apiUrl` reachable by board members' browsers and equal to Forgejo's `ROOT_URL`, a non-admin bot account, `INVALIDATE_REFRESH_TOKENS` left on; no Forgejo setting is needed for scopes, F3), create the application as the bot (`/user/settings/applications`, redirect URI, confidential or public), store the client secret, create the credential reference, connect (logged in to Forgejo as the bot; if Forgejo is also the login provider of Dark Factory, log out of Forgejo first, because a private window does not help when the board member logs in to Dark Factory through Forgejo), choose it as the project's forge credential, what "authorization needed" means and how to recover, how to revoke, troubleshooting (callback errors of D3, the account step of D5). Links from `docs/content/integrations/forges/_index.md` and `docs/content/security/git-proxy.md`; `docs/content/operations/backup.md` gains one sentence that a lost data key needs every Forgejo OAuth credential to be connected again.

## Risks / Trade-offs

- [Route `apiUrl` is a cluster-internal URL] → the browser cannot open the consent page. Stated as a requirement in the form hint, the docs and the spec; a separate browser URL is a backlog item.
- [A later Forgejo version enforces grant scopes only with `ENABLE_ADDITIONAL_GRANT_SCOPES`, as PR #4449 intended (F3)] → the token would have every right of the bot account, the same as an unscoped personal access token today. The e2e scope test fails on the pinned version that does so; a non-admin bot limits it.
- [A board member authorizes while logged in to Forgejo as themselves] → the grant acts as that person. The detail page, the toast and the audit entry show the account; the docs say how to log in as the bot first. An enforced expected account was rejected for now.
- [Refresh response lost after Forgejo rotated the refresh token] → the next refresh with the old token gets `400 unauthorized_client` (F2); D6 treats it as a rejected refresh: the grant is deleted and marked, and the board alert asks for a new connect. Rare (a commit failure right after a successful HTTP answer); accepted. Any other `unauthorized_client` answer (the application's grant types changed in Forgejo) also deletes the grant; a new connect is the fix in both cases.
- [Control plane down for more than 30 days] → refresh token expired; same recovery.
- [Forgejo briefly unavailable during the account step] → the connect fails with the fixed text; the board member starts it again.
- [Session lost between start and callback (logout, other replica without session)] → the session store is shared (PostgreSQL); a logout in between makes the callback fail with "not started here"; start again.
- [Login CSRF: an attacker makes a board member's browser finish the attacker's authorization] → the state is bound to the board member's session and single use; the attacker cannot get a state for that session.
- [Open redirect] → the only redirect targets are the stored `authorization_endpoint` and `/credentials/{id}`; no request parameter is used as a URL.
- [Route API URL changed in the configuration] → the credential stops (D1) with an error naming both URLs; a board member edits the reference, which deletes the grant, and connects again.
- [Change 3 is built with other names] → task 1.2 compares and updates D1, D2, D6 and D9 first.

## Migration Plan

1. `migrate` adds the columns. `oauth_clients` is empty (change 3 has no UI), so `NOT NULL` needs no default; `credential_refs` gets two nullable columns.
2. Nothing changes for `token` and `github-app` references.
3. Rollback: the previous image does not offer `oauth` in the pickers; projects that use an `oauth` credential would fail their forge calls with the previous plugin host (no secret reference). Before a rollback, switch those projects to a token credential (`docs/content/operations/upgrades.md`). PRE MVP, no down migration.

## Open Questions

None that change specs, approach or tasks. For the board, on the pull request: the requested scopes (D8) and the decision not to enforce an expected account (proposal, Out of scope).
