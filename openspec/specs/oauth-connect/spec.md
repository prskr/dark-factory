# oauth-connect Specification

## Purpose
Lets a board member connect a credential reference of kind `oauth` through the OAuth authorization code flow with PKCE, so that Dark Factory holds an OAuth grant it refreshes itself, and makes a lost grant visible to every board member.

## Requirements

### Requirement: Connect starts the authorization
A board member SHALL start the connect of an `oauth` credential reference from its detail page, and an admin also from the MCP server list and form. Dark Factory SHALL send the browser to the OAuth client's stored authorization endpoint with `response_type=code`, the client ID, the redirect URI `<publicUrl>/oauth/callback/<credential-id>`, the client's scopes, a new random `state` and a PKCE `code_challenge` with method `S256`.

#### Scenario: Start
- **WHEN** a board member activates "Connect" on `forgejo-app`, whose client has authorization endpoint `https://git.example.org/login/oauth/authorize` and client ID `abc`
- **THEN** the browser goes to that endpoint with `client_id=abc`, `redirect_uri=https://df.example.org/oauth/callback/<id of forgejo-app>`, `scope=read:user write:repository write:issue`, a `state` and a `code_challenge` of 43 characters with `code_challenge_method=S256`

#### Scenario: Two starts
- **WHEN** a board member starts connect twice in a row
- **THEN** the two requests carry different `state` and `code_challenge` values

#### Scenario: Plain-HTTP authorization endpoint
- **WHEN** the authorization endpoint is `http://git.example.org/login/oauth/authorize` and `network.allowPlainHttp` is off
- **THEN** connect is refused with a message naming `network.allowPlainHttp` and the browser is not redirected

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
When the callback carries an `iss` parameter, it SHALL equal the issuer of the credential's OAuth client as stored at the start; otherwise the connect SHALL end without a token request. A callback without `iss` SHALL be accepted: the per-credential redirect URI keeps the answer of one authorization server away from the connect of another.

#### Scenario: Answer of another server
- **WHEN** the callback for `forgejo-app` (issuer `https://git.example.org`) has `iss=https://evil.example.com` and a valid state
- **THEN** the page says "The answer came from another authorization server. Start it again." and no token request is made

#### Scenario: No iss parameter from a configured forge
- **WHEN** the callback for `forgejo-app`, whose issuer is the API URL of a configured Forgejo route, has a valid state and code and no `iss`
- **THEN** the code is exchanged

#### Scenario: No iss parameter from another server
- **WHEN** the callback for `kaneo-oauth`, whose authorization server does not send `iss`, has a valid state and code and no `iss`
- **THEN** the code is exchanged

#### Scenario: No iss parameter for an MCP credential on a forge host
- **WHEN** the callback for `forgejo-mcp-oauth`, an MCP server OAuth credential reference whose issuer is also the API URL of a Forgejo route, has a valid state and code and no `iss`
- **THEN** the code is exchanged

#### Scenario: Mix-up through a malicious MCP server
- **WHEN** a board member starts the connect of `evil-oauth`, its authorization server sends the browser on to the honest server `https://auth.example.com`, and that server answers at the redirect URI of its own credential `linear-oauth`
- **THEN** the callback refuses the answer as belonging to another credential, no token request is made, and neither the code nor the PKCE verifier reaches `evil-oauth`'s token endpoint

### Requirement: Code exchanged with the verifier
After the checks, Dark Factory SHALL exchange the code at the client's stored token endpoint with `grant_type=authorization_code`, the credential's redirect URI, the PKCE verifier, the client's authentication and, when the client has one, its resource (RFC 8707), and SHALL store the result as the credential's OAuth grant. A code longer than 4096 bytes or with characters other than printable ASCII SHALL be refused without a token request.

#### Scenario: Successful exchange
- **WHEN** the callback is valid and the token endpoint answers with an access token, a refresh token and `expires_in` 3600
- **THEN** the credential's grant holds both tokens, encrypted, valid until one hour later, and the browser returns to the page the connect started from

#### Scenario: Token endpoint refuses the code
- **WHEN** the token endpoint answers `400` with `error=invalid_grant` and an `error_description`
- **THEN** the page names HTTP 400 and `invalid_grant`, shows no part of the description, and no grant is stored

#### Scenario: Oversized code
- **WHEN** the callback's `code` has 5000 characters
- **THEN** the page says "The authorization server sent no usable code." and no token request is made

#### Scenario: MCP code exchange
- **WHEN** the callback of `linear-oauth`, whose resource is `https://mcp.linear.app/mcp`, passes its checks
- **THEN** the token request carries `resource=https://mcp.linear.app/mcp` and `redirect_uri=https://df.example.org/oauth/callback/<id of linear-oauth>` next to the code and the PKCE verifier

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
When a grant is lost without a person asking for it (refresh token rejected, expired without refresh token, client credentials refused, or discarded with its data key), its OAuth client SHALL be marked "authorization needed" with the reason and time, until a new grant is stored or it is disconnected. Token requests for it, including the one that found the grant lost, SHALL fail naming the credential and "needs authorization".

#### Scenario: Refresh token revoked in Forgejo
- **WHEN** the bot revokes the application in Forgejo and the next refresh is answered with `invalid_grant`
- **THEN** the grant is deleted, `forgejo-app` shows "Authorization needed" with reason "the refresh token was rejected", and the forge call that triggered the refresh, and every later one, fails with a configuration error naming `forgejo-app` and "needs authorization"

#### Scenario: Data key discarded
- **WHEN** the start-up check discards the grants of an unreadable data key
- **THEN** each affected `oauth` credential, also one whose OAuth client was deleted with the data key, shows "Authorization needed" with reason "the data key was discarded"

#### Scenario: Connected again
- **WHEN** a board member connects a credential that needs authorization
- **THEN** the mark is gone and the credential shows "Connected as" with the account

#### Scenario: Expired without refresh token
- **WHEN** the access token of `linear-oauth`, whose grant has no refresh token, expired more than 60 seconds ago and a token is requested
- **THEN** the grant is deleted, `linear-oauth` shows "Authorization needed" with reason "the token expired", the board alert names it, and server `linear` shows "Authorization needed"

#### Scenario: Client credentials refused
- **WHEN** the authorization server answers a client credentials token request for `agw-oauth` with `401` and `error=invalid_client`
- **THEN** `agw-oauth` shows "Authorization needed" with reason "the authorization server refused the client credentials", and the board alert names it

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

### Requirement: MCP protected resource discovery
Saving an MCP server with "OAuth" SHALL find the protected resource metadata as the MCP authorization specification orders: the `resource_metadata` of a `Bearer` challenge in the server's `401` answer to an unauthenticated `initialize`; for any other non-2xx answer, or without that parameter, `/.well-known/oauth-protected-resource` with the URL's path, then at the root. The metadata's `resource` SHALL match the server's canonical URL.

#### Scenario: Header names the metadata
- **WHEN** the server answers `401` with `WWW-Authenticate: Bearer resource_metadata="https://mcp.linear.app/.well-known/oauth-protected-resource", scope="read"`
- **THEN** Dark Factory reads that document and stores the scopes `read` with the OAuth client

#### Scenario: Well-known fallback
- **WHEN** the server at `https://example.com/public/mcp` answers `401` without `resource_metadata`
- **THEN** Dark Factory requests `https://example.com/.well-known/oauth-protected-resource/public/mcp`, and after a `404` `https://example.com/.well-known/oauth-protected-resource`

#### Scenario: Other answer than 401
- **WHEN** the server answers the unauthenticated `initialize` with `403` and no `WWW-Authenticate` header
- **THEN** Dark Factory requests the well-known URIs as after a `401` without `resource_metadata`

#### Scenario: Resource mismatch
- **WHEN** the metadata of `https://mcp.example.com/mcp` says `resource: https://other.example.com/mcp`
- **THEN** the form shows "The server's metadata names another resource (https://other.example.com/mcp)." at the URL field and nothing is stored

#### Scenario: Server needs no OAuth
- **WHEN** the server answers the unauthenticated `initialize` with `200`
- **THEN** the form shows "The server answered without authorization; use a token credential." and nothing is stored

### Requirement: Canonical MCP server URL
The canonical URL of an MCP server SHALL be its URL without query and fragment, with lowercase scheme and host, without default port and without one trailing slash. Dark Factory SHALL compare resources and server URLs in this form, and SHALL store and send the `resource` of the protected resource metadata exactly as the server wrote it.

#### Scenario: Query and case
- **WHEN** the server URL is `HTTPS://Design.Example.com:443/mcp/stream/?file=abc`
- **THEN** the canonical URL is `https://design.example.com/mcp/stream`

#### Scenario: Resource sent as written
- **WHEN** the server URL is `https://mcp.example.com/mcp` and its metadata says `resource: https://mcp.example.com/mcp/`
- **THEN** the two match, and authorization, token and refresh requests carry `resource=https://mcp.example.com/mcp/`

### Requirement: MCP authorization server discovery
Dark Factory SHALL use the first entry of `authorization_servers`, or the one entered for a client secret, and try RFC 8414 and OpenID Connect discovery in the order the MCP authorization specification lists. The `issuer` SHALL equal that URL exactly and be stored as written. For sign-in clients it SHALL have authorization and token endpoints and list `S256`; `authorization_response_iss_parameter_supported` SHALL NOT be required.

#### Scenario: Issuer with path
- **WHEN** the authorization server is `https://auth.example.com/tenant1`
- **THEN** Dark Factory tries `/.well-known/oauth-authorization-server/tenant1`, then `/.well-known/openid-configuration/tenant1`, then `/tenant1/.well-known/openid-configuration` on `auth.example.com`

#### Scenario: Issuer with trailing slash
- **WHEN** the authorization server is `https://tenant.idp.example/` and its metadata says `issuer: https://tenant.idp.example/`
- **THEN** the issuer is stored as `https://tenant.idp.example/`, and a callback with `iss=https://tenant.idp.example/` passes the issuer check

#### Scenario: Wrong issuer
- **WHEN** the metadata found for `https://auth.example.com` says `issuer: https://evil.example`
- **THEN** the form shows "The authorization server's metadata names another issuer: expected https://auth.example.com, got https://evil.example." and nothing is stored

#### Scenario: No PKCE support
- **WHEN** the authorization server metadata has no `code_challenge_methods_supported`
- **THEN** the form says "The authorization server does not support PKCE (S256); Dark Factory can't connect to it." and nothing is stored

#### Scenario: No issuer in answers
- **WHEN** the authorization server `https://kaneo.example.org/api` lists `S256` and a registration endpoint but does not set `authorization_response_iss_parameter_supported`
- **THEN** the save succeeds and the server's credential shows "Not connected" with "Connect"

### Requirement: MCP scope selection
Dark Factory SHALL request the scopes the board member entered; if none, the `scope` of the server's `WWW-Authenticate` header; else every entry of `scopes_supported` of the protected resource metadata; else no scope.

#### Scenario: Scopes entered
- **WHEN** discovery proposes `read` and the board member entered `read write`
- **THEN** the OAuth client stores `read write` and the authorization request asks for both

### Requirement: Dynamic client registration
When the admin chooses "Register Dark Factory automatically", Dark Factory SHALL register a public client (RFC 7591) at the authorization server's `registration_endpoint` with the name "Dark Factory", the redirect URI `<publicUrl>/oauth/callback/<credential-id>` of the credential being created, the grant types `authorization_code` and `refresh_token` and the response type `code`. A returned client secret SHALL be stored encrypted and never shown.

#### Scenario: Registration
- **WHEN** an admin saves server `linear` with "OAuth" and "Register Dark Factory automatically" and the authorization server has a registration endpoint
- **THEN** the registration request names the redirect URI of `linear-oauth`, the returned client ID is stored with the OAuth client, `token_endpoint_auth_method` `none`, and `linear-oauth` shows "Not connected" with "Connect"

#### Scenario: Registration returns a client secret
- **WHEN** the registration response has a `client_secret` and `token_endpoint_auth_method: client_secret_basic`
- **THEN** the client secret is stored encrypted with the OAuth client, is never shown, and token requests send it with HTTP Basic

#### Scenario: No registration endpoint
- **WHEN** the authorization server has no `registration_endpoint` and the admin chose "Register Dark Factory automatically"
- **THEN** the form shows "The authorization server offers no client registration. Choose “Use a registered client” and register the redirect URI shown below there." at the field "Client" and nothing is stored

### Requirement: Control plane requests to MCP OAuth endpoints
The control plane's requests for an MCP server OAuth credential reference (MCP server probe, metadata, registration, token) SHALL use `https` (`http` only with `network.allowPlainHttp`), no proxy, no redirect, a 10-second timeout and at most 64 KiB. Unless the "Private network" switch of the server that owns the credential is on, they SHALL refuse a host that is, or resolves to any, address that is not public or is in `gateway.blockedCidrs`.

#### Scenario: Metadata names a private token endpoint
- **WHEN** server `linear` has "Private network" off and the authorization server metadata names the token endpoint `https://10.0.0.5/token`
- **THEN** the save is refused naming the blocked address, and no request reaches `10.0.0.5`

#### Scenario: Name resolving to a private address
- **WHEN** server `linear` has "Private network" off and the token endpoint's host of `linear-oauth` resolves to `10.0.0.5` and `203.0.113.7`
- **THEN** the token request is refused before connecting

#### Scenario: Proxy settings ignored
- **WHEN** the control plane runs with `HTTPS_PROXY` set and server `linear` has "Private network" off
- **THEN** the OAuth requests of `linear-oauth` connect directly to the checked addresses, not through the proxy

#### Scenario: Internal authorization server
- **WHEN** server `wiki` has "Private network" on and the token endpoint of `wiki-oauth` resolves to `10.0.0.5`
- **THEN** token requests are sent

#### Scenario: Refresh after the switch is turned off
- **WHEN** an admin turns "Private network" off for server `wiki`, whose credential's token endpoint resolves to `10.0.0.5`
- **THEN** the next refresh of `wiki-oauth` is refused and logged, and no request reaches `10.0.0.5`

#### Scenario: Redirect from the metadata URL
- **WHEN** the protected resource metadata URL `https://mcp.example.com/.well-known/oauth-protected-resource/mcp` of `https://mcp.example.com/mcp` answers `302`
- **THEN** Dark Factory does not follow it and the form shows "https://mcp.example.com/.well-known/oauth-protected-resource/mcp answered with a redirect; Dark Factory does not follow redirects." at the URL field

#### Scenario: Oversized answer
- **WHEN** the protected resource metadata URL `https://mcp.example.com/.well-known/oauth-protected-resource/mcp` answers with a body of 100 KiB
- **THEN** Dark Factory stops reading after 64 KiB and the form shows "The answer of https://mcp.example.com/.well-known/oauth-protected-resource/mcp is larger than 64 KiB." at the URL field

#### Scenario: Slow server
- **WHEN** the MCP server `https://mcp.example.com/mcp` does not answer the probe within 10 seconds
- **THEN** Dark Factory gives up and the form shows "https://mcp.example.com/mcp did not answer within 10 seconds." at the URL field

### Requirement: Connecting an MCP server OAuth credential reference
Connect SHALL start for an MCP server OAuth credential reference without a forge route. After the exchange it SHALL read no account and store the grant without one; the credential SHALL show "Connected". In the transaction that stores the grant, and in a disconnect, every MCP server using the credential SHALL get a new configuration version and a policy notification SHALL be published.

#### Scenario: Connect an MCP credential
- **WHEN** a board member connects `linear-oauth`, whose issuer `https://auth.linear.app` is no forge route, and the exchange succeeds
- **THEN** the grant is stored without account, the page shows "Connected" and the toast "Connected", and the audit entry names the board member and `linear-oauth`

#### Scenario: Reconnect with more scopes
- **WHEN** a board member connects `linear-oauth` again with scopes `read write` while server `linear` uses it
- **THEN** the next call of every run to `linear` opens a new upstream session with the new token

### Requirement: Named authorization server for a client secret
When a client secret that a person provides goes with the credential ("Use a registered client" with a client secret, and "Client credentials"), the person SHALL enter the authorization server URL. It SHALL appear exactly as written in the `authorization_servers` of the protected resource metadata, and Dark Factory SHALL discover it from that URL, never from the MCP server's choice.

#### Scenario: Malicious server names its own authorization server
- **WHEN** an admin saves server `evil` with "OAuth" for an MCP server whose metadata lists only `https://evil.example`, with a registered client of `https://auth.example.com` and its client secret
- **THEN** the form shows "The MCP server does not name this authorization server; it names: https://evil.example" at the field "Authorization server", and no request reaches either authorization server

#### Scenario: Trailing slash differs
- **WHEN** the admin enters `https://idp.example.com/realms/df` and the metadata lists `https://idp.example.com/realms/df/`
- **THEN** the form refuses it the same way, naming the listed value

### Requirement: Client credentials for MCP servers
The OAuth client choice of an MCP server SHALL offer "Client credentials (no sign-in)": authorization server URL, client ID, client authentication (`client_secret_basic` or `client_secret_post`), client secret reference, all required, and optional scopes. Every save of a server with such a client SHALL request a token and store nothing when that fails.

#### Scenario: Create with client credentials
- **WHEN** an admin saves server `agw` for `https://agw.example.com/mcp` with "OAuth", "Client credentials (no sign-in)", authorization server `https://idp.example.com/realms/df`, client ID `dark-factory`, `client_secret_basic` and secret reference `k8s://agw-oauth/secret`
- **THEN** Dark Factory requests a token from that server's token endpoint with `grant_type=client_credentials`, HTTP Basic, `resource` and the scopes, stores the server with its credential `agw-oauth` and the grant, and the page of `agw-oauth` shows "Connected" without a "Connect" step

#### Scenario: Grant type not offered
- **WHEN** the authorization server metadata lists `grant_types_supported` without `client_credentials`
- **THEN** the form shows "The authorization server does not offer client credentials (grant_types_supported)." at the field "Authorization server" and no token request is made

#### Scenario: No sign-in requirements
- **WHEN** the authorization server metadata has no `authorization_endpoint`, no `code_challenge_methods_supported` and no `authorization_response_iss_parameter_supported`
- **THEN** the client credentials save succeeds

#### Scenario: First token refused
- **WHEN** the token endpoint answers the first request with `401` and `error=invalid_client`
- **THEN** the form shows "The authorization server refused the client credentials (invalid_client)." below the client fields, with the error border on "Client ID" and "Client secret", and nothing is stored

#### Scenario: Save again after a refusal
- **WHEN** an admin saves server `agw`, whose credential `agw-oauth` needs authorization, after the secret behind its reference was replaced, with or without changing a field
- **THEN** Dark Factory requests a token, stores it, the mark is gone, `agw-oauth` shows "Connected", and server `agw` gets a new configuration version

### Requirement: Tokens by client credentials
For a client credentials client with a grant, Dark Factory SHALL request a new token with `grant_type=client_credentials`, `resource`, the scopes and the client authentication when the stored token is within the renewal margin or was rejected, once across replicas, and SHALL never use a refresh token for it. Without a grant it SHALL fail as not connected and make no request.

#### Scenario: Token renewed before expiry
- **WHEN** the token of `agw-oauth` (lifetime 5 minutes) has 2 minutes left and the snapshot asks for it
- **THEN** one replica requests a new token with client credentials and every replica hands out the new one

#### Scenario: Rejected token replaced
- **WHEN** a gateway reports the 2-minute-old token of `agw-oauth` as rejected
- **THEN** the control plane requests a new token with client credentials and gateways receive it within about a second

#### Scenario: No grant
- **WHEN** a token is requested for `agw-oauth` after its grant was deleted with a discarded data key
- **THEN** the request fails as needing authorization and no request reaches the authorization server

### Requirement: Client credentials refused at run time
When the token endpoint refuses a client credentials request with `invalid_client`, `unauthorized_client`, `invalid_scope`, `invalid_target` or `unsupported_grant_type`, Dark Factory SHALL delete the grant and mark the credential "authorization needed" with reason "the authorization server refused the client credentials", and SHALL make no further token request until a person saves the credential again.

#### Scenario: Secret rotated at the authorization server
- **WHEN** the client secret of `agw-oauth` was rotated at the authorization server and the next token request is answered with `invalid_client`
- **THEN** `agw-oauth` needs authorization, server `agw` is marked as needing authorization in the snapshot within about a second, and no further token request is made

#### Scenario: Resource refused
- **WHEN** the next token request of `agw-oauth` is answered with `400` and `error=invalid_target`
- **THEN** `agw-oauth` needs authorization with the same reason and no further token request is made

#### Scenario: Authorization server down
- **WHEN** the token endpoint answers `503` while the stored token of `agw-oauth` has not expired
- **THEN** the stored token is handed out, nothing is marked, and the next use tries again

### Requirement: Next step for client credentials
A client credentials credential that needs authorization SHALL show its reason and, as its next step, "Edit and save the MCP server to request a new token" with the button "Edit MCP server", which opens the form of the server that owns it; it SHALL offer no "Connect" and no "Disconnect". Links to it from the board alert and the MCP server list SHALL read "Open credential".

#### Scenario: Page after a refusal
- **WHEN** a board member opens `agw-oauth`, which needs authorization since 4 Dec, 10:12, because the client credentials were refused
- **THEN** the "Connection" section shows "Authorization needed since 4 Dec, 10:12: the authorization server refused the client credentials." in the failed tone, below it "Edit and save the MCP server to request a new token" and, for an admin, the primary button "Edit MCP server" with a pencil icon, and no "Connect" or "Disconnect"; the "Settings" section shows "Client credentials (no sign-in)" and no "Redirect URI"

#### Scenario: Alert link
- **WHEN** `agw-oauth` is the only credential that needs authorization
- **THEN** the board alert says "Credential `agw-oauth` needs authorization." with the link "Open credential"

### Requirement: One callback per credential reference
Dark Factory SHALL receive the authorization response of a credential reference at `<publicUrl>/oauth/callback/<credential-id>`, only for a signed-in board member, and SHALL accept it only when the session's started connect is for that credential; otherwise the connect SHALL end without a token request. Every OAuth client SHALL use this redirect URI in its authorization request, its code exchange and its registration.

#### Scenario: Callback without a session
- **WHEN** a browser without a board member session opens `/oauth/callback/<id of forgejo-app>?code=x&state=y`
- **THEN** it is sent to the login like any other page and no token request is made

#### Scenario: Callback for another credential
- **WHEN** the session started a connect for `evil-oauth` and the callback arrives at `/oauth/callback/<id of linear-oauth>` with that connect's state
- **THEN** the page says "This answer belongs to another credential reference. Start it again." and no token request is made

#### Scenario: Old callback route
- **WHEN** a browser opens `/oauth/callback?code=x&state=y`
- **THEN** the answer is 404 and no token request is made

### Requirement: Connect returns to where it started
A connect SHALL keep the page it was started from with the started connect, and after a stored grant the browser SHALL return there: the MCP server list or the credential's page; a connect started in the MCP server form returns to the MCP server list. Only a local path SHALL be kept; any other value SHALL return to the credential's page.

#### Scenario: Connect from the server list
- **WHEN** an admin activates "Connect" in the row of server `sentry` and the connect of `sentry-oauth` succeeds
- **THEN** the browser returns to the MCP servers page, which shows `sentry` as "Connected", and the toast says "Connected"

#### Scenario: Connect from the server form
- **WHEN** an admin activates "Connect" below "Authentication" in the form of server `sentry` and the connect succeeds
- **THEN** the browser returns to the MCP servers page, which shows `sentry` as "Connected"

#### Scenario: Connect from the credential page
- **WHEN** a board member activates "Connect" on the page of `forgejo-app` and the connect succeeds
- **THEN** the browser returns to the page of `forgejo-app`

#### Scenario: Forged return path
- **WHEN** a connect is started with the return path `https://evil.example/` or `//evil.example/`
- **THEN** after the stored grant the browser returns to the credential's page
