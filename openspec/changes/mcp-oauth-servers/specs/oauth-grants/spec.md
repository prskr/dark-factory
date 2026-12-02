# Spec Delta

## MODIFIED Requirements

### Requirement: Refresh after a rejected token
When an upstream rejected an access token, the control plane SHALL replace it only if the stored token is still the rejected one and was obtained at least 60 seconds ago, regardless of its expiry; otherwise it SHALL return the stored token. Replacing means a refresh, or a new token for a client credentials client. Concurrent reports SHALL cause at most one request. Without refresh token a sign-in grant SHALL fail as needing authorization and stay.

#### Scenario: Rejected token refreshed
- **WHEN** a forge answers `401` to access token `t1`, which the grant still holds, which was obtained 10 minutes ago and which expires in an hour, and the rejection is reported
- **THEN** the grant is refreshed and the next token request returns the new access token

#### Scenario: Already refreshed elsewhere
- **WHEN** `t1` is reported as rejected and the grant already holds `t2`
- **THEN** `t2` is returned and the token endpoint is not called

#### Scenario: Several replicas see the same 401
- **WHEN** three replicas report `t1`, obtained 10 minutes ago, as rejected at the same time
- **THEN** the token endpoint is called once and all three get the same new access token

#### Scenario: Rejected without refresh token
- **WHEN** `t1` of a sign-in grant is reported as rejected and the grant has no refresh token
- **THEN** the request fails as needing authorization and the grant stays

#### Scenario: Rejected right after it was obtained
- **WHEN** `t1` is reported as rejected 20 seconds after it was obtained, for a forge credential or an MCP server OAuth credential reference
- **THEN** the token endpoint is not called, `t1` is returned, and a warning names the credential

#### Scenario: Rejected client credentials token
- **WHEN** the token `t1` of a client credentials client, obtained 2 minutes ago, is reported as rejected
- **THEN** the control plane requests a new token with the client credentials and returns it

### Requirement: Refresh before use
When a requested grant is inside the renewal margin, the control plane SHALL refresh it with its refresh token, or for a client credentials client request a new token with the client credentials, before returning a token. Concurrent requests for the same grant SHALL cause at most one request. If it fails for another reason than a refused refresh token or refused client credentials, a stored token that has not expired SHALL be returned.

#### Scenario: Two users at once
- **WHEN** two replicas request the access token of the same grant inside the margin at the same time
- **THEN** the token endpoint is called once and both get the new access token

#### Scenario: Expired without refresh token
- **WHEN** an access token is requested for a sign-in grant without refresh token that expired 30 seconds ago
- **THEN** the request fails as needing authorization, the token endpoint is not called, and the grant stays

#### Scenario: Expired without refresh token beyond the margin
- **WHEN** an access token is requested for a sign-in grant without refresh token that expired more than 60 seconds ago
- **THEN** the request fails as needing authorization, the grant is deleted and its credential is marked "authorization needed" with reason "the token expired"

#### Scenario: Token endpoint down, token still valid
- **WHEN** a grant expires in 5 minutes and its refresh is answered with `503`
- **THEN** the stored access token is returned and the grant is unchanged

#### Scenario: Client credentials token due
- **WHEN** the token of a client credentials client has 2 minutes left of a 5-minute lifetime and is requested
- **THEN** a new token is requested with `grant_type=client_credentials` and stored, and no refresh token is used

### Requirement: Token response handling
A refresh SHALL store the response's access token, its refresh token or else the previous one, its `scope` or else the previous scopes, and an expiry from `expires_in`, counting less than 60 seconds as 60. A client credentials response SHALL be stored without refresh token, even if it has one. A response without `expires_in` SHALL mark the token as without known expiry. A response whose `token_type` is not `bearer` SHALL fail.

#### Scenario: No new refresh token
- **WHEN** a refresh response has no `refresh_token`
- **THEN** the grant keeps its previous refresh token

#### Scenario: Token without expiry
- **WHEN** a response has no `expires_in`
- **THEN** the grant is never refreshed before use and is not picked by the refresh sweep

#### Scenario: Wrong token type
- **WHEN** a response has `token_type` `mac`
- **THEN** the refresh fails and the grant is unchanged

#### Scenario: Very short lifetime
- **WHEN** a response has `expires_in` 0
- **THEN** the grant is stored with an expiry 60 seconds after it was obtained

#### Scenario: Refresh token in a client credentials response
- **WHEN** a client credentials response has a `refresh_token`
- **THEN** the grant is stored without refresh token

### Requirement: Client authentication matches the client secret
An OAuth client SHALL authenticate at its token endpoint with HTTP Basic or with form fields when it has a client secret, and with its client ID alone when it has none. A client secret SHALL be either a secret reference or a registered secret, never both. A client credentials client SHALL have a client secret reference. A client whose method and client secret do not match SHALL be rejected.

#### Scenario: Public client
- **WHEN** a public OAuth client (no client secret) refreshes a grant
- **THEN** the token request carries `client_id` in the body and no `Authorization` header

#### Scenario: Registered client secret used
- **WHEN** an OAuth client with a registered client secret and HTTP Basic authentication refreshes a grant
- **THEN** the token request carries HTTP Basic credentials made of the client ID and the decrypted client secret

#### Scenario: Secret without method
- **WHEN** an OAuth client is stored with a client secret reference and authentication `none`
- **THEN** the database rejects it

#### Scenario: Two client secrets
- **WHEN** an OAuth client is stored with both a client secret reference and a registered client secret
- **THEN** the database rejects it

#### Scenario: Client credentials without secret reference
- **WHEN** a client credentials client is stored without a client secret reference, without a resource, or with authentication `none`
- **THEN** the database rejects it
