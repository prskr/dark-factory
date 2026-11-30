## MODIFIED Requirements

### Requirement: Capability detection
At load time the host SHALL detect which capability interfaces (`pull-requests`, `issues`, `webhooks`, `ci`, `webhook-registration`) a component exports and SHALL refuse to load components whose imports go beyond world `plugin-base`. World `plugin-base` includes the host interface `webhook-signature`. Every import of world `plugin-base`, including the interfaces it pulls in transitively, SHALL be accepted.

#### Scenario: Forge plugin
- **WHEN** the Forgejo component is loaded
- **THEN** the host reports the capabilities `pull-requests`, `issues`, `webhooks` and `ci`

#### Scenario: Plugin with webhook registration
- **WHEN** a component exports `pull-requests`, `issues`, `webhooks` and `webhook-registration`
- **THEN** the host reports all four capabilities

#### Scenario: Plugin importing filesystem
- **WHEN** a component imports `wasi:filesystem/preopens`
- **THEN** loading fails naming the import

#### Scenario: Plugin importing the signature check
- **WHEN** a component imports `webhook-signature`
- **THEN** it loads

#### Scenario: Contract gains an import
- **WHEN** world `plugin-base` imports an interface the host does not accept
- **THEN** the host's test suite fails naming that interface

#### Scenario: Plugin without CI
- **WHEN** a component exports `pull-requests` and `issues` but not `ci`
- **THEN** it loads, and CI tool calls for its projects fail as not supported

## ADDED Requirements

### Requirement: Shared secret check in the host
The host SHALL offer plugins a second check next to the signature check: given candidate bytes the plugin read from the request (for example a Basic password or a header), it SHALL return whether they equal the plugin's webhook secret, compared in constant time. A request SHALL count as verified when either check returned true. Outside a webhook call the check SHALL return false.

#### Scenario: Matching shared secret
- **WHEN** a plugin passes the Basic password of a request that carries the plugin's webhook secret
- **THEN** the check returns true and the host accepts the events

#### Scenario: Wrong shared secret
- **WHEN** a plugin passes a candidate that differs from the secret in one byte
- **THEN** the check returns false, and the host answers `401` if no other check returned true

#### Scenario: Shared secret outside a webhook
- **WHEN** a plugin calls the shared secret check during `create`
- **THEN** it returns false

### Requirement: Webhook secret in request bodies
For a request marked with the header `x-df-insert-webhook-secret: 1`, the host SHALL replace every `{{webhook-secret}}` in the body with the plugin's webhook secret and remove the header, only for requests to the plugin's allowed hosts. A marked request of a plugin without a webhook secret SHALL fail with a `config` error. The host SHALL never insert the secret into unmarked requests, URLs or headers.

#### Scenario: Marked request
- **WHEN** a plugin sends a marked `POST` whose body contains `"password":"{{webhook-secret}}"`
- **THEN** the upstream receives the body with the secret in place of the placeholder and without the marker header

#### Scenario: Unmarked request
- **WHEN** a plugin sends a body containing `{{webhook-secret}}` without the marker
- **THEN** the upstream receives the placeholder unchanged

#### Scenario: Plugin without a webhook secret
- **WHEN** a plugin without `webhookSecret` sends a marked request
- **THEN** the request fails with a `config` error naming `webhookSecret`, and no connection is opened
