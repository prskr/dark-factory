# Spec Delta

## ADDED Requirements

### Requirement: Forgejo OAuth application credentials
A credential reference of kind `oauth` for Forgejo SHALL be bound to one Forgejo instance, the API URL of a route served by the Forgejo plugin. Its authorization endpoint SHALL be `<API URL>/login/oauth/authorize`, its token endpoint `<API URL>/login/oauth/access_token`, its scopes `read:user`, `write:repository` and `write:issue`, and its client authentication `client_secret_post` with a client secret, `none` without.

#### Scenario: Endpoints derived from the route
- **WHEN** a board member saves a Forgejo OAuth application for the route with API URL `https://git.example.org` and client secret `k8s://forgejo-oauth/secret`
- **THEN** the OAuth client has issuer `https://git.example.org`, authorization endpoint `https://git.example.org/login/oauth/authorize`, token endpoint `https://git.example.org/login/oauth/access_token`, the three scopes and `client_secret_post`

#### Scenario: Public client
- **WHEN** a board member saves a Forgejo OAuth application without client secret
- **THEN** the OAuth client uses `none` and every token request sends `client_id` without a secret

### Requirement: Forgejo URL reachable by browsers
A Forgejo OAuth credential SHALL use its Forgejo route's API URL both for the board member's browser (authorization) and for the control plane (token requests). The credential form and the docs SHALL state that this URL must be reachable by board members' browsers.

#### Scenario: Consent page on the route URL
- **WHEN** a board member connects `forgejo-app` for the route with API URL `https://git.example.org`
- **THEN** the browser is sent to `https://git.example.org/login/oauth/authorize` and the code is exchanged at `https://git.example.org/login/oauth/access_token`

### Requirement: Forgejo OAuth token used only on its instance
The plugin host and the Git proxy SHALL use an `oauth` credential's token only for a project whose route is served by the Forgejo plugin and has the credential's issuer as API URL. Otherwise no token SHALL be requested: a plugin call SHALL fail with a `config` error naming the credential and both URLs, and the Git proxy SHALL get no credential for that route (see `git-proxy`).

#### Scenario: Credential of another Forgejo instance
- **WHEN** a project on `codeberg.org` has the forge credential `forgejo-app` with issuer `https://git.example.org`
- **THEN** its forge calls fail with a `config` error naming `forgejo-app`, `https://git.example.org` and `https://codeberg.org`, and the grant is not read

#### Scenario: Route URL changed
- **WHEN** the operator changes the route's `apiUrl` from `https://git.example.org` to `https://forge.example.org`
- **THEN** forge calls with `forgejo-app` fail naming both URLs until a board member edits the credential

### Requirement: OAuth tokens sent as Bearer
The plugin host SHALL send an `oauth` credential's access token as `Authorization: Bearer <token>`, whatever the route's `authScheme`.

#### Scenario: Route with the token scheme
- **WHEN** the Forgejo route has `authScheme: token` and the project's credential is `oauth`
- **THEN** the plugin's API requests carry `Authorization: Bearer <access token>`

### Requirement: Forgejo OAuth tokens work with scopes enforced
A Forgejo OAuth credential SHALL serve every forge call and Git operation of a project with only the requested scopes, on Forgejo 15 or later with `[oauth2] ENABLE_ADDITIONAL_GRANT_SCOPES` on.

#### Scenario: Scoped token on the e2e Forgejo
- **WHEN** the e2e Forgejo 15 has `ENABLE_ADDITIONAL_GRANT_SCOPES` on and a project uses a connected Forgejo OAuth credential
- **THEN** the plugin lists the project's pull requests and the agent's push through the Git proxy succeeds

#### Scenario: Scopes enforced on the e2e Forgejo
- **WHEN** the e2e Forgejo 15 has `ENABLE_ADDITIONAL_GRANT_SCOPES` on and a credential is connected
- **THEN** a request with its access token to an API that needs `read:notification` is refused by Forgejo
