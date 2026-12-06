# Spec Delta

## ADDED Requirements

### Requirement: MCP server OAuth in the credential form
The credential form SHALL offer the kind "MCP server OAuth" with the fields "MCP server URL", "Private network", "Client" ("Register Dark Factory automatically", "Use a registered client", or "Client credentials (no sign-in)"; the last two with client ID, client authentication and secret reference, and the authorization server whenever a secret is given), "Scopes" (optional) and the read-only redirect URI. Saving SHALL run discovery and store the reference with its OAuth client, without a grant.

#### Scenario: Fields
- **WHEN** a board member chooses "MCP server OAuth" in the field "Kind"
- **THEN** the form shows, in this order: "Name", "Kind", "MCP server URL" with the hint "MCP Streamable HTTP endpoint. Saving discovers its authorization server.", the checkbox "Private network" with the hint "Allow the MCP server and its authorization server on private addresses. Only for servers in networks you control.", "Client" with the radio buttons "Register Dark Factory automatically" (checked; hint "For servers that offer dynamic client registration."), "Use a registered client" (hint "A client you registered at the authorization server.") and "Client credentials (no sign-in)" (hint "For machine clients, such as an MCP gateway."), "Scopes (optional)" with the placeholder `e.g. read write` and the hint "Leave empty to request what the server asks for.", and the read-only "Redirect URI" `https://df.example.org/oauth/callback` with a copy button and the hint "Register this URI when you register a client yourself."

#### Scenario: Fields of a client with a secret
- **WHEN** a board member chooses "Use a registered client" or "Client credentials (no sign-in)"
- **THEN** the form shows below the chosen radio button, indented: "Authorization server", "Client ID", "Client authentication" ("Client secret (HTTP Basic)" or "Client secret (form post)", and for "Use a registered client" also "None (public client)") and "Client secret" with the hint "Sent only to the authorization server above."; for "Client credentials (no sign-in)" the form shows no "Redirect URI"

#### Scenario: Create
- **WHEN** a board member saves `linear-oauth` with URL `https://mcp.linear.app/mcp` and "Register Dark Factory automatically"
- **THEN** the reference is stored with kind `oauth`, an OAuth client with resource `https://mcp.linear.app/mcp`, the discovered issuer and endpoints and the registered client ID, and its page shows "Not connected" with "Connect"

#### Scenario: Pre-registered confidential client
- **WHEN** a board member chooses "Use a registered client" and enters authorization server `https://auth.linear.app`, client ID `df-prod`, "Client secret (HTTP Basic)" and secret reference `k8s://linear-oauth/client-secret`
- **THEN** the OAuth client stores the secret reference, not a value, and the reference is checked with the secret store before saving

### Requirement: Field of an MCP server OAuth discovery error
A discovery or registration error of the MCP server OAuth form SHALL show at one field: an error about the MCP server or its protected resource metadata at "MCP server URL"; an error about the authorization server or its requests at "Authorization server" when the person entered one, otherwise at "MCP server URL"; a missing registration endpoint at "Client".

#### Scenario: Authorization server error with an entered server
- **WHEN** a board member saves "Use a registered client" with authorization server `https://auth.example.com`, whose metadata has no `code_challenge_methods_supported`
- **THEN** the PKCE error shows at the field "Authorization server" with its error border, and "MCP server URL" shows no error

#### Scenario: Authorization server error with automatic registration
- **WHEN** a board member saves "Register Dark Factory automatically" and the authorization server named by the MCP server does not set `authorization_response_iss_parameter_supported`
- **THEN** the RFC 9207 error shows at the field "MCP server URL"

### Requirement: MCP server OAuth form on a phone
Below 768 px the MCP server OAuth form SHALL open as a full-height sheet, like the other credential forms (`DialogStyle::Form`).

#### Scenario: Form on a phone
- **WHEN** a board member opens "New credential reference" at 390 px width and chooses "MCP server OAuth"
- **THEN** the form opens as a full-height sheet with the same fields in the same order, one per row, and the sub-fields of the chosen client indented below it

### Requirement: Private network of an MCP server OAuth credential reference
Only admins SHALL turn on or keep on "Private network" of an MCP server OAuth credential reference, and only admins SHALL change the URL of one whose "Private network" is on. It SHALL be a checkbox, as in the MCP server form, and SHALL cover every request the control plane makes for it: the probe of the MCP server URL, metadata, registration and token requests.

#### Scenario: Board member without admin
- **WHEN** a board member without the role `admin` opens the form of `wiki-oauth`
- **THEN** "Private network" is shown read-only and dimmed, its hint reads "Only admins change this. Allows the MCP server and its authorization server on private addresses.", and a submitted form that turns it on is refused at the field and nothing is stored

#### Scenario: Board member edits another field
- **WHEN** a board member without the role `admin` changes the scopes of `wiki-oauth`, whose "Private network" an admin turned on
- **THEN** the save keeps "Private network" on

#### Scenario: Board member changes the URL of a private-network credential
- **WHEN** a board member without the role `admin` changes the URL of `wiki-oauth`, whose "Private network" is on and which no server uses
- **THEN** the form shows "Only admins change the URL while Private network is on." at the URL field, no request is made and nothing is stored

### Requirement: Editing an MCP server OAuth credential reference
The canonical URL of an MCP server OAuth credential reference that an MCP server uses SHALL NOT change, also when the edit and a server save happen at once. Another URL, another client choice or other scopes SHALL run discovery again and replace the OAuth client, which deletes the grant. For a sign-in client, changing only "Private network" or the client secret reference SHALL keep the grant; every save of a client credentials credential SHALL request a new token and replace the grant.

#### Scenario: New URL of a used credential
- **WHEN** a board member changes the URL of `linear-oauth`, which server `linear` uses, to `https://mcp2.linear.app/mcp`
- **THEN** the form shows "MCP server linear uses this credential with another URL." at the URL field and nothing is stored

#### Scenario: Discovery again on edit
- **WHEN** a board member changes the URL of `linear-oauth`, which no server uses, to another MCP server
- **THEN** discovery runs again, the OAuth client is replaced, its grant is deleted and the page shows "Not connected" without a board alert

#### Scenario: URL edit and server assignment at once
- **WHEN** one save changes the URL of `linear-oauth` to `https://mcp2.linear.app/mcp` while an admin saves server `linear` (URL `https://mcp.linear.app/mcp`) with `linear-oauth`
- **THEN** exactly one of the two saves succeeds, and `linear` never uses `linear-oauth` with another resource

#### Scenario: Client credentials edit
- **WHEN** a board member changes only the secret reference of `agw-oauth`, a client credentials credential
- **THEN** Dark Factory requests a token with the new secret, replaces the grant on success, and stores nothing when the token request fails

## MODIFIED Requirements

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
- **WHEN** a board member submits the edit of `forgejo-app` with kind "MCP server OAuth", or of `linear-oauth` with kind "Forgejo OAuth application"
- **THEN** the form shows "Create a new credential reference for another kind." at the field "Kind" and nothing is stored

### Requirement: Credential kinds per consumer
A forge credential SHALL accept `token`, `github-app` and a Forgejo OAuth application on its route; model providers only `token`; MCP servers `token` and MCP server OAuth credential references issued for their URL. Each picker SHALL offer only what its consumer accepts, saving another SHALL fail at the field, and a reference SHALL NOT change to a kind a current consumer does not accept, also when both saves happen at once.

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
- **WHEN** an admin opens server `linear` with URL `https://mcp.linear.app/mcp?team=core`
- **THEN** the credential picker offers the `token` references and `linear-oauth`, and not `forgejo-app` or `notion-oauth`

#### Scenario: Forged MCP server submission
- **WHEN** the MCP server form of `linear` is submitted with the id of `notion-oauth`
- **THEN** the form shows "This OAuth credential belongs to another MCP server URL." at the credential field and nothing is stored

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
- **THEN** it offers no kind named "OAuth"; `oauth` references are created only as "Forgejo OAuth application" or "MCP server OAuth"

#### Scenario: Not offered in pickers
- **WHEN** a board member opens the project form and `docs-mcp` is an MCP server OAuth credential reference
- **THEN** the forge credential picker does not offer `docs-mcp`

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
- **WHEN** `linear-oauth` is connected and its access token expires at 14:32
- **THEN** its list row shows `https://mcp.linear.app/mcp · Connected` (the URL in monospace), and its page shows the subtitle "MCP server OAuth", "Connected · token valid until 14:32" with the buttons "Connect again" and "Disconnect", and a "Settings" section with the rows "MCP server URL", "Private network" ("On" or "Off"), "Authorization server", "Client" ("Registered automatically", "Registered client" or "Client credentials (no sign-in)"), "Client ID", "Client secret" (the secret reference with the client authentication, "stored encrypted" for a secret from registration, or "none (public client)"), "Redirect URI" (not for client credentials) and "Scopes"

#### Scenario: Client credentials page
- **WHEN** `agw-oauth` uses client credentials and is connected
- **THEN** its page shows "Connected · token valid until" with the expiry, the client choice "Client credentials", and the button "Edit" and no "Connect again" or "Disconnect"

### Requirement: Forgejo OAuth credential as a project's forge credential
The project's forge credential picker SHALL offer an `oauth` reference only when its OAuth client has no resource and its issuer is the API URL of the Forgejo route that serves the project's repository; the save handler SHALL check the same.

#### Scenario: Picker on the matching forge
- **WHEN** a project's repository is on `git.example.org`, served by the Forgejo route with API URL `https://git.example.org`
- **THEN** the forge credential picker offers `forgejo-app`, whose issuer is `https://git.example.org`

#### Scenario: Forged submission for another forge
- **WHEN** a project on `codeberg.org` is submitted with the id of `forgejo-app`
- **THEN** the form shows "This credential belongs to another forge." at the field and nothing is stored

#### Scenario: Not for model providers
- **WHEN** a board member opens the model provider form
- **THEN** its credential picker does not offer `forgejo-app`

#### Scenario: MCP credential as forge credential
- **WHEN** a project on `git.example.org` is submitted with the id of `forgejo-mcp-oauth`, an MCP server OAuth credential reference whose authorization server is `https://git.example.org`
- **THEN** the form shows "This credential belongs to another forge." at the field and nothing is stored

## REMOVED Requirements

### Requirement: OAuth credential references are not edited in the form
**Reason**: Out of date since `forgejo-oauth-app`: `oauth` references have an edit form (Forgejo OAuth application, and now MCP server OAuth), and "OAuth kind is fixed" already refuses a kind change.
**Migration**: None; "OAuth kind is fixed" and "Editing an MCP server OAuth credential reference" state the rules.
