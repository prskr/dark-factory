# credential-tokens Specification

## Purpose
Defines how a credential reference yields the token that Dark Factory acts with: the credential kinds, the renewal margin of expiring tokens, the token mint of a GitHub App and its in-memory cache, and which account a GitHub App acts as.

## Requirements

### Requirement: Credential kinds
Every credential reference SHALL have one credential kind: `token`, where its secret reference names the token, or `github-app`, where its secret reference names the App's private key and the reference also holds the App ID, the installation ID and the GitHub API URL. Credential references created before this change SHALL have kind `token`.

#### Scenario: Existing reference after the upgrade
- **WHEN** the database holds credential reference `forge-bot` → `k8s://forge-bot/token` and the migration runs
- **THEN** `forge-bot` has kind `token` and the same secret reference

#### Scenario: GitHub App reference
- **WHEN** a board member creates `gh-app` with kind `github-app`, App ID `12345`, installation ID `678`, API URL `https://api.github.com` and `k8s://gh-app/private-key`
- **THEN** all five values are stored, and no key or token value

### Requirement: Fixed tokens resolved at use time
For a credential of kind `token`, the control plane SHALL resolve the token at each use as any credential reference is resolved, through the secret stores' read cache, and SHALL keep no other copy of it.

#### Scenario: Rotated token
- **WHEN** the token behind a forge credential of kind `token` changes between two plugin calls that are more than the read cache lifetime apart
- **THEN** the second call sends the new token

### Requirement: Renewal margin
A token that expires SHALL be handed out only while it is valid for longer than its renewal margin: 10 minutes, or half the token's lifetime if that is shorter. Otherwise a new token SHALL be obtained first; only when that fails may the cached token still be handed out, as "Valid token kept when renewal fails" allows.

#### Scenario: Reuse
- **WHEN** two plugin calls 5 minutes apart need `gh-app` and the first token expires 60 minutes after it was minted
- **THEN** the second call uses the first token and no second mint request is sent

#### Scenario: Renewal
- **WHEN** a plugin call needs `gh-app` and the cached token expires in 8 minutes
- **THEN** a new token is minted and used

#### Scenario: Short-lived token
- **WHEN** a token with a lifetime of 10 minutes was obtained 4 minutes ago
- **THEN** it is still handed out, and after 5 minutes it is not

### Requirement: GitHub App token mint
For a credential of kind `github-app`, the control plane SHALL read the private key from the secret store, sign a JWT with RS256 whose issuer is the App ID and whose lifetime is at most 10 minutes, and request an installation token with `POST <API URL>/app/installations/<installation ID>/access_tokens`, where `<API URL>` is the credential's API URL.

#### Scenario: Mint request
- **WHEN** a plugin call needs a token for `gh-app` with API URL `https://api.github.com`
- **THEN** the control plane sends `POST https://api.github.com/app/installations/678/access_tokens` with `Authorization: Bearer <JWT>`, and the JWT has `iss` `12345`, algorithm `RS256` and `exp` at most 600 s after `iat`

#### Scenario: GitHub Enterprise Server
- **WHEN** the credential's API URL is `https://ghe.example.org/api/v3`
- **THEN** the mint request goes to `https://ghe.example.org/api/v3/app/installations/678/access_tokens`

#### Scenario: Plain HTTP API URL
- **WHEN** the credential's API URL is `http://` and `network.allowPlainHttp` is off
- **THEN** no mint request is sent and the use fails with an error naming the credential

### Requirement: GitHub App token used only on its forge
A `github-app` credential SHALL be used only for a project whose forge route is served by the GitHub plugin and has the same API URL as the credential. Otherwise the use SHALL fail with an error naming the credential and both URLs, before any request with the App's JWT.

#### Scenario: Credential for another forge
- **WHEN** a project routed to `apiUrl: https://git.example.org` has `gh-app` with API URL `https://api.github.com` as forge credential and a plugin call runs
- **THEN** the call fails with a configuration error naming `gh-app`, `https://git.example.org` and `https://api.github.com`, and no mint request is sent

#### Scenario: Same URL on a Forgejo route
- **WHEN** `gh-app` has API URL `https://codeberg.org`, which is the API URL of a route served by the Forgejo plugin, and a project on that route uses `gh-app`
- **THEN** the call fails with a configuration error and no request with the App's JWT is sent

### Requirement: GitHub App tokens stay in memory
A GitHub App token SHALL be kept only in memory: in the control plane replica that minted it, and in the gateway pods that receive it with the policy snapshot over the gateway link. It SHALL NOT be written to the database, the secret store, the audit log or any log.

#### Scenario: Token not persisted
- **WHEN** a token for `gh-app` was minted and used for a plugin call and a Git fetch
- **THEN** neither the database nor the secret store holds it, and no log line of the control plane or the gateway contains it

#### Scenario: Restart
- **WHEN** the control plane restarts and a plugin call needs `gh-app`
- **THEN** it mints a new token

### Requirement: One GitHub App mint at a time
Calls that need a GitHub App token while a mint for the same credential runs SHALL wait for that mint instead of starting another.

#### Scenario: Parallel calls
- **WHEN** three plugin calls need `gh-app` at once and no token is cached
- **THEN** exactly one mint request is sent and all three use its token

### Requirement: Rejected tokens replaced once
When an upstream rejects a token and the token is still the current one, the next request for the credential SHALL get a new token. When the rejected token was already replaced, the current token SHALL be returned without obtaining another.

#### Scenario: Two rejections of one token
- **WHEN** two plugin calls with the same GitHub App token both get HTTP `401` and both report the rejection
- **THEN** exactly one new token is minted and both repeated calls use it

### Requirement: Changed credential gets a new token
When a `github-app` credential's App ID, installation ID, API URL or secret reference changes, a token minted for the old values SHALL NOT be used again.

#### Scenario: New installation ID
- **WHEN** a board member changes the installation ID of `gh-app` from `678` to `679` while a token for `678` is cached
- **THEN** the next use mints a token for installation `679`

### Requirement: Mint failures name the credential
A failed mint SHALL fail the use with an error that names the credential reference and the HTTP status or the cause, and SHALL NOT contain the private key, the JWT or the forge's response body. The error SHALL say whether a later attempt may succeed, and when: a rate limit (`429`, or a `403` that GitHub marks as a rate limit), `5xx`, a timeout and a connection error may; other failures need a person.

#### Scenario: Rate limit answered with 403
- **WHEN** the forge answers the mint request with `403` and `retry-after: 20`
- **THEN** the error says a later attempt may succeed after 20 seconds

#### Scenario: Missing permission
- **WHEN** the forge answers the mint request with `403` without `retry-after`, with `x-ratelimit-remaining` above 0 and without a rate limit message
- **THEN** the error says the App may not create tokens for this installation, and no later attempt is suggested

#### Scenario: App uninstalled
- **WHEN** the forge answers the mint request with `404`
- **THEN** the call fails with an error naming `gh-app` and stating that the installation was not found, and no later attempt is suggested

#### Scenario: Key is not an RSA key
- **WHEN** the secret reference of `gh-app` names a value that is not a PEM RSA private key
- **THEN** the call fails with an error naming `gh-app` and `k8s://gh-app/private-key`, and no mint request is sent

#### Scenario: GitHub unavailable
- **WHEN** the forge answers the mint request with `503`
- **THEN** the error names `gh-app` and says a later attempt may succeed

### Requirement: Pause after a failed mint
After a failed mint, the control plane SHALL NOT send another mint request for the same credential before the wait the forge asked for, or for 5 seconds without one. Uses in that time SHALL fail with the same error and the rest of the wait, unless a valid cached token is kept.

#### Scenario: Outage
- **WHEN** a mint for `gh-app` fails with `503` and ten plugin calls need `gh-app` within the next 5 seconds
- **THEN** no further mint request is sent in that time, and each call's error says a later attempt may succeed after the rest of the 5 seconds

#### Scenario: Recovery within a call
- **WHEN** a plugin call needs a new token for `gh-app`, the first mint fails with `503` and the forge answers the next mint
- **THEN** the call waits out the pause, gets the new token and succeeds

### Requirement: Valid token kept when renewal fails
When a mint to renew a cached token fails and the cached token is valid for more than 2 more minutes, the control plane SHALL keep handing out the cached token and log a warning naming the credential. Otherwise the use SHALL fail; an expired token SHALL never be handed out.

#### Scenario: Renewal fails
- **WHEN** the cached token of `gh-app` expires in 9 minutes and the renewal mint fails with `502`
- **THEN** the cached token is used, and the log has a warning naming `gh-app`

#### Scenario: Renewal fails near expiry
- **WHEN** the cached token of `gh-app` expires in 1 minute and the renewal mint fails
- **THEN** the use fails with the mint error

### Requirement: Bot account of a GitHub App
For a `github-app` credential, the control plane SHALL read the App's slug with `GET <API URL>/app` (authenticated with the JWT) with each mint, and SHALL treat `<slug>[bot]` as the login of the account the credential acts as.

#### Scenario: Bot login
- **WHEN** `GET /app` returns slug `dark-factory-acme` for `gh-app`
- **THEN** the bot login of `gh-app` is `dark-factory-acme[bot]`, and calls that reuse the cached token read no slug again
