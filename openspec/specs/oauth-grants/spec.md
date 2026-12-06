# oauth-grants Specification

## Purpose
Defines how Dark Factory keeps the OAuth grants it obtains and refreshes itself: what the database may hold, how OAuth clients and grants are stored, how they are encrypted with data keys from the secret store, how a wrong data key is found at start, and how grants are renewed and refreshed.

## Requirements

### Requirement: Only obtained credentials in the database
The database SHALL hold only credentials Dark Factory obtains through a flow: OAuth grant tokens and client secrets from client registration. Credentials an operator provides (personal access tokens, OAuth client secrets an operator enters, the GitHub App private key, webhook secrets, data keys) SHALL stay in the secret store, referenced by secret reference. No table or function SHALL store an arbitrary secret value.

#### Scenario: Operator's client secret stays in the secret store
- **WHEN** an OAuth client with a client secret an operator provides is stored
- **THEN** the database holds the client secret's secret reference and not the client secret

#### Scenario: Registered client secret encrypted
- **WHEN** an OAuth client is stored with a client secret returned by client registration
- **THEN** the database holds it only as an encrypted value

#### Scenario: Plaintext token refused
- **WHEN** a row of `oauth_grants` is written with an access token that is not an encrypted value
- **THEN** the database rejects the write

### Requirement: OAuth clients belong to a credential reference
Every OAuth client SHALL belong to exactly one credential reference of kind `oauth`, and such a reference SHALL have at most one OAuth client and no secret reference. Deleting the credential reference SHALL delete its OAuth client and the client's grants. An `oauth` reference without OAuth client SHALL count as not connected.

#### Scenario: Client on a token credential
- **WHEN** an OAuth client is stored for a credential reference of kind `token`
- **THEN** the database rejects it

#### Scenario: Credential reference deleted
- **WHEN** an `oauth` credential reference with an OAuth client and two grants is deleted
- **THEN** the OAuth client and both grants are gone

#### Scenario: Not connected
- **WHEN** the token of an `oauth` credential reference without OAuth client is requested
- **THEN** the request fails as not connected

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

### Requirement: Resource indicator
An OAuth client MAY have a resource (RFC 8707), an absolute `http` or `https` URI without fragment. When it has one, every token request for its grants SHALL carry it as the `resource` parameter.

#### Scenario: Resource sent on refresh
- **WHEN** a grant of an OAuth client with resource `https://mcp.example.com/mcp` is refreshed
- **THEN** the token request carries `resource=https://mcp.example.com/mcp`

#### Scenario: No resource
- **WHEN** a grant of an OAuth client without resource is refreshed
- **THEN** the token request has no `resource` parameter

### Requirement: One grant per client and subject
There SHALL be at most one OAuth grant per OAuth client and subject. Storing a grant for a pair that has one SHALL replace its tokens and keep its grant ID.

#### Scenario: Connected again
- **WHEN** a grant is stored for client `docs` and subject `instance`, which already has grant `g1`
- **THEN** there is one grant for that pair, it is still `g1`, and it holds the new tokens

### Requirement: Encrypted value format
Each encrypted value SHALL be one string `$<algorithm>$k=<key id>$<nonce>$<ciphertext>` with algorithm `xchacha20poly1305` or `aes-256-gcm`, a key ID from 1 to 999999999, and nonce and ciphertext in base64 without padding, encrypted with a fresh random nonce. The access token and refresh token of one grant SHALL use the same algorithm and key.

#### Scenario: Stored form
- **WHEN** a grant is stored with key ID 1 and algorithm `xchacha20poly1305`
- **THEN** its access token column starts with `$xchacha20poly1305$k=1$` and does not contain the token

#### Scenario: Same token twice
- **WHEN** two grants are stored with the same access token
- **THEN** their stored values differ

### Requirement: Encrypted values are bound to their place
Decryption SHALL authenticate the header (algorithm and key ID), the table, the column, and for a grant its OAuth client and subject, for a client secret the OAuth client. A value moved to another grant, client or column, or with a changed header, SHALL fail to decrypt and SHALL NOT yield a value.

#### Scenario: Tokens swapped
- **WHEN** the stored access token and refresh token of a grant are swapped in the database
- **THEN** reading the grant fails as unreadable

#### Scenario: Copied to another grant
- **WHEN** the stored access token of the grant for subject `a` is copied into the grant for subject `b` of the same client
- **THEN** reading the grant for `b` fails as unreadable

#### Scenario: Algorithm changed in the header
- **WHEN** `$xchacha20poly1305$` is replaced by `$aes-256-gcm$` in a stored value whose key is available
- **THEN** reading the value fails as unreadable

### Requirement: Configured data key
The instance configuration `dataKey` SHALL set the key ID (default 1) and algorithm (default `xchacha20poly1305`) for new writes. A key ID SHALL be used with one algorithm only: the control plane SHALL refuse to start when stored values use one key ID with two algorithms, or the configured key ID with another algorithm, naming `dataKey.id`.

#### Scenario: Default
- **WHEN** the instance configuration has no `dataKey`
- **THEN** new grants are stored with key ID 1 and `xchacha20poly1305`

#### Scenario: Algorithm changed without a new key ID
- **WHEN** grants use key ID 1 with `xchacha20poly1305` and the configuration sets `dataKey: {id: 1, algorithm: aes-256-gcm}`
- **THEN** the control plane fails to start with an error naming `dataKey.id`

#### Scenario: Unknown algorithm
- **WHEN** `dataKey.algorithm` is `aes-128-cbc`
- **THEN** the instance configuration fails to parse naming `dataKey`

#### Scenario: Old key ID with two algorithms
- **WHEN** `dataKey.id` is 3, and stored values use key ID 1 with both `xchacha20poly1305` and `aes-256-gcm`
- **THEN** the control plane fails to start naming key ID 1

### Requirement: Rows move to the current key when written
Every write of an encrypted value (store or refresh of a grant, store of a client) SHALL encrypt with the configured data key. Values encrypted with an older key SHALL stay readable while that key exists. There SHALL be no background re-encryption.

#### Scenario: Refresh after rotation
- **WHEN** a grant stored with key ID 1 is refreshed after `dataKey.id` changed to 2
- **THEN** both its tokens are stored with `k=2` and the grant reads back

#### Scenario: Old rows stay readable
- **WHEN** `dataKey.id` changed from 1 to 2 and a grant stored with key 1 is read
- **THEN** it decrypts with key 1

#### Scenario: Registered client secret moves on refresh
- **WHEN** a grant of a client whose registered client secret uses key ID 1 is refreshed after `dataKey.id` changed to 2
- **THEN** the client secret is stored with `k=2` too

### Requirement: Generated data key
The control plane SHALL generate each data key as 32 random bytes, hex-encoded, and store it with create-if-absent in the default secret store, at the first write with that key ID: `k8s://df-db-key-<key id>/key` without `secretStore.generatedPrefix`, `<generatedPrefix>/df-db-key-<key id>` with it. It SHALL never create a data key for a key ID that stored values already use. A data key SHALL never be written to the database or a log.

#### Scenario: First grant
- **WHEN** the first grant of an instance without `generatedPrefix` is stored and `df-db-key-1` does not exist
- **THEN** Secret `df-db-key-1` holds key `key` with a 64-character hex value, and the grant is encrypted with it

#### Scenario: Two replicas write the first grant
- **WHEN** two replicas store their first grant at the same time
- **THEN** both use the same data key, the one stored first

#### Scenario: Nothing encrypted, no secret store call
- **WHEN** the control plane starts and no encrypted value is stored
- **THEN** it starts without calling the secret store for a data key

#### Scenario: Key lost while a replica runs
- **WHEN** a replica started with no encrypted value, another replica then stored grants with key ID 1, `df-db-key-1` was then deleted, and the first replica stores its first grant
- **THEN** the write fails naming `k8s://df-db-key-1/key`, and no new data key is created

### Requirement: Data keys bypass the read cache
Every read, creation and deletion of a data key SHALL go to the default secret store directly and SHALL NOT be served from or fill the secret store read cache.

#### Scenario: Key changed within the cache time
- **WHEN** data key 1 was read through the read cache, then replaced in the default secret store, and the start-up check runs within the cache time
- **THEN** the check reads the replaced value from the store

### Requirement: Start-up check of data keys
At start, for each key ID that stored values use, the control plane SHALL read the data key and decrypt up to 5 values of that key ID, newest first. The key ID passes when one decrypts. A missing key or one that does not decrypt SHALL refuse the start, naming key ID, its number of grants and clients and its secret reference, unless listed for discard. Any other store error SHALL refuse the start and never lead to a discard.

#### Scenario: Right key
- **WHEN** the control plane starts and the grants of key ID 1 decrypt with `df-db-key-1`
- **THEN** it starts

#### Scenario: Some rows damaged
- **WHEN** the newest grant of key ID 1 does not decrypt but the second newest does
- **THEN** the control plane starts

#### Scenario: Data key lost
- **WHEN** grants use key ID 1 and Secret `df-db-key-1` does not exist
- **THEN** the control plane fails to start naming key ID 1 and `k8s://df-db-key-1/key`, and creates no data key

#### Scenario: Wrong data key
- **WHEN** none of the 5 newest values of key ID 1 decrypts with `df-db-key-1`
- **THEN** the control plane fails to start naming key ID 1 and its number of grants

#### Scenario: Default store changed without copying
- **WHEN** grants use key ID 1 and `generatedPrefix` changes from unset to `bao://secret/dark-factory` without copying the key
- **THEN** the control plane fails to start naming key ID 1 and `bao://secret/dark-factory/df-db-key-1`

#### Scenario: Default store down
- **WHEN** grants use key ID 1, `dataKey.id` is 2, `dataKey.discardUnreadable` is `[1]`, and the default secret store answers with a backend error
- **THEN** the control plane fails to start naming the store error, and no data key and no grant is deleted

#### Scenario: Only a registered client secret
- **WHEN** no grant exists, an OAuth client's registered client secret uses key ID 1, and it does not decrypt
- **THEN** the control plane fails to start naming key ID 1

### Requirement: Discard unreadable values
For a key ID listed in `dataKey.discardUnreadable` that fails the start-up check, the control plane SHALL delete its data key from the default secret store, then delete the grants and OAuth clients whose values use it, log the numbers, and start; their credential references stay, not connected. A listed key ID that passes or is not in use SHALL change nothing. A discarded key ID SHALL never be `dataKey.id`.

#### Scenario: Discard after key loss
- **WHEN** grants of key ID 1 do not decrypt, `dataKey.discardUnreadable` is `[1]` and `dataKey.id` is 2
- **THEN** the control plane deletes `k8s://df-db-key-1/key` and the grants of key ID 1, keeps grants of key ID 2, and starts

#### Scenario: Discarded key ID as current key
- **WHEN** `dataKey.discardUnreadable` is `[1]` and `dataKey.id` is 1
- **THEN** the control plane fails to start naming `dataKey.id`, and nothing is deleted

#### Scenario: Warning while set
- **WHEN** the control plane starts with `dataKey.id` 2 and `dataKey.discardUnreadable` `[1]`
- **THEN** it logs a warning naming key ID 1 and saying to remove the setting

#### Scenario: Registered client discarded
- **WHEN** an OAuth client's registered client secret uses unreadable key ID 1 and `dataKey.discardUnreadable` is `[1]`
- **THEN** the OAuth client and its grants are deleted and its `oauth` credential reference stays, not connected

#### Scenario: New key after discard
- **WHEN** the control plane started after discarding key ID 1 with `dataKey.id` 2 and a grant is stored
- **THEN** a new data key is created at `k8s://df-db-key-2/key` and the grant decrypts with it

#### Scenario: Setting left in place
- **WHEN** `dataKey.id` is 2, `dataKey.discardUnreadable` is `[1]` and the grants of key ID 1 decrypt
- **THEN** no grant and no data key is deleted

#### Scenario: Delete refused
- **WHEN** a discard is needed and the secret store refuses the delete
- **THEN** the control plane fails to start and no grant is deleted

### Requirement: Tokens of oauth credentials
The token of a credential reference of kind `oauth` SHALL be the access token of its OAuth client's grant for subject `instance`, with its expiry, obtained through the same credential token interface as the other kinds. The stored encrypted grant SHALL be the only cache of the token. A failure SHALL be reported as retryable only for a timeout, a connection error, HTTP `5xx` or `429` from the token endpoint.

#### Scenario: Token of an oauth credential
- **WHEN** the token of `oauth` credential `forgejo-app` is requested and its grant for `instance` is valid for an hour
- **THEN** that grant's access token and its expiry are returned and the token endpoint is not called

#### Scenario: Token without expiry through the interface
- **WHEN** the token of an `oauth` credential whose grant has no known expiry is requested, and the upstream then rejects it
- **THEN** the token carries an expiry, so the caller reports the rejection, and the grant is refreshed

#### Scenario: Token endpoint unavailable
- **WHEN** the token of an `oauth` credential inside the margin and already expired is requested and the refresh is answered with `503`
- **THEN** the request fails as retryable

#### Scenario: Connect again
- **WHEN** the token of an `oauth` credential is requested and the refresh is answered with `invalid_grant`
- **THEN** the request fails as not retryable, and the next request fails as not connected

### Requirement: Renewal margin
A token inside the renewal margin SHALL be refreshed before it is handed out: 10 minutes before its expiry, or half the token's lifetime if that is shorter. The lifetime SHALL be the time from obtaining the token to its expiry. When no refresh is possible, a token that has not expired SHALL still be handed out.

#### Scenario: Token valid long enough
- **WHEN** an access token is requested for a one-hour grant that expires in 11 minutes
- **THEN** the stored token is returned and the token endpoint is not called

#### Scenario: Token inside the margin
- **WHEN** an access token is requested for a one-hour grant that expires in 9 minutes
- **THEN** the grant is refreshed, and the new access token is returned and stored with its new expiry

#### Scenario: Short-lived token
- **WHEN** an access token is requested for a grant with a 10-minute lifetime that expires in 6 minutes
- **THEN** the stored token is returned and the token endpoint is not called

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

### Requirement: Refresh sweep
The leader control plane SHALL refresh, once per minute, every grant with a refresh token that expires within 15 minutes, or within half its lifetime if that is shorter. A failed refresh SHALL be logged and SHALL NOT stop the sweep.

#### Scenario: Due grant
- **WHEN** a one-hour grant with refresh token expires in 14 minutes and the sweep runs
- **THEN** it is refreshed without being requested

#### Scenario: Not yet due
- **WHEN** a one-hour grant with refresh token expires in 20 minutes and the sweep runs
- **THEN** it is not refreshed

#### Scenario: One failure
- **WHEN** the token endpoint of one due grant times out during a sweep
- **THEN** the other due grants are still refreshed

### Requirement: Rejected refresh token deletes the grant
When the token endpoint rejects a refresh with `400` and the error `invalid_grant` or `unauthorized_client`, the control plane SHALL delete the grant and report that authorization is needed. Any other refresh failure SHALL keep the grant unchanged for a later attempt.

#### Scenario: Revoked at the server
- **WHEN** a refresh is answered with `400` and `error: invalid_grant`
- **THEN** the grant is deleted and the request fails as needing authorization

#### Scenario: Refresh token already used
- **WHEN** a refresh is answered with `400` and `error: unauthorized_client`, as Forgejo answers a refresh token it already rotated
- **THEN** the grant is deleted and the request fails as needing authorization

#### Scenario: Server error after expiry
- **WHEN** an expired grant's refresh is answered with `503`
- **THEN** the grant is unchanged and the request fails as a refresh error

### Requirement: No plain HTTP to token endpoints
A refresh SHALL NOT send a request to a token endpoint with `http://` unless `network.allowPlainHttp` is set; the refresh SHALL fail before any request, naming the OAuth client and `network.allowPlainHttp`.

#### Scenario: Plain HTTP token endpoint refused
- **WHEN** a grant of a client with token endpoint `http://auth.example.com/token` is due and `network.allowPlainHttp` is not set
- **THEN** the refresh fails naming `network.allowPlainHttp`, no request is sent, and the grant is unchanged

#### Scenario: Plain HTTP allowed
- **WHEN** the same grant is due and `network.allowPlainHttp` is set
- **THEN** the token endpoint is called

### Requirement: Tokens never leave in errors or logs
Errors and log entries about OAuth clients, grants, data keys and refreshes SHALL NOT contain an access token, refresh token, client secret, data key or token endpoint response body.

#### Scenario: Failed refresh logged
- **WHEN** a refresh fails with `400` and a body that contains the refresh token
- **THEN** neither the error nor the log entry contains the refresh token or the body
