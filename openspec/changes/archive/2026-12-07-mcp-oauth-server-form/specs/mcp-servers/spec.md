## ADDED Requirements

### Requirement: Authentication of a server
The server form SHALL have the radio group "Authentication" with "Token" (default) and "OAuth". "Token" SHALL show the credential reference picker, offering token references only, and the credential scheme. "OAuth" SHALL show the OAuth client fields instead and no scheme; the server is stored with scheme `bearer`.

#### Scenario: Token fields
- **WHEN** an admin opens the form to create a server
- **THEN** "Authentication" with the radio buttons "Token" (checked) and "OAuth" side by side follows "URL", and the form shows "Credential reference" and "Credential scheme" and no OAuth field

#### Scenario: OAuth fields
- **WHEN** an admin chooses "OAuth" under "Authentication"
- **THEN** the form shows, in this order: "Client" with the radio buttons "Register Dark Factory automatically" (checked; hint "For servers that offer dynamic client registration."), "Use a registered client" (hint "A client you registered at the authorization server.") and "Client credentials (no sign-in)" (hint "For machine clients, such as an MCP gateway."), "Scopes (optional)" with the placeholder `e.g. read write` and the hint "Leave empty to request what the server asks for.", and the read-only "Redirect URI" `https://df.example.org/oauth/callback/<credential-id>` with a copy button and the hint "Register this URI when you register a client yourself."; "Credential reference" and "Credential scheme" are hidden

#### Scenario: Picker offers tokens only
- **WHEN** an admin opens the form while `linear-oauth` (owned by `linear`) and the token reference `context7-key` exist
- **THEN** the credential reference picker offers `context7-key` and not `linear-oauth`

### Requirement: OAuth client fields of a server
"Use a registered client" and "Client credentials (no sign-in)" SHALL show their sub-fields below the chosen option, indented: "Authorization server", "Client ID", "Client authentication" and "Client secret". A client secret SHALL be a secret reference, checked with its secret store before saving; the redirect URI SHALL be hidden for client credentials.

#### Scenario: Fields of a client with a secret
- **WHEN** an admin chooses "Use a registered client" or "Client credentials (no sign-in)"
- **THEN** the form shows below the chosen radio button, indented: "Authorization server", "Client ID", "Client authentication" ("Client secret (HTTP Basic)" or "Client secret (form post)", and for "Use a registered client" also "None (public client)") and "Client secret" with the hint "Sent only to the authorization server above."; for "Client credentials (no sign-in)" the form shows no "Redirect URI"

#### Scenario: Pre-registered confidential client
- **WHEN** an admin saves server `linear` with "Use a registered client", authorization server `https://auth.linear.app`, client ID `df-prod`, "Client secret (HTTP Basic)" and secret reference `k8s://linear-oauth/client-secret`
- **THEN** the OAuth client stores the secret reference, not a value, and the reference is checked with the secret store before saving

### Requirement: OAuth credential reference owned by its server
Saving a server with "OAuth" SHALL run discovery and store, in one transaction, the server and its own credential reference `<server name>-oauth` of kind `oauth` with the OAuth client, without a grant. The server SHALL own it: switching the server to "Token" or deleting it SHALL delete the reference with its OAuth client and grant. A taken name SHALL be refused at "Name".

#### Scenario: Create an OAuth server
- **WHEN** an admin saves server `linear` with URL `https://mcp.linear.app/mcp`, "OAuth" and "Register Dark Factory automatically"
- **THEN** the server is stored with scheme `bearer` and the credential reference `linear-oauth`, whose OAuth client has resource `https://mcp.linear.app/mcp`, the discovered issuer and endpoints and the registered client ID, the list row of `linear` shows "Not connected" and "Connect", and the audit entry `mcp_server.create` names `linear-oauth`

#### Scenario: Name taken
- **WHEN** an admin creates server `linear` with "OAuth" while a credential reference named `linear-oauth` exists
- **THEN** the form shows "A credential reference named `linear-oauth` already exists." at the field "Name", no discovery request is made and nothing is stored

#### Scenario: Delete an OAuth server
- **WHEN** an admin deletes server `linear`, which no project enables and whose `linear-oauth` is connected
- **THEN** the server, `linear-oauth`, its OAuth client and its grant are gone, and the audit entry `mcp_server.delete` names `linear-oauth`

#### Scenario: Switch to a token
- **WHEN** an admin saves server `linear` with "Token" and the token reference `linear-key`
- **THEN** the server uses `linear-key`, and `linear-oauth` with its OAuth client and grant is deleted in the same save

#### Scenario: Discovery fails
- **WHEN** an admin saves server `linear` with "OAuth" and discovery fails
- **THEN** the form shows the error at its field, and neither the server nor a credential reference is stored or changed

### Requirement: Field of an OAuth discovery error
A discovery or registration error of the server form SHALL show at one field: an error about the MCP server or its protected resource metadata at "URL"; an error about the authorization server or its requests at "Authorization server" when the admin entered one, otherwise at "URL"; a missing registration endpoint at "Client".

#### Scenario: Authorization server error with an entered server
- **WHEN** an admin saves "Use a registered client" with authorization server `https://auth.example.com`, whose metadata has no `code_challenge_methods_supported`
- **THEN** the PKCE error shows at the field "Authorization server" with its error border, and "URL" shows no error

#### Scenario: Authorization server error with automatic registration
- **WHEN** an admin saves "Register Dark Factory automatically" and the authorization server named by the MCP server has no `code_challenge_methods_supported`
- **THEN** the PKCE error shows at the field "URL"

### Requirement: Editing the OAuth settings of a server
Saving a server with "OAuth" and another canonical URL, another client choice or other scopes SHALL run discovery again and replace the OAuth client of its credential reference, which deletes the grant. For a sign-in client, changing only "Private network", query parameters or the client secret reference SHALL keep the grant. A save of a server whose credential has no OAuth client SHALL run discovery.

#### Scenario: Other scopes
- **WHEN** an admin changes the scopes of server `linear`, whose `linear-oauth` is connected, to `read write`
- **THEN** discovery runs again, the OAuth client is replaced, the grant is deleted and `linear` shows "Not connected" without a board alert

#### Scenario: Only the client secret reference
- **WHEN** an admin changes only the client secret reference of server `linear`, which uses a registered client and is connected
- **THEN** `linear-oauth` stays connected with the same grant

#### Scenario: Client missing
- **WHEN** an admin saves server `linear` without a change while `linear-oauth` has no OAuth client
- **THEN** discovery and registration run and `linear-oauth` shows "Not connected" with "Connect"

### Requirement: Private network of an OAuth server
The "Private network" switch of a server with "OAuth" SHALL also cover every request the control plane makes for its credential reference: the probe of the server URL, metadata, registration and token requests.

#### Scenario: Internal OAuth server
- **WHEN** an admin saves server `wiki` with URL `https://mcp.wiki.corp.internal/mcp`, "OAuth" and "Private network" on, and its authorization server resolves to `10.0.0.5`
- **THEN** discovery reaches it and the server is stored with `wiki-oauth`

#### Scenario: Internal OAuth server without the switch
- **WHEN** an admin saves the same server with "Private network" off
- **THEN** the form shows the blocked address at the field "URL" and nothing is stored

#### Scenario: Private network hint
- **WHEN** an admin opens the server form
- **THEN** "Private network" has the hint "Skips the check that refuses private, link-local and loopback addresses, for the gateway and for the control plane's OAuth requests (discovery, registration, tokens). Only for servers on internal names in DNS you control: it also allows localhost and the gateway's own ports."

### Requirement: OAuth server form on a phone
Below 768 px the server form with "OAuth" SHALL open as a full-height sheet, like the other configuration forms, with the same fields in the same order, one per row.

#### Scenario: Form on a phone
- **WHEN** an admin opens "New MCP server" at 390 px width and chooses "OAuth"
- **THEN** the form opens as a full-height sheet with the same fields in the same order, one per row, and the sub-fields of the chosen client indented below it

## MODIFIED Requirements

### Requirement: MCP server registration
Users with the roles `board-member` and `admin` (admins) SHALL list, create, edit and delete MCP servers with a name, an upstream URL (MCP Streamable HTTP), an authentication ("Token": a token credential reference and a credential scheme; "OAuth": an OAuth client in the server's own credential reference, scheme always `bearer`) and a "Private network" switch (default off). Changes SHALL be audited (`mcp_server.create`, `mcp_server.update`, `mcp_server.delete`).

#### Scenario: Register Context7
- **WHEN** an admin creates server `context7` with URL `https://mcp.context7.com/mcp`, "Token", credential reference `context7-key` and scheme `header` with name `CONTEXT7_API_KEY`
- **THEN** the server is stored with "Private network" off, and an audit entry `mcp_server.create` names it

#### Scenario: Register an internal server
- **WHEN** an admin creates server `wiki` with URL `https://mcp.wiki.corp.internal/mcp` and switches "Private network" on
- **THEN** the server is stored, and the gateway connects to it although its name resolves to a private address

#### Scenario: Board member without admin
- **WHEN** a signed-in board member without the `admin` role opens the MCP servers page or posts its form
- **THEN** the request is refused with 403 "Your account lacks the role `admin`."

#### Scenario: Register an OAuth server
- **WHEN** an admin creates server `linear` with URL `https://mcp.linear.app/mcp` and "OAuth"
- **THEN** the server is stored with scheme `bearer` and its credential reference `linear-oauth`, and the header and query fields are not shown

### Requirement: Credentials stay write-only
A server with "Token" SHALL reference an existing token credential reference; no server SHALL hold or display a secret value. The credential SHALL never be sent to a sandbox. A credential reference used by a server SHALL NOT be deletable.

#### Scenario: Server page
- **WHEN** an admin opens server `context7`
- **THEN** the page and the credential picker show the credential reference as `<name> (<secret reference>)`, for example `context7-key (k8s://context7/key)`, but no value

#### Scenario: Delete a used credential reference
- **WHEN** a board member deletes credential reference `context7-key` while `context7` uses it
- **THEN** the deletion is refused with "MCP server context7 uses this credential reference." and `context7` keeps its credential reference

### Requirement: Write tools warning
The server form SHALL state that agents, in tasks and chats, get every tool the server offers with its unreviewed description, including tools that write; that those writes bypass the Git proxy's push checks and the factory's approvals; that the credential's scope is the effective permission; and that a forge token with write access must not be used.

#### Scenario: Form text
- **WHEN** an admin opens the form to create a server
- **THEN** the form shows, under "Authentication" and its fields, the warning "Agents get every tool of this server, including tools that write" with "In tasks and chats, agents see every tool the server offers, with its unreviewed description. Writes bypass the Git proxy's push checks and the factory's approvals. The credential's scope is the effective permission: use a read-only token where possible, and never a forge token with write access."

#### Scenario: URL note
- **WHEN** an admin opens the form to create a server
- **THEN** the URL field says "MCP Streamable HTTP endpoint; path and query parameters are kept. The URL is not secret: it is stored and shown here. A token belongs into the credential reference, not into the URL."

#### Scenario: Scheme preview
- **WHEN** an admin chooses scheme "Query parameter" with name `token` for the URL `https://design.example.com/mcp/stream?file=abc`
- **THEN** the form shows under "Sent to" the URL ending `?file=abc&token=<value>` and "The upstream and proxies in front of it may log full URLs, query included. Prefer Bearer or Header when the server supports them."; with "Bearer" it shows "Sent as Authorization: Bearer <value>."

#### Scenario: Server list
- **WHEN** an admin opens the MCP servers page with `context7` enabled for DF and DOC and `wiki` with "Private network" on
- **THEN** the "MCP servers" page lists each server with its URL as entered, its scheme, its credential reference and the projects that enable it ("DF, DOC", or "no project"), and `wiki` carries the badge "Private network"

#### Scenario: No servers
- **WHEN** no MCP server is registered
- **THEN** the page shows "No MCP servers yet" and a "New MCP server" button

### Requirement: Connection state of OAuth servers
The MCP server list and the server form SHALL show, for a server with "OAuth", its credential's connection state ("Connected", "Not connected", "Authorization needed"). "Connect" and "Connect again" SHALL start the connect and return to the MCP server list, also when activated in the server form; "Open credential" SHALL link to the credential's page.

#### Scenario: Authorization needed
- **WHEN** the refresh token of `linear-oauth` was rejected
- **THEN** the MCP servers page shows on the second line of `linear`, after the credential `linear-oauth` and a `·`, the chip "Authorization needed" in the failed tone and the button "Connect again"

#### Scenario: Connected and not connected rows
- **WHEN** `notion-oauth` of server `notion` is connected and `sentry-oauth` of server `sentry` has no grant and no mark
- **THEN** the second line of `notion` ends with `· Connected` without a button, and the one of `sentry` with `· Not connected` and the button "Connect"

#### Scenario: State in the server form
- **WHEN** an admin opens the form of `linear` while `linear-oauth` is connected
- **THEN** below "Authentication" the form shows "Connected ·" and the link "Open credential" to `linear-oauth`

#### Scenario: Other states in the server form
- **WHEN** an admin opens the form of a server whose credential is not connected, needs authorization (sign-in client), or needs authorization (client credentials)
- **THEN** below "Authentication" the form shows the same state and action as the server's list row: "Not connected ·" with the button "Connect", the chip "Authorization needed" in the failed tone with the button "Connect again", or the chip with the link "Open credential"

### Requirement: URL of an OAuth server
Changing the URL of a server with "OAuth" to another canonical URL SHALL run discovery for the new URL and replace the OAuth client of its credential reference, which deletes the grant. A change of query parameters only SHALL keep the client and the grant.

#### Scenario: New host
- **WHEN** an admin changes the URL of `linear` to `https://mcp2.linear.app/mcp`
- **THEN** discovery runs for the new URL, `linear-oauth` gets an OAuth client with resource `https://mcp2.linear.app/mcp`, its grant is deleted and `linear` shows "Not connected"

#### Scenario: Query parameter added
- **WHEN** an admin adds `?team=core` to the URL of `linear`
- **THEN** the server is saved and keeps its credential, OAuth client and grant
