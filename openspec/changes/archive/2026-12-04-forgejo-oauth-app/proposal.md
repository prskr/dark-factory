# Proposal: Forgejo OAuth applications as forge credentials

## Why

A Forgejo project acts on its forge with a fixed token today: a personal access token of the bot account that does not expire unless someone sets an expiry and must be replaced by hand. Forgejo can act as an OAuth2 provider, so Dark Factory can hold an **OAuth grant** of the bot account instead: a one-hour access token that Dark Factory refreshes itself, and that a person can revoke in Forgejo at any time. This is change 5 of 6 of the secret storage plan. It builds on change 3 (`oauth-grant-storage`, DF-52: `oauth_clients`, `oauth_grants`, refresh) and change 4 (`forge-auth-modes`, DF-53: credential kinds, `CredentialTokens`). Change 6 (MCP OAuth) reuses its authorization flow.

## What Changes

- **Connect flow** in `df-web`, generic over the OAuth client so change 6 can reuse it: a board member starts it on a credential reference of kind `oauth`; Dark Factory redirects to the authorization endpoint with `state` and PKCE (`S256`); the one fixed callback `<publicUrl>/oauth/callback` checks the state against the board member's server-side session (single use, 10 minutes), exchanges the code at the token endpoint and stores the **OAuth grant** (change 3) with subject `instance`. Callback input is untrusted: only the stored endpoints are ever used, Forgejo's `error_description` is never shown (ADR-0069).
- **Credential form**: a new kind "Forgejo OAuth application" with a Forgejo instance (select of the API URLs of the routes served by the Forgejo plugin), client ID, and an optional client secret as a **secret reference** (an operator credential, stays in the secret store; without one the client is public and relies on PKCE alone). The form shows the redirect URI to register in Forgejo. Dark Factory derives the authorization and token endpoints and the scopes. The kind of a reference cannot change to or from `oauth`.
- **Grant tied to the forge instance**: `oauth_clients` gets `issuer` (the Forgejo route's API URL) and `authorization_endpoint`. Change 4's route rule `github_app_fits` becomes one rule for every credential kind: an `oauth` credential fits only the Forgejo route whose API URL is its issuer. The project picker, the plugin host and the gateway snapshot apply it. OAuth access tokens are always sent as `Authorization: Bearer`. The route's API URL serves both the board member's browser and the control plane, so it must be reachable by browsers; the form and the docs say so.
- **Connected account**: after the exchange and before anything is stored, the Forgejo plugin's `whoami` runs with the new token. The login is stored on the grant (no secret) and shown: "Connected as `df-bot`". If it cannot be read, the connect fails with a fixed text and nothing is stored, so a connect also proves that the token works.
- **Authorization needed**: when change 3 deletes a grant (refresh token rejected, or a discarded data key), the credential reference is marked "authorization needed" with the reason. The mark lives on `credential_refs`, so it survives change 3's discard of OAuth clients. The credentials list and the new credential detail page show it, plugin calls fail with a configuration error naming the credential, and every page shows a **board alert** to board members until someone connects again or disconnects. "Disconnect" deletes the grant on purpose, raises no alert and also ends one.
- **Forgejo version and scopes**: Forgejo 15 or later (the version the plugin is verified against). Dark Factory requests `read:user write:repository write:issue`; Forgejo 15 limits the token to them whatever `[oauth2] ENABLE_ADDITIONAL_GRANT_SCOPES` is set to (checked against Forgejo 15.0.11), so operators set nothing for it. The docs require a bot account that is not a Forgejo administrator. Forgejo's defaults (access token 1 hour, refresh token 730 hours, rotated on each use) suit change 3's refresh sweep.
- **Lost refresh token**: Forgejo refuses a refresh token that was already used with `400 unauthorized_client`, not `invalid_grant`, and keeps the newer one valid. When a refresh response is lost after Forgejo rotated the token, the grant can never refresh again. Change 3's rule "a rejected refresh token deletes the grant" therefore also covers `unauthorized_client`, so such a grant is deleted, marked "authorization needed" and raises the board alert.
- Audit entries for connect and disconnect (who, credential, account; never a token or code).
- Docs: new page "Connect Forgejo with an OAuth application"; updates to the forge and Git proxy pages.

## Capabilities

### New Capabilities

- `oauth-connect`: the authorization code flow with PKCE that connects an `oauth` credential reference, its callback checks, the stored account, disconnect, the "authorization needed" state and the board alert. Change 6 extends it for MCP servers.

### Modified Capabilities

- `forgejo-integration`: Forgejo OAuth application credentials: endpoints and scopes, use only on the Forgejo route they were issued for, Bearer scheme.
- `configuration-management`: the kind "Forgejo OAuth application" in the credential form; the forge credential picker accepts it; connection state in the credentials list.
- `git-proxy`: the forge credential may be an OAuth access token, sent only to its Forgejo route.
- `web-ui-shell`: the board alert on every page.
- `oauth-grants`: a refresh answered `400` with `unauthorized_client` deletes the grant like `invalid_grant`.

## Out of scope

- A separate Forgejo URL for browsers, for routes whose `apiUrl` is a cluster-internal address: backlog DF-186, "Forgejo URL for browsers".
- MCP OAuth (discovery, dynamic client registration, Client ID Metadata Documents, resource check): change 6 of the secret storage plan, backlog DF-184.
- Revoking the grant at Forgejo when it is disconnected: Forgejo has no token revocation endpoint (RFC 7009) (checked against Forgejo 15.0.11); the docs show where a person revokes it in Forgejo. Backlog DF-187 if Forgejo adds one.
- Creating the OAuth application in Forgejo from Dark Factory through the Forgejo API: backlog DF-188, "Forgejo OAuth application created by Dark Factory".
- A lifecycle event or e-mail for "authorization needed": backlog DF-189, "Lifecycle event for credentials that need authorization".
- An expected account that the connect flow enforces (refusing a grant of another account than the bot): rejected for now; the account is shown and audited. Revisit if wrong accounts happen.
- Per-user grants (subjects other than `instance`): rejected for forges (ADR-0062 keeps one forge account).
- OAuth for the GitHub plugin (GitHub OAuth apps): rejected; change 4's GitHub App covers GitHub.
- Tech debt TD-127 (`crates/df-plugins/src/policy.rs`: the GitHub plugin's default `extraHosts` admit every Azure storage account) stays: this change does not touch the GitHub plugin's hosts.

## Impact

- **Code**: `df-core` (`CredentialKind::OAuth { issuer }`, `routing::credential_fits` replacing `github_app_fits`, `forge::forgejo_oauth_client`), `df-db` (migration: `oauth_clients.issuer`, `authorization_endpoint`; `credential_refs.authorization_needed_since`, `authorization_needed_reason`; `oauth_grants.account`; `catalog::save_credential_ref` rules; `board_alerts`; `.sqlx/`), `df-orchestrator` (`oauth::connect`: authorization URL, code exchange, store; marking "authorization needed"; `unauthorized_client` as a rejected refresh), `df-plugins` (route rule, Bearer for OAuth, `whoami_with` a given token), `df-gateway-control` (`snapshot.rs` route rule), `df-web` (new module `oauth_connect`, credential form, new detail page, list, project picker, shell alert), `dark-factory` (wiring), `df-e2e` (Forgejo OAuth application in the setup, connect tests).
- **Dependencies**: no new workspace dependency; `df-orchestrator` may add `sha2`, `getrandom` and `base64` (all workspace dependencies) for PKCE.
- **APIs**: new routes `GET /credentials/{id}` (detail page), `POST /credentials/{id}/connect`, `POST /credentials/{id}/disconnect`, `GET /oauth/callback`. No protobuf or WIT change.
- **Operators**: register `<publicUrl>/oauth/callback` as redirect URI of the Forgejo OAuth application; use a bot account that is not a Forgejo administrator.
- **Depends on**: `forge-auth-modes` (change 4) is built and archived; design Context names what this change uses from it. `oauth-grant-storage` (change 3) is built first; this change follows its names as proposed, and task 1.2 checks them against what is built.
- **Domain model**: adds the glossary terms **Board alert** and **Connect** (section "Secrets"); widens **OAuth client** (it now names its authorization server and authorization endpoint); uses **OAuth grant**, **Credential kind** and **Forge credential** unchanged. Adds ADR-0069 "One OAuth callback, state in the board member's session".
