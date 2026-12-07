# Design

## Context

Builds on `mcp-oauth-servers` (`openspec/changes/archive/2026-12-06-mcp-oauth-servers`, designs D2 to D13 there). Today:

- `df-web/src/oauth_connect.rs` serves `GET /oauth/callback` (ADR-0069). `redirect_uri()` returns `<publicUrl>/oauth/callback` for every client. The callback accepts a missing `iss` only for a non-MCP client whose issuer is a Forgejo route (`forgejo_route_exists`).
- `df-orchestrator/src/oauth/discovery.rs` refuses a sign-in authorization server without `authorization_response_iss_parameter_supported: true` (`DiscoveryError::NoIssuerParameter`). `oauth/registration.rs` sends `redirect_uris: [<publicUrl>/oauth/callback]`.
- The credential form kind "MCP server OAuth" lives in `df-web/src/config_pages/credentials/mcp_oauth.rs` and saves through `df_db::catalog::mcp_oauth` (`save_mcp_oauth_credential`, `store_client_credentials_grant`). The MCP server form (`df-web/src/config_pages/mcp_servers.rs`, admin only) picks a token or a matching `oauth` reference; `df_db::catalog` checks resource against the server's canonical URL.
- `mcp_servers.credential_ref_id` is `NOT NULL REFERENCES credential_refs ON DELETE RESTRICT`; `projects.forge_credential_id` and `model_providers.credential_ref_id` reference `credential_refs` without an action; `oauth_clients` cascades from `credential_refs`, `oauth_grants` from `oauth_clients`. No code deletes a credential reference.
- `PendingConnect` (`df-core/src/oauth_connect.rs`) holds state, verifier, credential ID, client ID, issuer, generation and start time in the session.

Kaneo's MCP server, checked on 2026-12-07: `401` with `resource_metadata`, `authorization_servers: [https://kaneo.icb4dc0.de/api]`, RFC 8414 metadata with `registration_endpoint`, `code_challenge_methods_supported: [S256]`, `token_endpoint_auth_methods_supported: [none]`, `grant_types_supported: [authorization_code]`, no `authorization_response_iss_parameter_supported`.

## Goals / Non-Goals

**Goals:**
- Authorization servers without RFC 9207 connect, with the mix-up attack still defeated.
- One place to create and change an OAuth MCP server: the server form.
- Unused credential references can be deleted.

**Non-Goals:**
- MCP servers without a credential ("None"): rejected at archive (no backlog task).
- Revocation at the authorization server on disconnect or delete: backlog DF-192.
- Re-registering an automatic client when `publicUrl` changes: rejected for now; saving the server with another client choice and back registers again.

## Decisions

### D1: Redirect URI per credential reference, ID chosen before the save (ADR-0071)

- `redirect_uri(state, credential_id)` returns `<publicUrl>/oauth/callback/<credential-id>`; it is used by connect start, the code exchange, registration and every place that shows a redirect URI. The route `/oauth/callback` goes; `/oauth/callback/{id}` replaces it.
- The callback takes the pending connect as today, then refuses with "This answer belongs to another credential reference. Start it again." when `pending.credential_id` differs from the path's ID, before any other check that uses the code. `iss`: present → must equal `pending.issuer`; missing → accepted. The `forgejo_route_exists` branch of the `iss` check goes; the "unchanged" check keeps it (a removed Forgejo route still refuses).
- The ID of a new credential reference is a new UUID (v7) that the server puts into the form as a hidden field when it renders the new form (credential form kind "Forgejo OAuth application"; MCP server form when "OAuth" is chosen or the server has no owned reference yet). The form shows the redirect URI with it, so an operator registers it in Forgejo before saving, and registration sends it. Saving inserts the reference with that ID; an ID that is not a UUID or already exists is refused with "Start again: open a new form." at the form, nothing stored. A forged ID is harmless: it only names a new row.
- Alternative: the ID only after the first save, with a second step to register the URI. Rejected: Forgejo needs the URI when the application is created, and dynamic registration needs it before the client exists.

### D2: The server owns its credential: `mcp_servers.owns_credential`

- New column `mcp_servers.owns_credential BOOLEAN NOT NULL DEFAULT false` and a unique index on `mcp_servers (credential_ref_id) WHERE owns_credential`. A server with "OAuth" has `owns_credential = true` and `credential_ref_id` pointing at `<name>-oauth`.
- The owner of a credential is the server with `owns_credential` and its ID; `df_db::mcp_servers::owner_of(credential_id)` answers it for the credential page, the edit refusal and the delete refusal.
- Deleting a server deletes the server row and then, if it owns one, the credential reference in the same transaction (`oauth_clients` and `oauth_grants` cascade). Switching to "Token" does the same after pointing the server at the token reference.
- Alternative: `credential_refs.owner_mcp_server_id` referencing `mcp_servers`. Rejected: it makes the two tables reference each other, and deleting either side needs a deferred or `SET NULL` constraint.

### D3: Saving a server with "OAuth"

`df-web/src/config_pages/mcp_servers.rs` gets the radio group "Authentication"; the OAuth fields move from `config_pages/credentials/mcp_oauth.rs` into `config_pages/mcp_servers/oauth.rs` (parsing, field errors, the error-to-field mapping of `DiscoveryError::at`). Order of a save:

1. Validate the server fields as today; for "OAuth" also the client fields and, for a new owned reference, that `<name>-oauth` is free (error at "Name", no request).
2. Decide whether discovery runs (spec "Editing the OAuth settings of a server", "URL of an OAuth server"): no owned reference or no OAuth client, another canonical URL, another client choice, client ID, authorization server or scopes. For client credentials every save requests a token.
3. Discovery, registration and the first token request run through `OAuthConnector` outside any transaction, with the server's "Private network" as `block_private_addresses` (D4) and the redirect URI of D1.
4. One transaction in `df_db::mcp_servers::save_mcp_server`: lock and write the credential reference and its client through the existing `catalog::mcp_oauth` writers (now taking a `Transaction`), the grant for client credentials, the server row with `owns_credential`, `config_version + 1`, audit and publish. A concurrent change of the owned client (`generation`) aborts the save with "The MCP server changed meanwhile. Save again.".

`save_mcp_oauth_credential` loses its web caller; `catalog::mcp_oauth` keeps only what the server save uses. The credential form loses the kind and `credentials/mcp_oauth.rs` is deleted.

### D4: One "Private network" switch

The server's switch decides both: the gateway's destination check (unchanged) and the control plane's OAuth requests. `oauth_clients.block_private_addresses` stays as the column `HttpTokenEndpoint` reads; every server save writes `NOT private_network` into the owned client in the same transaction, and a switch-only edit keeps the grant. The credential's own checkbox and its admin rule go away (the server form is admin-only).

Alternative: two switches in the server form. Rejected: an admin who trusts a server's network trusts its authorization server's, and a second switch only adds a way to get it half right.

### D5: Return after connect

`PendingConnect` gets `return_to: Option<String>`. `POST /credentials/{id}/connect` reads the form field `return_to` and keeps it only when it starts with `/` and its second character is neither `/` nor `\`; otherwise `None`. After a stored grant the callback redirects to `return_to` or `/credentials/{id}`. The server list row and the server form render "Connect" and "Connect again" as `hx-post` buttons with `return_to=/mcp-servers` (a plain `GET` of `/mcp-servers/{id}` redirects to the list anyway, so the form's connect returns to the list); "Open credential" stays a link. The toast ("Connected") is taken from the session by the page the browser lands on: the server list or the credential's page.

### D6: Deleting a credential reference (DF-190)

`df_db::catalog::delete_credential_ref(pool, actor, id)` in one transaction: lock the row; refuse `Owned(server name)` when a server owns it; collect the users (projects by `forge_credential_id`, model providers, MCP servers) and refuse `InUse(users)`; delete; audit `credential_ref.delete` with name and kind. The row lock (`FOR UPDATE`) conflicts with the key share lock of every new reference to the row: an assignment that commits first is seen by the user check, a later one fails on its own foreign key, so the delete needs no foreign-key mapping. `DELETE /credentials/{id}` in `config_pages/credentials.rs` answers with the list region and an alert, as the MCP server delete does; the row button uses `hx-confirm`, like the model provider list.

### D7: Credential page and edit of an owned reference

`config_pages/credential_detail.rs` reads the owner (D2). Owned: "Owned by MCP server `<name>`", and the header buttons "Edit MCP server" and "Delete MCP server" instead of "Edit"; the client credentials next step uses the same edit button. The link and both buttons are for admins only (the server form and delete are admin-only); "Delete MCP server" posts the existing server delete with `hx-confirm` and redirects to `/credentials`. Unowned MCP server OAuth reference (resource set, no owner): the text of the spec scenario, no "Edit", no "Connect". `GET`/`POST /credentials/{id}` edits of an owned or unowned MCP reference answer `409` with "Change this credential reference in the form of MCP server `<name>`." or the unowned text.

### D8: Discovery without RFC 9207

`discovery.rs` drops the `authorization_response_iss_parameter_supported` check, the `NoIssuerParameter` variant and its text; the metadata field stays parsed for nothing and is removed. Registration (`oauth/registration.rs`) already takes `redirect_uri` from the caller; the caller passes D1's URI.

### D9: e2e

Each Forgejo OAuth e2e test reads the redirect URI the form shows, registers an OAuth application of its own with it through Forgejo's API, stores its client secret in a Secret of its own and fills the form with them before it saves the credential. (Forgejo's API issues a new client secret on every change of an application, so changing the redirect URI of one shared application would break its Secret.) The setup no longer creates an application. The MCP OAuth e2e tests create their servers through the server form.

## Risks / Trade-offs

- [Every Forgejo OAuth application must change its redirect URI] → pre-MVP and one installation; the credential page shows the new URI. No `upgrades.md` section in this change (the user adds it).
- [Callback URLs now carry the credential ID] → the ID is not secret; the session state still decides.
- [Server form grows] → the OAuth fields only show with "OAuth"; the moved code keeps its own module.
- [Automatic clients registered with the old URI] → the migration deletes them (D10); saving the server registers again.
- [Kaneo issues no refresh token] → its grant expires and the server needs a new connect; known, unchanged.

## Migration Plan

D10, one migration:

1. `ALTER TABLE mcp_servers ADD COLUMN owns_credential BOOLEAN NOT NULL DEFAULT false`; set it to `true` for servers whose credential reference has an OAuth client with a resource; create the partial unique index (a reference used by two servers keeps `false` on all but the oldest).
2. `UPDATE oauth_clients SET block_private_addresses = NOT s.private_network` for owned clients.
3. `DELETE FROM oauth_clients WHERE registered_automatically` (grants cascade): they were registered with `/oauth/callback`.

Rollback: an older image ignores `owns_credential`, but its callback route is gone from the registered URIs; rolling back means registering the old URI again. Unowned MCP server OAuth references stay and can be deleted.
