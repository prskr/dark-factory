# Spec Delta

## MODIFIED Requirements

### Requirement: Credentials injected by the host
The host SHALL set the `Authorization` header from the instance's credential on every allowed request, in the plugin's configured scheme (`authScheme`: `token` → `token <credential>`, the default; `bearer` → `Bearer <credential>`), replacing any `Authorization` header set by the plugin. The credential SHALL be the current token of the project's forge credential, by its credential kind. The plugin SHALL never receive the credential value.

#### Scenario: Plugin sets its own header
- **WHEN** a plugin sends `Authorization: Bearer fake`
- **THEN** the upstream receives the host-injected credential instead

#### Scenario: Bearer scheme
- **WHEN** `plugins.github.authScheme` is `bearer`
- **THEN** the upstream receives `Authorization: Bearer <credential>`

#### Scenario: Unknown scheme
- **WHEN** `authScheme` is `basic`
- **THEN** `serve` exits at startup with an error naming the plugin and the value

#### Scenario: Minted token
- **WHEN** the project's forge credential has kind `github-app` and a plugin requests `https://api.github.com/repos/b/y/pulls`
- **THEN** the upstream receives the minted token in the `Authorization` header, and the private key is never sent

## ADDED Requirements

### Requirement: Rejected expiring token
When a request of a plugin call that carried an expiring token gets HTTP `401` and the call fails as unauthorized, the host SHALL report the token as rejected, get the credential's token again and run the call once more. Any other failure, and any failure with a fixed token, SHALL NOT be repeated for this reason.

#### Scenario: Revoked GitHub App token
- **WHEN** a plugin call with a cached GitHub App token gets HTTP `401` and the next mint succeeds
- **THEN** the call runs once more with the new token and returns its result

#### Scenario: Still unauthorized
- **WHEN** the repeated call gets HTTP `401` as well
- **THEN** the call fails as unauthorized, and no third attempt is made

#### Scenario: Missing permission
- **WHEN** a plugin call with a GitHub App token gets HTTP `403` and fails as unauthorized
- **THEN** the call fails without a second attempt, and the cached token is kept

#### Scenario: Fixed token rejected
- **WHEN** a plugin call with a credential of kind `token` gets HTTP `401`
- **THEN** the call fails as unauthorized without a second attempt

### Requirement: Transient token failures are retried
Getting the credential's token SHALL be part of each attempt of a plugin call. When it fails for a reason that may pass on its own, the attempt SHALL fail as rate limited with the wait the error names, or as a transport error without one, so the call's retry policy and its callers retry it. Other token failures SHALL fail as configuration errors.

#### Scenario: Mint answered with 503
- **WHEN** a plugin call needs a new GitHub App token and the mint gets `503` twice, then succeeds
- **THEN** the call retries, waiting out each pause after a failed mint, and succeeds

#### Scenario: Issue creation during an outage
- **WHEN** an approved `create-issue` request runs while every mint gets `503`
- **THEN** the request is queued again and not recorded as failed

### Requirement: Bot login setting
For a forge credential of kind `github-app`, the host SHALL give the plugin instance the setting `bot-login` with the App's bot login. For kind `token`, the host SHALL NOT set `bot-login`. A `bot-login` in the plugin's configured settings SHALL never reach the plugin.

#### Scenario: GitHub App credential
- **WHEN** a plugin instance serves a project whose forge credential is `gh-app` with bot login `dark-factory-acme[bot]`
- **THEN** the plugin reads `bot-login` = `dark-factory-acme[bot]`

#### Scenario: Token credential
- **WHEN** a plugin instance serves a project whose forge credential has kind `token`
- **THEN** reading `bot-login` returns nothing

#### Scenario: Configured bot login
- **WHEN** `plugins.github.settings` sets `bot-login: someone` and the project's forge credential has kind `token`
- **THEN** reading `bot-login` returns nothing
