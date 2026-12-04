# oauth-connect Specification

## Purpose

Lets a board member connect a credential reference of kind `oauth` through the OAuth authorization code flow with PKCE, so that Dark Factory holds an OAuth grant it refreshes itself, and makes a lost grant visible to every board member.

## ADDED Requirements

### Requirement: Connect starts the authorization
A board member SHALL start the connect of an `oauth` credential reference from its detail page. Dark Factory SHALL send the browser to the OAuth client's stored authorization endpoint with `response_type=code`, the client ID, the redirect URI `<publicUrl>/oauth/callback`, the client's scopes, a new random `state` and a PKCE `code_challenge` with method `S256`.

#### Scenario: Start
- **WHEN** a board member activates "Connect" on `forgejo-app`, whose client has authorization endpoint `https://git.example.org/login/oauth/authorize` and client ID `abc`
- **THEN** the browser goes to that endpoint with `client_id=abc`, `redirect_uri=https://df.example.org/oauth/callback`, `scope=read:user write:repository write:issue`, a `state` and a `code_challenge` of 43 characters with `code_challenge_method=S256`

#### Scenario: Two starts
- **WHEN** a board member starts connect twice in a row
- **THEN** the two requests carry different `state` and `code_challenge` values

#### Scenario: Plain-HTTP authorization endpoint
- **WHEN** the authorization endpoint is `http://git.example.org/login/oauth/authorize` and `network.allowPlainHttp` is off
- **THEN** connect is refused with a message naming `network.allowPlainHttp` and the browser is not redirected

### Requirement: One callback for all OAuth clients
Dark Factory SHALL receive every authorization response at `<publicUrl>/oauth/callback`, only for a signed-in board member, and SHALL never redirect the browser to a URL taken from the request.

#### Scenario: Callback without a session
- **WHEN** a browser without a board member session opens `/oauth/callback?code=x&state=y`
- **THEN** it is sent to the login like any other page and no token request is made

### Requirement: Callback state bound to the session
The callback SHALL accept only the state that the same board member session started, within 10 minutes, once. A state that is missing, different, expired or already used SHALL end the connect with an error page that says to start again, without a token request.

#### Scenario: Two callbacks at once
- **WHEN** the same callback URL is opened twice at the same time in one session
- **THEN** exactly one of them makes a token request, and the other says "This authorization was not started here or was already used. Start it again from the credential."

#### Scenario: Forged callback
- **WHEN** a board member opens a callback link with a `code` and a `state` that their session did not start
- **THEN** the error page has the title "Authorization failed", says "The authorization state does not match. Start it again." and links "Back to credentials" to the credentials list, and no grant is stored

#### Scenario: Callback used twice
- **WHEN** the same callback URL is opened a second time after a successful connect
- **THEN** the page says "This authorization was not started here or was already used. Start it again from the credential." and the grant is unchanged

#### Scenario: Too slow
- **WHEN** the callback arrives 11 minutes after the start
- **THEN** the page says "The authorization took too long. Start it again." and no token request is made

### Requirement: Authorization errors shown as fixed text
A callback with an `error` SHALL show a fixed text: "Authorization was refused at the authorization server." for `access_denied`, the code itself only when it consists of 1 to 64 lowercase letters and underscores, and a generic text otherwise. `error_description` and `error_uri` SHALL never be shown, logged or followed.

#### Scenario: Refused
- **WHEN** the bot clicks "Cancel" on the consent page and the callback has `error=access_denied&error_description=<script>…`
- **THEN** the page shows "Authorization was refused at the authorization server." and no part of the description

#### Scenario: Unusual error code
- **WHEN** the callback has `error=Bad<b>Code`
- **THEN** the page shows "The authorization server refused the request."

### Requirement: Answer from the expected authorization server
When the callback carries an `iss` parameter, it SHALL equal the issuer of the credential's OAuth client as stored at the start. A callback without `iss` SHALL be accepted only when that issuer is the API URL of a forge route in the instance configuration. Otherwise the connect SHALL end without a token request.

#### Scenario: Answer of another server
- **WHEN** the callback for `forgejo-app` (issuer `https://git.example.org`) has `iss=https://evil.example.com` and a valid state
- **THEN** the page says "The answer came from another authorization server. Start it again." and no token request is made

#### Scenario: No iss parameter from a configured forge
- **WHEN** the callback for `forgejo-app`, whose issuer is the API URL of a configured Forgejo route, has a valid state and code and no `iss`
- **THEN** the code is exchanged

#### Scenario: No iss parameter from another server
- **WHEN** the callback for an `oauth` credential whose issuer is not the API URL of any forge route has a valid state and code and no `iss`
- **THEN** the page says "The authorization server did not identify itself. Start it again." and no token request is made

### Requirement: Code exchanged with the verifier
After the checks, Dark Factory SHALL exchange the code at the client's stored token endpoint with `grant_type=authorization_code`, the redirect URI, the PKCE verifier and the client's authentication, and SHALL store the result as the credential's OAuth grant. A code longer than 4096 bytes or with characters other than printable ASCII SHALL be refused without a token request.

#### Scenario: Successful exchange
- **WHEN** the callback is valid and the token endpoint answers with an access token, a refresh token and `expires_in` 3600
- **THEN** the credential's grant holds both tokens, encrypted, valid until one hour later, and the browser returns to the credential's page

#### Scenario: Token endpoint refuses the code
- **WHEN** the token endpoint answers `400` with `error=invalid_grant` and an `error_description`
- **THEN** the page names HTTP 400 and `invalid_grant`, shows no part of the description, and no grant is stored

#### Scenario: Oversized code
- **WHEN** the callback's `code` has 5000 characters
- **THEN** the page says "The authorization server sent no usable code." and no token request is made

### Requirement: Credential unchanged during the connect
The callback SHALL take the credential from the started connect, not from the request, and SHALL refuse the exchange when the credential was deleted, or its client ID or issuer changed since the start. It SHALL check this again when it stores the grant, so a grant is never stored for a changed credential.

#### Scenario: Client ID changed meanwhile
- **WHEN** another board member changes the client ID of `forgejo-app` between start and callback
- **THEN** the page says "The credential changed during the authorization. Start it again." and no token request is made

#### Scenario: Forge route removed
- **WHEN** a board member starts connect on `forgejo-app` after the operator removed the Forgejo route with its issuer
- **THEN** connect is refused with "No Forgejo route has this URL any more." and the browser is not redirected

#### Scenario: Credential edited during the exchange
- **WHEN** another board member changes the issuer of `forgejo-app` while the callback's token request is running
- **THEN** the tokens are dropped, no grant is stored, and the page says "The credential changed during the authorization. Start it again."

### Requirement: Connected account shown
Before storing a Forgejo grant, Dark Factory SHALL read the account the new token acts as and show it on the credential: "Connected as `<login>`". When the account cannot be read, or the login is not 1 to 255 letters, digits, `.`, `_` or `-`, the connect SHALL fail without storing a grant and show a fixed text with the HTTP status, never text from the forge.

#### Scenario: Bot account
- **WHEN** the bot `df-bot` authorized the application
- **THEN** the credential page shows "Connected as `df-bot`" and the toast says "Connected as df-bot"

#### Scenario: Account not readable
- **WHEN** the forge answers the account lookup with HTTP 403 and a message in its body
- **THEN** no grant is stored, and the page says "Dark Factory could not read the account with the new token (HTTP 403). Check that the Forgejo application grants `read:user`, then start again." without the message

### Requirement: Connect and disconnect are audited
Every connect and disconnect SHALL write an audit entry with the board member, the credential reference and the account, and SHALL never contain a token, the code, the state or the verifier.

#### Scenario: Audit of a connect
- **WHEN** a board member connects `forgejo-app` as `df-bot`
- **THEN** an audit entry names the board member, `forgejo-app`, "connect" and `df-bot`, and contains no token value

### Requirement: Disconnect
A board member SHALL disconnect an `oauth` credential reference that is connected or needs authorization, after a confirmation. Dark Factory SHALL delete its grant, SHALL clear the "authorization needed" mark, and the credential SHALL show "Not connected".

#### Scenario: Disconnect confirmation
- **WHEN** a board member activates "Disconnect" on the connected `forgejo-app`
- **THEN** a dialog titled "Disconnect forgejo-app?" says "Dark Factory forgets the token. Projects that use forgejo-app cannot reach Forgejo until someone connects it again." and "To revoke it, remove the application under Settings → Applications of the account in Forgejo.", with the buttons "Cancel" and "Disconnect"

#### Scenario: Disconnect
- **WHEN** a board member disconnects `forgejo-app` and confirms
- **THEN** the grant is gone, the credential shows "Not connected" and no board alert appears

#### Scenario: Disconnect during a connect
- **WHEN** a board member disconnects `forgejo-app` while another board member's connect for it is exchanging its code
- **THEN** no grant is stored, the credential shows "Not connected", and the connecting page says "The credential changed during the authorization. Start it again."

#### Scenario: Connect after a disconnect
- **WHEN** a board member disconnects `forgejo-app` and then starts a new connect for it
- **THEN** the new connect stores its grant

#### Scenario: Disconnect ends the alert
- **WHEN** `forgejo-old` needs authorization, a project still uses it, and a board member disconnects it
- **THEN** the credential shows "Not connected" and the board alert for it is gone

### Requirement: Authorization needed after a lost grant
When a grant is lost without a person asking for it (refresh token rejected, or discarded with its data key), its OAuth client SHALL be marked "authorization needed" with the reason and time, until a new grant is stored or it is disconnected. Token requests for it, including the one that found the refresh token rejected, SHALL fail naming the credential and "needs authorization".

#### Scenario: Refresh token revoked in Forgejo
- **WHEN** the bot revokes the application in Forgejo and the next refresh is answered with `invalid_grant`
- **THEN** the grant is deleted, `forgejo-app` shows "Authorization needed" with reason "the refresh token was rejected", and the forge call that triggered the refresh, and every later one, fails with a configuration error naming `forgejo-app` and "needs authorization"

#### Scenario: Data key discarded
- **WHEN** the start-up check discards the grants of an unreadable data key
- **THEN** each affected `oauth` credential, also one whose OAuth client was deleted with the data key, shows "Authorization needed" with reason "the data key was discarded"

#### Scenario: Connected again
- **WHEN** a board member connects a credential that needs authorization
- **THEN** the mark is gone and the credential shows "Connected as" with the account

### Requirement: Board alert for credentials that need authorization
Every authenticated full page SHALL show board members an alert for credential references that need authorization, with a link to connect again, until they are connected, disconnected or deleted. Screen readers SHALL announce it as an alert.

#### Scenario: One credential
- **WHEN** `forgejo-app` needs authorization and a board member opens the task list
- **THEN** the page shows "Credential `forgejo-app` needs authorization." with a link "Connect again" to the credential's page

#### Scenario: Several credentials
- **WHEN** three credentials need authorization
- **THEN** the alert says "3 credentials need authorization." with a link "Review" to the credentials list

#### Scenario: Alert gone after connect
- **WHEN** the only credential that needed authorization is connected again
- **THEN** the next page shows no alert
