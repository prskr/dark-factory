# Design boards: mcp-oauth-server-form

- Status: approved (2026-12-07)
- Tokens added: none
- Components added or changed: none (buttons with a leading icon are detached `Button` copies with the icon of `Icon button` Pencil / Trash)
- Pages: "Config - Credentials MCP OAuth" renamed to "Config - MCP OAuth" (page table and mapping in `docs/design-workflow.md` updated)
- Boards removed (obsolete): "Config - MCP OAuth" / "Credentials · new, MCP server OAuth", "… registered client", "… client credentials refused", "Credentials · edit, MCP server OAuth, board member"; "Config - MCP Servers" / "MCP servers · edit, OAuth credential"
- Follow-up: DF-195 (icons and consistent labels on every action button)

## Boards

| Board (page / name) | Route | Data | Viewport |
|---|---|---|---|
| Config - MCP Servers / MCP servers · new, header scheme | `/mcp-servers/new` | "New MCP server" clicked, name `context7`, "Token" (default), credential `context7-key`, scheme "Header" `CONTEXT7_API_KEY`. Partial board: modal only | 1440 |
| Config - MCP OAuth / MCP servers · new, OAuth | `/mcp-servers/new` | `publicUrl` `https://df.example.org`; name `linear`, URL `https://mcp.linear.app/mcp`, "OAuth", "Register Dark Factory automatically". Partial board: modal only | 1440 |
| Config - MCP OAuth / MCP servers · new, OAuth, registered client, error | `/mcp-servers/new` | as above; "Use a registered client", authorization server `https://auth.linear.app` without `code_challenge_methods_supported`, client ID `df-prod`, "Client secret (HTTP Basic)", secret `k8s://linear-oauth/client-secret`, saved. Partial board: modal only | 1440 |
| Config - MCP OAuth / MCP servers · new, OAuth, client credentials refused | `/mcp-servers/new` | name `agw`, URL `https://agw.example.com/mcp`, "OAuth", "Client credentials (no sign-in)", authorization server `https://idp.example.com/realms/df`, client ID `dark-factory`, HTTP Basic, secret `k8s://agw-oauth/secret`; token endpoint answers `invalid_client`. Partial board: modal only | 1440 |
| Config - MCP OAuth / MCP servers · edit, OAuth, connected | `/mcp-servers/<id>/edit` | `linear` with owned `linear-oauth` (registered automatically, connected). Partial board: modal only | 1440 |
| Config - MCP OAuth / Credential · MCP server OAuth, connected | `/credentials/<id>` | login as admin; `linear-oauth` owned by `linear`, registered automatically (public client), scopes `read write`, connected, access token valid until 14:32 | 1350 |
| Config - MCP OAuth / Credential · client credentials, authorization needed | `/credentials/<id>` | login as admin; `agw-oauth` owned by `agw` (client credentials, scopes `tools:call`) needs authorization since 4 Dec, 10:12 (`client-rejected`). Partial board: main column only | 1350 |
| Config - MCP OAuth / Credential · MCP server OAuth, unowned | `/credentials/<id>` | `notion-oauth`, MCP server OAuth reference no server owns (left over by the migration), no grant. Partial board: main column only | 1350 |
| Config - MCP OAuth / Credentials · delete refused | `/credentials` | rows of "Credentials · MCP OAuth rows"; delete of `linear-oauth` confirmed. Partial board: main column only | 1350 |
| Config - Credentials / Credentials · new, Forgejo OAuth application | `/credentials/new` | as before; redirect URI with the credential ID chosen at render. Partial board: dialog only | 1440 |
| Config - Credentials / Credentials · edit, Forgejo OAuth errors | `/credentials/<id>/edit` | as before; redirect URI with the credential ID. Partial board: dialog only | 1440 |
| Config - Credentials / Credential · OAuth, connected | `/credentials/<id>` | as before; redirect URI with the credential ID | 1350 |

## Decisions the specs don't carry

- "Authentication" is a horizontal radio group (Token, OAuth; 24 px apart) directly below "URL", in the radio style of "Client" (16 px circles; checked: `accent` ring 5 px around a `panel` centre; unchecked: `border-strong` 1 px ring).
- With "OAuth", "Client", "Scopes (optional)" and "Redirect URI" take the place of the credential row, full form width (848 px), not indented. The sub-fields of the chosen client are indented 24 px and 408 px wide.
- The write-tools warning follows the fields of the chosen authentication (for "Token" after "Header name"/"Value"), then "Private network".
- Server form "Name" is half width (416 px) with its hint below, as before.
- Server form redirect URI: full value on one line (monospace 13 px fits the 848 px field), read-only sunk input with the copy button. Forgejo credential dialog (432 px field): the value wraps inside the field (`break-all`), the field grows, the copy button stays top right. Credential page: one line in "Settings".
- Edit form with "OAuth": the connection state is a 12 px line directly below the Authentication radios: muted state text, `·`, then the action. "Connected · Open credential" (underlined link, weight 500); the other states as in the server's list row; "Connect" and "Connect again" look like the link but are POST buttons with `return_to`.
- Credential page of an owned reference: "Owned by MCP server `<name>`" is a second subtitle line (muted 14 px; the name monospace, weight 500, underlined link for admins). Header buttons, admins only: "Edit MCP server" (secondary, Lucide `pencil` 14 px, 8 px gap) and "Delete MCP server" (danger, Lucide `trash`), 8 px apart. The client credentials next step is a primary "Edit MCP server" with the pencil.
- Unowned reference page: the "Not owned …" text takes the owner line; "Connection" shows the state without any action (drawn: "Not connected", muted, no dot; a reference left connected by the migration shows its state as on other credential pages); "Settings" has no "Private network" row.
- Credential page header with two buttons at 390 px: not drawn. The buttons wrap below the title (`flex-wrap`) rather than scroll the page sideways (design principle 4).
- Credentials list: every row ends with a 60 px cell holding the `Icon button` Trash (36 px ghost, `aria-label` "Delete credential reference `<name>`"), as in the model provider list. A refused delete shows the alert in the board alert's danger-soft style (circle-alert icon, no link) between page header and table.
- Delete confirmations use the browser's `hx-confirm` dialog; no board.
- Label rule (DF-195 extends it to every page): a button acting on the page's own object says only the verb; one acting on another object names it.
- Private network hint (both authentications): "Skips the check that refuses private, link-local and loopback addresses, for the gateway and for the control plane's OAuth requests (discovery, registration, tokens). Only for servers on internal names in DNS you control: it also allows localhost and the gateway's own ports."
- No board: phone (390 px): the server form with "OAuth" is the existing full-height sheet with the same fields in the same order, sub-fields keep their 24 px indent; the server list row (Connect keeps its link look); "Name taken" (existing field error style).
