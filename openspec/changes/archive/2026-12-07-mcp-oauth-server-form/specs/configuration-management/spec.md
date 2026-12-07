## ADDED Requirements

### Requirement: Deleting a credential reference
Each row of the credentials list SHALL end with a trash icon button labeled "Delete credential reference `<name>`" that asks "Delete credential reference `<name>`?" before it deletes. A reference that a project, model provider or MCP server uses SHALL NOT be deleted; the list SHALL name them in an alert between the page header and the table. Deleting an `oauth` reference SHALL delete its OAuth client and grant. Every deletion SHALL be audited as `credential_ref.delete`.

#### Scenario: Delete an unused reference
- **WHEN** a board member deletes `old-key`, which nothing uses, and confirms
- **THEN** the row is gone, the audit entry `credential_ref.delete` names the board member and `old-key`, and the Secret in the secret store is untouched

#### Scenario: Delete a used reference
- **WHEN** a board member deletes `forge-bot`, the forge credential of project `DF` and the credential of model provider `anthropic`
- **THEN** nothing is deleted and the list shows the alert "Credential reference forge-bot is used by project DF and model provider anthropic."

#### Scenario: Delete a connected OAuth reference
- **WHEN** a board member deletes `forgejo-old`, an unused Forgejo OAuth application that is connected, and confirms
- **THEN** the reference, its OAuth client and its grant are gone, and no request reaches Forgejo

#### Scenario: Delete button in the row
- **WHEN** a board member clicks the delete button in the row of `old-key`
- **THEN** the confirmation "Delete credential reference old-key?" appears and the edit modal of `old-key` does not open

### Requirement: Credential reference owned by an MCP server
A credential reference that an MCP server owns SHALL be changed and deleted only with that server. Its page SHALL show "Owned by MCP server `<name>`" below the subtitle and its connection, and no "Edit". Deleting it from the credentials list SHALL be refused.

#### Scenario: Page of an owned reference
- **WHEN** an admin opens `linear-oauth`, owned by server `linear`
- **THEN** the page shows "Owned by MCP server `linear`" with `linear` linking to the form of `linear`, the buttons "Edit MCP server" and "Delete MCP server", and no "Edit"

### Requirement: Server actions on an owned credential's page
For an admin, the server name on the page of an owned credential reference SHALL link to the server's form, and the header SHALL show the buttons "Edit MCP server" (pencil icon) and "Delete MCP server" (trash icon, danger style). A board member without `admin` SHALL see the server name as text and neither button.

#### Scenario: Page of an owned reference for a board member
- **WHEN** a board member without the `admin` role opens `linear-oauth`
- **THEN** the page shows "Owned by MCP server `linear`" without a link, and neither "Edit MCP server" nor "Delete MCP server"

#### Scenario: Delete the MCP server from its credential
- **WHEN** an admin activates "Delete MCP server" on the page of `linear-oauth` and confirms "Delete MCP server linear? Its credential reference linear-oauth is deleted with it."
- **THEN** server `linear` and `linear-oauth` are deleted as by the delete on the MCP servers page, and the browser goes to the credentials list; when a project enables `linear`, the deletion is refused with the same alert as on the MCP servers page

#### Scenario: Delete an owned reference
- **WHEN** a board member deletes `linear-oauth` in the credentials list
- **THEN** nothing is deleted and the list shows the alert "Credential reference linear-oauth belongs to MCP server linear. Delete the MCP server instead."

#### Scenario: Edit of an owned reference
- **WHEN** the edit form of `linear-oauth` is requested or submitted directly
- **THEN** the answer refuses it with "Change this credential reference in the form of MCP server linear." and nothing is stored

#### Scenario: Unowned MCP server OAuth reference
- **WHEN** a board member opens `notion-oauth`, an MCP server OAuth credential reference that no server owns
- **THEN** the page shows "Not owned by an MCP server; delete it, or create the MCP server with OAuth." below the subtitle, no header button, its connection state in the "Connection" section ("Not connected" when it has no grant) without "Connect", "Connect again" or "Disconnect", no "Private network" row in "Settings", and the list offers its delete button

## MODIFIED Requirements

### Requirement: Credential kinds per consumer
A forge credential SHALL accept `token`, `github-app` and a Forgejo OAuth application on its route; model providers only `token`; MCP servers `token` and the MCP server OAuth credential reference they own. Each picker SHALL offer only what its consumer accepts, saving another SHALL fail at the field, and a reference SHALL NOT change to a kind a current consumer does not accept, also when both saves happen at once.

#### Scenario: Picker of a model provider
- **WHEN** a board member opens the model provider form and `gh-app` has kind `github-app`
- **THEN** the credential picker does not offer `gh-app`

#### Scenario: Forged form submission
- **WHEN** a model provider form is submitted with the id of `gh-app`
- **THEN** the form shows "This credential reference is not a token." at the credential field and nothing is stored

#### Scenario: Forge credential picker
- **WHEN** a board member opens the project form
- **THEN** the forge credential picker offers the `token` references and `gh-app`

#### Scenario: Kind change of a used reference
- **WHEN** `claude-key` is the credential of model provider `anthropic` and a board member changes it to "GitHub App" in the dialog "Edit credential reference"
- **THEN** the form shows "Model provider anthropic uses this reference and accepts only tokens." at the field "Kind" with the field's error border, and nothing is stored

#### Scenario: Kind change and assignment at once
- **WHEN** one save assigns `claude-key` to a model provider while another save changes `claude-key` to "GitHub App"
- **THEN** exactly one of the two saves succeeds, and `claude-key` is never a `github-app` reference used by a model provider

#### Scenario: Picker of an MCP server
- **WHEN** an admin opens server `linear` with "Token"
- **THEN** the credential picker offers the `token` references, and not `linear-oauth`, `forgejo-app` or `notion-oauth`

#### Scenario: Forged MCP server submission
- **WHEN** the MCP server form of `linear` is submitted with "Token" and the id of `notion-oauth`
- **THEN** the form shows "This credential reference is not a token." at the credential field and nothing is stored

### Requirement: OAuth credential references in the list
The credentials list SHALL show a credential reference of kind `oauth` with its name and the kind "OAuth" as a chip next to the name, and below them its OAuth client's full resource URL, or the host of its token endpoint when the client has no resource, both in monospace, or "not connected" in italic when it has no OAuth client.

#### Scenario: Connected OAuth credential
- **WHEN** a board member opens the credentials list and `docs-mcp` is an `oauth` reference whose client has resource `https://mcp.example.com/mcp`
- **THEN** its row shows `docs-mcp` with the chip "OAuth" next to it and, below them, `https://mcp.example.com/mcp` in monospace, and no token

#### Scenario: Connected without resource
- **WHEN** `forgejo-app` is an `oauth` reference whose client has no resource and token endpoint `https://git.example.com/login/oauth/access_token`
- **THEN** its row shows `forgejo-app` with the chip "OAuth" and, below them, `git.example.com` in monospace

#### Scenario: Not connected
- **WHEN** a board member opens the credentials list and `forgejo-app` is an `oauth` reference without OAuth client
- **THEN** its row shows `forgejo-app` with the chip "OAuth" and, below them, "not connected" in italic, not in monospace

#### Scenario: No OAuth kind in the form
- **WHEN** the credential form is rendered
- **THEN** it offers no kind named "OAuth" or "MCP server OAuth"; `oauth` references are created only as "Forgejo OAuth application" in this form or by an MCP server with "OAuth"

#### Scenario: Not offered in pickers
- **WHEN** a board member opens the project form and `docs-mcp` is an MCP server OAuth credential reference
- **THEN** the forge credential picker does not offer `docs-mcp`

### Requirement: Forgejo OAuth application in the credential form
When a route is served by the Forgejo plugin, the credential form SHALL offer the kind "Forgejo OAuth application" with the fields "Forgejo" (a select of the API URLs of those routes), "Client ID", an optional "Client secret" secret reference, and the read-only redirect URI `<publicUrl>/oauth/callback/<credential-id>` to register in Forgejo, shown before the first save. Saving SHALL store the reference without a grant.

#### Scenario: Fields
- **WHEN** a board member chooses "Forgejo OAuth application" in the field "Kind"
- **THEN** the form shows, in this order: "Name", "Kind", "Forgejo" with the hint "Board members' browsers must reach this Forgejo URL.", "Client ID", "Client secret (optional)" with the hint "Leave empty for a public client; PKCE protects it.", the read-only "Redirect URI" `https://df.example.org/oauth/callback/<credential-id>` in full (wrapping inside the field, not cut off) with a copy button and the hint "Register this URI in the Forgejo application.", and "Scopes" `read:user write:repository write:issue` as text with the hint "Forgejo limits the token to these scopes."

#### Scenario: Create
- **WHEN** a board member saves `forgejo-app` with Forgejo `https://git.example.org`, client ID `abc` and client secret `k8s://forgejo-oauth/secret`
- **THEN** the reference is stored with kind `oauth` and the credential ID of the redirect URI the form showed, its page shows "Not connected", the button "Connect" and that redirect URI, and the audit entry holds the client ID and the secret reference but no value

#### Scenario: No Forgejo route
- **WHEN** no route is served by the Forgejo plugin
- **THEN** the field "Kind" does not offer "Forgejo OAuth application"

#### Scenario: Forgejo URL of no route
- **WHEN** a Forgejo OAuth application is submitted with Forgejo `https://evil.example.com`, which no Forgejo route has
- **THEN** the form shows "Choose one of the offered Forgejo instances." at the field and nothing is stored

#### Scenario: Missing client ID
- **WHEN** a Forgejo OAuth application is submitted with an empty client ID
- **THEN** the form shows "Enter the client ID of the Forgejo application." at the field and nothing is stored

### Requirement: OAuth kind is fixed
The kind of a credential reference SHALL NOT change to or from `oauth`, and an `oauth` reference SHALL NOT change between "Forgejo OAuth application" and "MCP server OAuth". Changing the Forgejo instance or the client ID of an `oauth` reference SHALL delete its grant; changing only its client secret reference SHALL keep the grant. A Forgejo instance change SHALL be refused while a project that uses the reference is not on a route with the new instance.

#### Scenario: Token to OAuth
- **WHEN** a board member submits the edit of token reference `forgejo-bot` with kind "Forgejo OAuth application"
- **THEN** the form shows "Create a new credential reference for another kind." at the field "Kind" and nothing is stored

#### Scenario: New client ID
- **WHEN** a board member changes the client ID of the connected `forgejo-app` and saves
- **THEN** its grant is deleted and its page shows "Not connected" without a board alert

#### Scenario: Forgejo instance change while a project uses it
- **WHEN** project `web` on `git.example.org` uses `forgejo-app`, and a board member changes its Forgejo to `https://codeberg.org`
- **THEN** the form shows "Project `web` is on another forge." at the field "Forgejo" and nothing is stored

#### Scenario: New client secret reference
- **WHEN** a board member changes only the client secret reference of the connected `forgejo-app`
- **THEN** it stays connected with the same account

#### Scenario: OAuth to token
- **WHEN** a board member submits the edit of `forgejo-app` with kind "Token"
- **THEN** the form shows "Create a new credential reference for another kind." at the field "Kind" and nothing is stored

#### Scenario: Forgejo OAuth to MCP server OAuth
- **WHEN** a forged edit of `forgejo-app` is submitted with the kind value of "MCP server OAuth"
- **THEN** the form shows "Create a new credential reference for another kind." at the field "Kind" and nothing is stored

### Requirement: Connection state of OAuth credentials
The credentials list and the credential's page SHALL show the connection state of an `oauth` reference: "Not connected", "Connected as `<account>`" (for an MCP server OAuth credential reference, which has no account: "Connected") with the access token's expiry on the page, or "Authorization needed" with its reason and time, in the failed tone.

#### Scenario: Connected row
- **WHEN** `forgejo-app` on `https://git.example.org` is connected as `df-bot`
- **THEN** its list row shows the chip "OAuth" after the name and `git.example.org · Connected as df-bot` on its second line

#### Scenario: Authorization needed row
- **WHEN** `forgejo-app` needs authorization since 3 December, 09:12, because the refresh token was rejected
- **THEN** its list row shows `git.example.org ·` and a chip "Authorization needed" in the failed tone on its second line, and its page shows "Authorization needed since 3 Dec, 09:12: the refresh token was rejected." in the failed tone, the primary button "Connect again" and the button "Disconnect"

#### Scenario: Not connected row
- **WHEN** `forgejo-new` on `https://git.example.org` has no grant and no mark
- **THEN** its list row shows `git.example.org · Not connected` on its second line, and its page shows "Not connected" and the primary button "Connect"

#### Scenario: Connected page
- **WHEN** `forgejo-app` is connected as `df-bot` and its access token expires at 14:32
- **THEN** its page shows the name with the chip "OAuth", "Forgejo OAuth application", the button "Edit", a "Connection" section with "Connected as `df-bot`" and "· token valid until 14:32" and the buttons "Connect again" and "Disconnect", and a "Settings" section with Forgejo, Client ID, Client secret, Redirect URI (with a copy button) and Scopes

#### Scenario: Connected MCP credential
- **WHEN** `linear-oauth`, owned by server `linear`, is connected and its access token expires at 14:32
- **THEN** its list row shows `https://mcp.linear.app/mcp · Connected` (the URL in monospace), and its page shows the subtitle "MCP server OAuth", "Owned by MCP server `linear`", the buttons "Edit MCP server" and "Delete MCP server" (for an admin), "Connected · token valid until 14:32" with the buttons "Connect again" and "Disconnect", and a "Settings" section with the rows "MCP server URL", "Private network" ("On" or "Off", the server's switch), "Authorization server", "Client" ("Registered automatically", "Registered client" or "Client credentials (no sign-in)"), "Client ID", "Client secret" (the secret reference with the client authentication, "stored encrypted" for a secret from registration, or "none (public client)"), "Redirect URI" (`https://df.example.org/oauth/callback/<id of linear-oauth>` on one line with a copy button; not for client credentials) and "Scopes"

#### Scenario: Client credentials page
- **WHEN** `agw-oauth` uses client credentials and is connected
- **THEN** its page shows "Connected · token valid until" with the expiry, the client choice "Client credentials", and the button "Edit MCP server" and no "Connect again" or "Disconnect"

## REMOVED Requirements

### Requirement: MCP server OAuth in the credential form
**Reason**: The MCP server form creates and changes the server's OAuth credential reference (`mcp-servers`, "Authentication of a server", "OAuth client fields of a server", "OAuth credential reference owned by its server").
**Migration**: Create an OAuth MCP server with "OAuth" in the MCP server form; existing references a server uses become owned by it.

### Requirement: Field of an MCP server OAuth discovery error
**Reason**: Moved to the MCP server form (`mcp-servers`, "Field of an OAuth discovery error").
**Migration**: None; the same errors show at the server form's fields.

### Requirement: MCP server OAuth form on a phone
**Reason**: Moved to the MCP server form (`mcp-servers`, "OAuth server form on a phone").
**Migration**: None.

### Requirement: Private network of an MCP server OAuth credential reference
**Reason**: The server's own "Private network" switch, which only admins change, now covers the control plane's OAuth requests (`mcp-servers`, "Private network of an OAuth server").
**Migration**: The migration sets the OAuth requests of an owned credential reference to follow its server's switch; an admin turns the server's switch on where the authorization server is on a private address.

### Requirement: Editing an MCP server OAuth credential reference
**Reason**: The OAuth settings are edited in the server form (`mcp-servers`, "Editing the OAuth settings of a server", "URL of an OAuth server"); the URL can no longer differ from the server's.
**Migration**: None.
