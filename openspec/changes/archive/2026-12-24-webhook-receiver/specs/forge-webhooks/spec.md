# Spec Delta

## ADDED Requirements

### Requirement: One ingest function
The direct endpoint `POST /webhooks/{plugin}` and the receiver link SHALL call the same ingest function: signature check through the plugin, parsing, filtering, routing and applying. Neither path SHALL have rules the other lacks. An event of an `hmac-sha256` plugin from the receiver SHALL be verified again by the control plane from the raw body and headers with the control plane's own secret.

#### Scenario: Same result on both paths
- **WHEN** the same signed review event arrives once directly and once through the receiver
- **THEN** both wake the same task with the same message

#### Scenario: Receiver passes a forged event
- **WHEN** the receiver delivers an event whose signature does not match the control plane's secret
- **THEN** the control plane acks it as `rejected` and applies nothing

### Requirement: Trust in the receiver's check for static credentials
For an opted-in plugin whose declared scheme is `static-credential`, the control plane SHALL accept an event from the receiver marked `verified-by-receiver` without its own check. It SHALL decide by the plugin's declared scheme, not by the mark alone: it SHALL ack `rejected` an event of an `hmac-sha256` plugin that carries the mark, and an event of a `static-credential` plugin that lacks it.

#### Scenario: Static credential event from the receiver
- **WHEN** the receiver delivers an event of a `static-credential` plugin marked `verified-by-receiver`, without the credential header
- **THEN** the control plane applies it and acks `applied`

#### Scenario: Mark on an HMAC plugin
- **WHEN** the receiver delivers an event of `github` marked `verified-by-receiver`
- **THEN** the control plane acks it `rejected` and applies nothing

### Requirement: Receiver events only for opted-in plugins
The control plane SHALL ack `rejected` and apply nothing for every receiver event of a plugin whose `webhookReceiver` is not `true`, whatever its scheme and mark. Only the direct endpoint serves plugins that are not opted in.

#### Scenario: Static event of a plugin that is not opted in
- **WHEN** the receiver delivers an event marked `verified-by-receiver` for a `static-credential` plugin that is not opted in
- **THEN** the control plane acks it `rejected` and applies nothing

#### Scenario: Plugin opted out while events wait
- **WHEN** `plugins.github.webhookReceiver` was set to `false` and the receiver still delivers an older `github` event
- **THEN** the control plane acks it `rejected`, even though its signature is valid

### Requirement: Static credential as webhook secret
For a `static-credential` plugin the `webhookSecret` SHALL hold the credential: the token for `raw`, `user:password` for `basic`. A generated `basic` credential SHALL be `dark-factory:<64 hex characters>`. The project webhook page SHALL show a `basic` credential to admins as user and password, masked like the secret today.

#### Scenario: Generated Basic credential
- **WHEN** a `basic` plugin's `webhookSecret` has `generate: true` and no value
- **THEN** the stored value is `dark-factory:` followed by 64 hex characters

#### Scenario: Basic credential on the project page
- **WHEN** an admin opens the "Integrations" tab of a project served by a `basic` plugin
- **THEN** the group shows the field "User" with the stored user and a copy button, and the field "Password" masked with "Show password" and "Copy password" buttons, in place of the field "Secret"; the intro says "credential" instead of "secret"

### Requirement: One transaction per delivery
On both paths the writes of one delivery (queued messages, merge completions) SHALL commit in one database transaction, so a delivery is applied completely or not at all. Forge lookups of the filters SHALL run before that transaction.

#### Scenario: Delivery that wakes two tasks
- **WHEN** a delivery wakes two tasks and the write for the second task fails
- **THEN** no message is queued for either task, and the delivery fails as a whole

### Requirement: Opt-in routing through the receiver
A plugin SHALL be routed through the receiver only when `plugins.<name>.webhookReceiver` is `true` (default `false`). The control plane SHALL push a route and the plugin's secret only for these plugins. Setting it for a plugin without a `webhooks` export or without `webhookSecret`, or without `webhookReceiver.address` set, SHALL fail startup naming `plugins.<name>.webhookReceiver`. The direct endpoint SHALL keep answering for every plugin.

#### Scenario: Plugin not opted in
- **WHEN** `plugins.forgejo.webhookReceiver` is unset and `plugins.github.webhookReceiver` is `true`
- **THEN** only `github` is pushed to the receiver, and `/webhooks/forgejo` on the receiver answers `404`

#### Scenario: Opt-in without a secret
- **WHEN** `plugins.github.webhookReceiver` is `true` and `plugins.github.webhookSecret` is unset
- **THEN** startup fails naming `plugins.github.webhookReceiver`

#### Scenario: Opt-in without a receiver address
- **WHEN** `plugins.github.webhookReceiver` is `true` and `webhookReceiver.address` is unset
- **THEN** startup fails naming `plugins.github.webhookReceiver`

#### Scenario: Opt-in without a webhooks export
- **WHEN** `plugins.example.webhookReceiver` is `true` and the plugin `example` exports no `webhooks` interface
- **THEN** startup fails naming `plugins.example.webhookReceiver`

#### Scenario: Direct endpoint stays
- **WHEN** `github` is opted in and a signed request reaches the control plane's `/webhooks/github`
- **THEN** it is processed as before

### Requirement: Delivery record
For each event from the receiver the control plane SHALL insert the receiver's ULID into a delivery table in the same database transaction that applies the event, and SHALL ack only after that transaction commits. A rejected event SHALL be recorded with outcome `rejected`. Rows SHALL expire after `webhookReceiver.retention` (default 7 days).

#### Scenario: Database error
- **WHEN** the commit fails because the database is unavailable
- **THEN** no ack is sent, no row exists, and the receiver delivers the event again later

#### Scenario: Expired rows
- **WHEN** a row is older than `webhookReceiver.retention`
- **THEN** it is deleted by the periodic cleanup

### Requirement: Duplicate deliveries
An event whose ULID is already recorded SHALL be acked with the recorded outcome and SHALL NOT be applied again. When the row exists before processing starts, the plugin SHALL NOT be called.

#### Scenario: Redelivery after a lost ack
- **WHEN** the control plane committed an event, the ack was lost, and the receiver sends the same ULID again
- **THEN** the plugin is not called, the event is not applied twice, and the control plane acks it `applied`

#### Scenario: Two leaders during a hand-over
- **WHEN** the old and the new leader process the same ULID at the same time
- **THEN** the event is applied once; the second transaction finds the row and acks the recorded outcome

### Requirement: Ack outcome
The control plane SHALL ack `applied` when the event was applied, ignored or matched no task, and `rejected` when the failure is permanent: a signature mismatch, a payload the plugin rejects, an unknown plugin, or a plugin that is not opted in. It SHALL NOT ack a transient failure (a database error, a failed plugin call, or a failed forge lookup of the wake filter).

#### Scenario: Ignored event kind
- **WHEN** the receiver delivers a push event
- **THEN** it is acked `applied` and nothing is stored

#### Scenario: Malformed payload
- **WHEN** the plugin answers `invalid-input`
- **THEN** the event is acked `rejected`, and the receiver deletes and counts it

## MODIFIED Requirements

### Requirement: Webhook metric
The control plane SHALL count webhook deliveries by plugin, outcome (`accepted`, `unauthorized`, `not_found`, `too_large`, `invalid`, `error`, and `duplicate` for a recorded ULID) and origin (`direct` for the HTTP endpoint, `receiver` for the receiver link). A delivery for a loaded plugin SHALL be counted under the plugin's name, any other name under `unknown`, so the label set stays bounded by the configuration.

#### Scenario: Rejected signature counted
- **WHEN** a request to `/webhooks/forgejo` fails the signature check
- **THEN** the counter for plugin `forgejo`, outcome `unauthorized` and origin `direct` increases by one

#### Scenario: Loaded plugin without secret counted
- **WHEN** a hand-written instance config loads `plugins.github` without `webhookSecret` and a request arrives at `/webhooks/github`
- **THEN** the counter for plugin `github` and outcome `not_found` increases by one

#### Scenario: Loaded plugin without webhook support counted
- **WHEN** a loaded plugin `example` exports no `webhooks` interface and a request arrives at `/webhooks/example`
- **THEN** the counter for plugin `example` and outcome `not_found` increases by one

#### Scenario: Receiver event counted
- **WHEN** the receiver delivers an event of `github` that is applied, and later the same ULID again
- **THEN** the counter for plugin `github`, origin `receiver` rises once for outcome `accepted` and once for outcome `duplicate`

### Requirement: Signature verification
A request SHALL be accepted only if it passed the check of the plugin's declared scheme. `hmac-sha256`: the plugin verified the signature through the host, as the HMAC-SHA256 of the raw body with the webhook secret, compared in constant time; events without that SHALL get `401` and be discarded. `static-credential`: the host's check before the plugin call (`plugin-host` "Static credential check by the host").

#### Scenario: Wrong secret
- **WHEN** a request is signed with another secret
- **THEN** the response is `401` and nothing is stored

#### Scenario: Plugin skips verification
- **WHEN** an `hmac-sha256` plugin returns events without calling the verification
- **THEN** the response is `401` and the events are discarded

#### Scenario: Wrong static credential
- **WHEN** a request to a `static-credential` plugin carries a wrong token
- **THEN** the response is `401`, the plugin is not called, and nothing is stored

### Requirement: Incoming webhook URL in project settings
The "Incoming webhook" group of a project's "Integrations" tab SHALL show, with a "Copy webhook URL" button, `<base>/webhooks/<plugin>` for the plugin that serves the project (`configuration-management` "Forge of a project"). `<base>` is `webhookReceiver.publicUrl` for a plugin opted in to the receiver, else `publicUrl`; without it the group SHALL show the path and a hint naming the missing key. The group SHALL say that the secret is shared by every project of that plugin.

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
- **THEN** the group shows `/webhooks/github` and the hint "Only the path is known: set webhookReceiver.publicUrl in the instance config to show the full URL."
