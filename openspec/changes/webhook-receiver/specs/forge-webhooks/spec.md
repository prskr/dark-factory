# forge-webhooks Specification

## ADDED Requirements

### Requirement: One ingest function
The direct endpoint `POST /webhooks/{plugin}` and the receiver link SHALL call the same ingest function: signature check through the plugin, parsing, filtering, routing and applying. Neither path SHALL have rules the other lacks. An event from the receiver SHALL be verified again by the control plane from the raw body and headers with the control plane's own secret.

#### Scenario: Same result on both paths
- **WHEN** the same signed review event arrives once directly and once through the receiver
- **THEN** both wake the same task with the same message

#### Scenario: Receiver passes a forged event
- **WHEN** the receiver delivers an event whose signature does not match the control plane's secret
- **THEN** the control plane acks it as `rejected` and applies nothing

### Requirement: Opt-in routing through the receiver
A plugin SHALL be routed through the receiver only when `plugins.<name>.webhookReceiver` is `true` (default `false`). The control plane SHALL push a route and the plugin's secret only for these plugins. Setting it for a plugin without a `webhooks` export or without `webhookSecret`, or without `webhookReceiver.address` set, SHALL fail startup naming `plugins.<name>.webhookReceiver`. The direct endpoint SHALL keep answering for every plugin.

#### Scenario: Plugin not opted in
- **WHEN** `plugins.forgejo.webhookReceiver` is unset and `plugins.github.webhookReceiver` is `true`
- **THEN** only `github` is pushed to the receiver, and `/webhooks/forgejo` on the receiver answers `404`

#### Scenario: Opt-in without a secret
- **WHEN** `plugins.github.webhookReceiver` is `true` and `plugins.github.webhookSecret` is unset
- **THEN** startup fails naming `plugins.github.webhookReceiver`

#### Scenario: Direct endpoint stays
- **WHEN** `github` is opted in and a signed request reaches the control plane's `/webhooks/github`
- **THEN** it is processed as before

### Requirement: Delivery record
For each event from the receiver the control plane SHALL insert the receiver's ULID into a delivery table in the same database transaction that applies the event, and SHALL ack only after that transaction commits. An event whose ULID is already recorded SHALL be acked `applied` without being applied again. Rows SHALL expire after `webhookReceiver.retention`, which defaults to and SHALL NOT be shorter than the receiver's `retention.maxAge`.

#### Scenario: Redelivery after a lost ack
- **WHEN** the control plane committed an event, the ack was lost, and the receiver sends the same ULID again
- **THEN** the event is not applied twice and the control plane acks it `applied`

#### Scenario: Database error
- **WHEN** the commit fails because the database is unavailable
- **THEN** no ack is sent, no row exists, and the receiver delivers the event again later

#### Scenario: Expired rows
- **WHEN** a row is older than `webhookReceiver.retention`
- **THEN** it is deleted by the periodic cleanup

### Requirement: Ack outcome
The control plane SHALL ack `applied` when the event was applied, ignored or matched no task, and `rejected` when the failure is permanent: a signature mismatch, a payload the plugin rejects, an unknown or unrouted plugin. It SHALL NOT ack a transient failure (database or plugin call error).

#### Scenario: Ignored event kind
- **WHEN** the receiver delivers a push event
- **THEN** it is acked `applied` and nothing is stored

#### Scenario: Malformed payload
- **WHEN** the plugin answers `invalid-input`
- **THEN** the event is acked `rejected`, and the receiver deletes and counts it

## MODIFIED Requirements

### Requirement: Incoming webhook URL in project settings
The "Incoming webhook" group of a project's "Integrations" tab SHALL show the webhook URL of the forge plugin that serves the project with a "Copy webhook URL" button: `<publicUrl>/webhooks/<plugin>`, or `<webhookReceiver.publicUrl>/webhooks/<plugin>` for a plugin opted in to the receiver. Without that base URL it SHALL show only the path and a hint naming the missing key. The group SHALL say that the webhook secret is shared by every project that plugin serves.

#### Scenario: Webhook URL of a Forgejo project
- **WHEN** an admin opens the "Integrations" tab of project `DF`, served by `forgejo`, on an instance with `publicUrl: https://factory.example.org`
- **THEN** the group shows `https://factory.example.org/webhooks/forgejo` with a "Copy webhook URL" button, and the secret masked

#### Scenario: Without publicUrl
- **WHEN** the instance has no `publicUrl` and an admin opens the tab of `DF`
- **THEN** the group shows `/webhooks/forgejo` and a hint that `publicUrl` makes it a full URL

#### Scenario: Opted-in plugin
- **WHEN** an admin opens the tab of a project served by `github`, opted in, with `webhookReceiver.publicUrl: https://hooks.example.org`
- **THEN** the group shows `https://hooks.example.org/webhooks/github`

#### Scenario: Receiver URL missing
- **WHEN** the plugin is opted in and `webhookReceiver.publicUrl` is unset
- **THEN** the group shows `/webhooks/github` and a hint naming `webhookReceiver.publicUrl`
