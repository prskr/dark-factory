# Spec Delta

## ADDED Requirements

### Requirement: Webhook signature scheme export
A plugin that exports `webhooks` SHALL declare how its deliveries are authenticated through the export `signature-scheme`, a variant: `hmac-sha256 { header, prefix }` or `static-credential { header, format }` with `format` `basic` or `raw`. The host SHALL call the export once at load time, without project, credential or network, SHALL refuse to load a plugin whose answer is an error or has an empty header, and SHALL pass the scheme to the receiver with the route.

#### Scenario: GitHub scheme
- **WHEN** the GitHub plugin is loaded
- **THEN** the host reads `hmac-sha256` with header `X-Hub-Signature-256` and prefix `sha256=`

#### Scenario: Forgejo scheme
- **WHEN** the Forgejo plugin is loaded
- **THEN** the host reads `hmac-sha256` with header `X-Forgejo-Signature` and an empty prefix

#### Scenario: Static credential scheme
- **WHEN** the test plugin declares `static-credential` with header `Authorization` and format `basic`
- **THEN** the host loads it and routes its deliveries through the static credential check

#### Scenario: Empty header
- **WHEN** a plugin returns an empty header name
- **THEN** the host refuses to load it and names the plugin

#### Scenario: No webhooks export
- **WHEN** a plugin exports no `webhooks` interface
- **THEN** the host calls no scheme export and sends no route for it

#### Scenario: Plugin built before the export
- **WHEN** a plugin exports `webhooks` from an older contract, without `signature-scheme`
- **THEN** the host refuses to load it with an error naming the plugin and the missing export `signature-scheme`

### Requirement: Scheme matches the host check
For an `hmac-sha256` plugin, the scheme SHALL describe the signature its `handle-webhook` passes to `webhook-signature.verify`: the hex-decoded value of the declared header (name matched case-insensitively, whitespace trimmed) after the declared prefix. Each forge plugin SHALL have a conformance test that checks this.

#### Scenario: Declared header is the one read
- **WHEN** the conformance test signs a delivery as the declared scheme describes and passes it to `handle-webhook`
- **THEN** the signature check succeeds

#### Scenario: Undeclared header
- **WHEN** the conformance test signs a delivery correctly but puts the signature only in another header
- **THEN** `handle-webhook` answers that the signature is not verified

### Requirement: Static credential check by the host
For a `static-credential` plugin the host SHALL check the declared header against the plugin's `webhookSecret` in constant time before it calls `handle-webhook` (`raw`: the trimmed value; `basic`: the decoded `Basic` value, `user:password`). On success it SHALL remove the header and call `handle-webhook` with the delivery marked verified, without a `webhook-signature.verify` call. On failure it SHALL answer not verified without calling the plugin.

#### Scenario: Correct Basic credential
- **WHEN** a delivery carries `Authorization: basic <base64 of the credential>`
- **THEN** the plugin is called, its events count, and the plugin does not see the `Authorization` header

#### Scenario: Wrong raw token
- **WHEN** a raw-token plugin receives a delivery with another token in its header
- **THEN** the delivery is not verified and the plugin is not called

#### Scenario: Missing header
- **WHEN** the declared header is absent
- **THEN** the delivery is not verified and the plugin is not called
