# Spec Delta

## ADDED Requirements

### Requirement: Forgejo OAuth application in the credential form
When a route is served by the Forgejo plugin, the credential form SHALL offer the kind "Forgejo OAuth application" with the fields "Forgejo" (a select of the API URLs of those routes), "Client ID", an optional "Client secret" secret reference, and the read-only redirect URI `<publicUrl>/oauth/callback` to register in Forgejo. Saving SHALL store the reference without a grant.

#### Scenario: Fields
- **WHEN** a board member chooses "Forgejo OAuth application" in the field "Kind"
- **THEN** the form shows, in this order: "Name", "Kind", "Forgejo" with the hint "Board members' browsers must reach this Forgejo URL.", "Client ID", "Client secret (optional)" with the hint "Leave empty for a public client; PKCE protects it.", the read-only "Redirect URI" `https://df.example.org/oauth/callback` with a copy button and the hint "Register this URI in the Forgejo application.", and "Scopes" `read:user write:repository write:issue` as text with the hint "Forgejo limits the token to these scopes."

#### Scenario: Create
- **WHEN** a board member saves `forgejo-app` with Forgejo `https://git.example.org`, client ID `abc` and client secret `k8s://forgejo-oauth/secret`
- **THEN** the reference is stored with kind `oauth`, its page shows "Not connected" and the button "Connect", and the audit entry holds the client ID and the secret reference but no value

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
The kind of a credential reference SHALL NOT change to or from `oauth`. Changing the Forgejo instance or the client ID of an `oauth` reference SHALL delete its grant; changing only its client secret reference SHALL keep the grant. A Forgejo instance change SHALL be refused while a project that uses the reference is not on a route with the new instance.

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

### Requirement: Connection state of OAuth credentials
The credentials list and the credential's page SHALL show the connection state of an `oauth` reference: "Not connected", "Connected as `<account>`" with the access token's expiry on the page, or "Authorization needed" with its reason and time, in the failed tone.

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

### Requirement: Forgejo OAuth credential as a project's forge credential
The project's forge credential picker SHALL offer an `oauth` reference only when its issuer is the API URL of the Forgejo route that serves the project's repository; the save handler SHALL check the same.

#### Scenario: Picker on the matching forge
- **WHEN** a project's repository is on `git.example.org`, served by the Forgejo route with API URL `https://git.example.org`
- **THEN** the forge credential picker offers `forgejo-app`, whose issuer is `https://git.example.org`

#### Scenario: Forged submission for another forge
- **WHEN** a project on `codeberg.org` is submitted with the id of `forgejo-app`
- **THEN** the form shows "This credential belongs to another forge." at the field and nothing is stored

#### Scenario: Not for model providers
- **WHEN** a board member opens the model provider form
- **THEN** its credential picker does not offer `forgejo-app`
