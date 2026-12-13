# plugin-host Specification

## ADDED Requirements

### Requirement: Webhook signature scheme export
A plugin that exports `webhooks` SHALL declare its signature scheme through the export `signature-scheme`: the header carrying the signature, a prefix to strip (possibly empty) and the algorithm (`hmac-sha256` only). The host SHALL call it once at load time, without project, credential or network, refuse to load a plugin with an empty header or an error answer, and pass the scheme to the receiver with the route.

#### Scenario: GitHub scheme
- **WHEN** the GitHub plugin is loaded
- **THEN** the host reads header `X-Hub-Signature-256`, prefix `sha256=` and algorithm `hmac-sha256` (unverified until task 1.1 checks both forges)

#### Scenario: Empty header
- **WHEN** a plugin returns an empty header name
- **THEN** the host refuses to load it and names the plugin

#### Scenario: No webhooks export
- **WHEN** a plugin exports no `webhooks` interface
- **THEN** the host calls no scheme export and sends no route for it

### Requirement: Scheme matches the host check
The scheme a plugin declares SHALL describe the check `webhook-signature.verify` performs for that plugin: the signature the plugin passes to `verify` is the hex-decoded value of the declared header after the prefix. A plugin whose `handle-webhook` reads another header than it declared SHALL fail its conformance test.

#### Scenario: Declared header is the one read
- **WHEN** the host test replays a signed delivery built from the declared scheme through `handle-webhook`
- **THEN** the signature check succeeds

#### Scenario: Undeclared header
- **WHEN** a delivery is signed in a header the plugin did not declare
- **THEN** the receiver rejects it with `401`
