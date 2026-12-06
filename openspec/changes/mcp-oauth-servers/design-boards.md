# Design boards: mcp-oauth-servers

- Status: approved (2026-12-05)
- Tokens added: none
- Components added or changed: none
- Pages added: "Config - Credentials MCP OAuth" ("Config - Credentials" is at its page budget)

## Boards

| Board (page / name) | Route | Data | Viewport |
|---|---|---|---|
| Config - MCP Servers / MCP servers · list, OAuth states | `/mcp-servers` | manual seed (not built): servers `linear` (`linear-oauth`, authorization needed, refresh token rejected), `notion` (`notion-oauth`, connected), `sentry` (`sentry-oauth`, no grant), `agw-tools` with "Private network" (`agw-oauth`, client credentials, refused). Partial board: main column only | 1350 |
| Config - MCP Servers / MCP servers · edit, OAuth credential | `/mcp-servers/<id>/edit` | `linear` with `linear-oauth` (resource `https://mcp.linear.app/mcp`, connected); URL changed to `https://mcp2.linear.app/mcp`, saved. Partial board: modal only | 1440 |
| Config - Credentials MCP OAuth / Credentials · new, MCP server OAuth | `/credentials/new` | `publicUrl` `https://df.example.org`; "New credential reference" clicked, name `linear-oauth`, kind "MCP server OAuth", URL `https://mcp.linear.app/mcp`. Partial board: dialog only | 1440 |
| Config - Credentials MCP OAuth / Credentials · new, MCP server OAuth, registered client | `/credentials/new` | as above; "Use a registered client", authorization server `https://auth.linear.app/` (metadata lists `https://auth.linear.app`), client ID `df-prod`, "Client secret (HTTP Basic)", secret `k8s://linear-oauth/client-secret`, saved. Partial board: dialog only | 1440 |
| Config - Credentials MCP OAuth / Credentials · new, MCP server OAuth, client credentials refused | `/credentials/new` | name `agw-oauth`, URL `https://agw.example.com/mcp`, "Client credentials (no sign-in)", authorization server `https://idp.example.com/realms/df`, client ID `dark-factory`, HTTP Basic, secret `k8s://agw-oauth/secret`; token endpoint answers `invalid_client`. Partial board: dialog only | 1440 |
| Config - Credentials MCP OAuth / Credentials · edit, MCP server OAuth, board member | `/credentials/<id>/edit` | login as a board member without `admin`; `wiki-oauth` with "Private network" on, used by no server; URL changed to `https://mcp.wiki2.corp.internal/mcp`, saved. Partial board: dialog only | 1440 |
| Config - Credentials MCP OAuth / Credential · MCP server OAuth, connected | `/credentials/<id>` | `linear-oauth` registered automatically (public client), scopes `read write`, connected, access token valid until 14:32 | 1350 |
| Config - Credentials MCP OAuth / Credential · client credentials, authorization needed | `/credentials/<id>` | `agw-oauth` (client credentials, scopes `tools:call`) needs authorization since 4 Dec, 10:12 (`client-rejected`). Partial board: main column only | 1350 |
| Config - Credentials MCP OAuth / Credentials · MCP OAuth rows | `/credentials` | `anthropic-api` (token), `linear-oauth` connected, `forgejo-app` connected as `df-bot`, `agw-oauth` needs authorization (client credentials), `notion-oauth` not connected; board alert for `agw-oauth`. Partial board: main column only | 1350 |

## Decisions the specs don't carry

- MCP server list row: the connection state follows the credential name on the details line, after a `·` separator: "Connected" or "Not connected" as muted text, "Authorization needed" as a chip in the failed tone (`Tone::Failed`). A link to `/credentials/{id}` follows, underlined, weight 500: "Connect" (not connected), "Connect again" (authorization needed, sign-in client), "Open credential" (authorization needed, client credentials); no link when connected. Token servers show no state.
- MCP server form with an `oauth` credential: the picker option reads `<name> (MCP server OAuth)`; below the picker, the state in muted 12 px text and an underlined link "Open credential" (`Connected · Open credential`); the field "Credential scheme" is read-only (sunk fill as the read-only Name field, no chevron) with "Bearer" and the hint "Always Bearer for OAuth credentials."; the header-name and query fields are hidden.
- Credential form "MCP server OAuth": "Private network" is a checkbox like the MCP server form's, not a toggle switch. Read-only for non-admins: the checkbox and its label at 60 % opacity, hint prefixed with "Only admins change this.".
- "Client" is a radio group (16 px circles; checked: `accent` ring 5 px around a `panel` centre; unchecked: `border-strong` 1 px ring); each option has a 12 px muted hint indented 24 px under its label. The sub-fields of the chosen option ("Authorization server", "Client ID", "Client authentication", "Client secret") sit below that option, indented 24 px, 16 px apart. Only the chosen option shows its sub-fields.
- URL and authorization server values are monospace in inputs, list rows and the "Settings" section; plain-word values ("Off", "Registered automatically", "none (public client)") are Inter.
- A refused client credentials save puts the error text once below the sub-fields, and the error border on "Client ID" and "Client secret".
- "Scopes (optional)" is a plain text input with placeholder `e.g. read write`.
- Credential page of a client credentials credential that needs authorization: the header keeps its "Edit" button; the "Connection" section adds a primary "Edit" as the next step.
- The run view's outcome badge `not-authorized` uses `Tone::Failed`, like `rejected` (`mcp_tone` in `crates/df-web/src/task_pages/view.rs`); no board.
- MCP server form, states other than "Connected": the same chip or text and link as the server's list row (spec scenario "Other states in the server form"); not drawn.
- Phone (390 px): no boards. The credential form opens as a full-height sheet (`DialogStyle::Form`, as every credential form); the radio sub-fields keep their 24 px indent.
- No visual change: the board alert (existing style; text and link per the specs), the forge credential picker (fewer options).
