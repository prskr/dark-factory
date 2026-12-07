## Why

Two problems of `mcp-oauth-servers` (archived as `openspec/changes/archive/2026-12-06-mcp-oauth-servers`) showed with a real server. Dark Factory refuses every authorization server that does not announce RFC 9207 `iss`: Kaneo's MCP server (`https://kaneo.icb4dc0.de/api/mcp`) offers discovery, dynamic client registration and PKCE `S256` but no `iss`, and is refused. And an admin registers an OAuth MCP server in two places: first a credential reference on the credentials page, then the server, which must name the same URL. People expect to start from the MCP server.

## What Changes

- **One callback per credential reference (BREAKING).** Every OAuth client gets the redirect URI `<publicUrl>/oauth/callback/<credential-id>`, Forgejo OAuth applications included; the route `/oauth/callback` is removed. The callback accepts only the connect started for the credential in its path. A callback with `iss` must name the stored issuer; a callback without `iss` is accepted. Existing Forgejo OAuth applications must register the new redirect URI in Forgejo. Amends ADR-0069 (new ADR-0071).
- **No RFC 9207 requirement for MCP authorization servers.** Discovery no longer refuses an authorization server that does not set `authorization_response_iss_parameter_supported`. The mix-up defense is the per-credential redirect URI (RFC 9700 §4.4.2). No switch to trust a server (rejected).
- **The MCP server form creates the OAuth credential.** "Authentication" offers "Token" (pick an existing token credential reference, as today) and "OAuth" with the client choice, scopes and the redirect URI. Saving with "OAuth" runs discovery and creates the server's credential reference `<server name>-oauth`; a taken name is an error at "Name". The server's "Private network" switch also covers the control plane's OAuth requests.
- **The server owns its OAuth credential reference.** It is changed only in the server form and deleted with the server. Switching the server to "Token" deletes it. A new canonical URL or other OAuth settings run discovery again and replace the OAuth client, which deletes the grant. The credential page shows the state, read-only settings, "Connect"/"Disconnect" and "Owned by MCP server `<name>`".
- **The credential form no longer offers "MCP server OAuth".** The requirements of that form kind (`configuration-management`) move to the MCP server form (`mcp-servers`).
- **Connect returns where it started**: the server list, the server form or the credential page. The return path is kept with the started connect in the session and must be a local path.
- **Delete unused credential references (DF-190).** The credentials list gets a delete button per row with a confirmation. A reference that a project, model provider or MCP server uses is refused, naming them; one owned by an MCP server is refused with "Delete the MCP server `<name>`". Deleting an `oauth` reference deletes its OAuth client and grant (no revocation). Audited as `credential_ref.delete`.
- **Migration**: an existing MCP server OAuth credential reference that a server uses becomes owned by that server; one no server uses stays unowned and can only be deleted.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `oauth-connect`: per-credential callback route, the `iss` rule without the Forgejo special case, no RFC 9207 refusal in discovery, registration and connect with the per-credential redirect URI, return to the starting page, connect and client-credentials texts that point at the server form.
- `mcp-servers`: the server form's "Authentication" choice with the inline OAuth client, the owned credential reference (name, creation, replacement, deletion with the server), "Private network" for the OAuth requests, the connection state with a "Connect" button, the URL rule of OAuth servers replaced.
- `configuration-management`: "MCP server OAuth" leaves the credential form (its form requirements are removed), the credential page of an owned reference, the Forgejo redirect URI, deleting unused credential references.

## Out of Scope

- Revoking the grant at the authorization server when a credential is disconnected or deleted, and RFC 7592 registration management: backlog DF-192.
- Client ID Metadata Documents: backlog DF-191. `private_key_jwt`: backlog DF-193. Grants per project or persona: backlog DF-115.
- A switch that trusts an authorization server without `iss`: rejected; the per-credential redirect URI defends against the mix-up attack without it.
- MCP servers without any credential ("None"): rejected at archive (no backlog task); every server has a credential today, and the gateway treats a missing one as an error.
- Token credential references created in the server form: rejected; a token reference is not tied to one server and is often shared.
- Kaneo issues no refresh token, so its grant expires (about 7 days) and needs a new connect: known, not in this change.
- An upgrade note for the new Forgejo redirect URI in `docs/content/operations/upgrades.md`: the user adds it.

## Impact

- **Code**: `df-web` (`oauth_connect.rs`: route `/oauth/callback/{id}`, `redirect_uri` per credential, return path; `config_pages/mcp_servers.rs`: "Authentication" with the OAuth client fields moved from `config_pages/credentials/mcp_oauth.rs`; `config_pages/credentials.rs`: no "MCP server OAuth" kind, delete button; `config_pages/credential_detail.rs`: owner, "Edit MCP server"), `df-core` (`oauth_connect.rs`: `PendingConnect` gets the return path), `df-db` (migration: `credential_refs.owner_mcp_server_id`; `catalog/mcp_oauth.rs` saves with the server; `mcp_servers.rs` deletes the owned reference; a credential delete in `catalog.rs`; `.sqlx/`), `df-orchestrator` (`oauth/discovery.rs` drops the RFC 9207 refusal; `oauth/registration.rs` gets the per-credential redirect URI), `dark-factory` (`oauth_connect.rs` connector), `df-e2e` (`setup/forgejo.rs`, `bin/setup.rs` and the OAuth tests use the per-credential redirect URI).
- **APIs**: route `/oauth/callback` replaced by `/oauth/callback/{id}`; `POST /credentials/{id}/connect` takes a return path; new `DELETE` of a credential reference. No protobuf or WIT change, no configuration key.
- **Operators (BREAKING)**: each Forgejo OAuth application registers `<publicUrl>/oauth/callback/<credential-id>`, shown on the credential's page and in its form.
- **Domain model**: updates the glossary terms **MCP server** (owns its OAuth credential reference) and **MCP server OAuth credential reference** (owned by one server). Adds ADR-0071 "One OAuth callback per credential reference", which amends ADR-0069.
