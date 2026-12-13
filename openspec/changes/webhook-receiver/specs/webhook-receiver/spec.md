# webhook-receiver Specification

## ADDED Requirements

### Requirement: Public webhook endpoint
The receiver SHALL serve `POST /webhooks/{plugin}` on its webhook port, and nothing else except the ACME challenge path when built-in ACME is on. It SHALL answer `404` for a plugin without a route, `413` for a body over 1 MiB, `401` when the signature check fails, `429` over the per-IP rate limit and `202` once the event is in the spool. Every response body SHALL be empty.

#### Scenario: Valid delivery
- **WHEN** GitHub posts a correctly signed event to `/webhooks/github` and the route exists
- **THEN** the response is `202` and one spool file exists for the event

#### Scenario: Plugin without a route
- **WHEN** a request arrives at `/webhooks/forgejo` and `forgejo` is not opted in
- **THEN** the response is `404` and nothing is spooled

#### Scenario: Other paths
- **WHEN** a request arrives at `/` or `GET /webhooks/github`
- **THEN** the response is `404` or `405` and nothing is spooled

#### Scenario: Oversized body
- **WHEN** a request has a 2 MiB body
- **THEN** the response is `413` and nothing is spooled

#### Scenario: Rate limit
- **WHEN** one IP address exceeds `rateLimit.perMinute` requests within a minute
- **THEN** further requests from it get `429` until the window passes, and requests from other addresses are served

### Requirement: Signature verification at the edge
The receiver SHALL verify each request against the plugin's signature scheme (header, prefix, algorithm) and webhook secret, both pushed by the control plane, comparing in constant time over the raw body. A request with a missing header, a wrong prefix or a wrong signature SHALL get `401` and SHALL NOT be spooled. The receiver SHALL run no WASM and know no forge by name.

#### Scenario: Wrong secret
- **WHEN** a request is signed with another secret
- **THEN** the response is `401` and nothing is spooled

#### Scenario: Scheme from the plugin
- **WHEN** the control plane pushes scheme header `X-Hub-Signature-256`, prefix `sha256=` for plugin `github`
- **THEN** a request is checked against that header and prefix, and a request that carries only another signature header gets `401`

### Requirement: Secrets in memory only
The receiver SHALL keep webhook secrets in memory only. It SHALL NOT write a secret to the spool, its route list, a log line, a metric or an error message.

#### Scenario: Restart loses secrets
- **WHEN** the receiver restarts and the control plane has not connected yet
- **THEN** no file under the receiver's data directory contains a webhook secret

### Requirement: Spool directory
The receiver SHALL store each accepted event as one file named by a ULID in the spool directory, written to a temporary file, fsynced and renamed into place before it answers `202`. If the write fails, it SHALL answer `503` and leave no partial file. After a restart it SHALL ignore temporary files and remove them.

#### Scenario: Crash during a write
- **WHEN** the process dies between creating the temporary file and the rename
- **THEN** after the restart the spool holds no file for that event and the forge saw no `202`

#### Scenario: Disk full
- **WHEN** the spool directory has no space
- **THEN** the response is `503`, no partial file remains, and the forge records a failed delivery

### Requirement: Retention
The receiver SHALL delete spool files older than `retention.maxAge` (default 7 days) and, when the spool exceeds `retention.maxBytes` (default 1 GiB), the oldest files first. Every dropped event SHALL be counted and logged with its ULID and the limit that applied.

#### Scenario: Size limit reached
- **WHEN** a new event pushes the spool over `retention.maxBytes`
- **THEN** the oldest events are deleted until the spool fits, and the dropped counter rises by their number

#### Scenario: Age limit
- **WHEN** an event is older than `retention.maxAge` and still unacked
- **THEN** it is deleted and counted as dropped

### Requirement: Control plane link
The receiver SHALL serve one gRPC port, separate from the webhook port, always over TLS. It SHALL accept one bidirectional stream at a time, from a client that presents a valid bearer JWT. A second stream SHALL replace the first. The receiver SHALL start and accept webhooks without a connected control plane.

#### Scenario: Plain connection
- **WHEN** a client connects to the gRPC port without TLS
- **THEN** the handshake fails

#### Scenario: Leader change
- **WHEN** a new leader opens a stream while the old stream is still open
- **THEN** the old stream is closed and the new one receives the unacked events

#### Scenario: Control plane away
- **WHEN** no control plane is connected
- **THEN** the webhook port keeps answering `202` for known routes and events stay in the spool

### Requirement: JWT authentication
The receiver SHALL accept a stream only with an ES384 JWT whose signature matches one of the configured public keys, whose `aud` equals the receiver ID, and that has not expired. The lifetime SHALL NOT exceed 10 minutes. The receiver SHALL hold public keys only, a list so that a key can rotate.

#### Scenario: Wrong audience
- **WHEN** a token carries the `aud` of another receiver
- **THEN** the stream is rejected as unauthenticated

#### Scenario: Expired or too long-lived
- **WHEN** a token is expired, or its lifetime is 1 hour
- **THEN** the stream is rejected as unauthenticated

#### Scenario: Key rotation
- **WHEN** the receiver lists the old and the new public key and the control plane signs with the new one
- **THEN** the stream is accepted; after the old key is removed, a token signed with it is rejected

### Requirement: Routes pushed by the control plane
After connecting, the control plane SHALL push the route list: per opted-in plugin its name, signature scheme and secret. The receiver SHALL replace its routes with the list, keep the route names (not the secrets) on disk, and answer `404` for any other plugin.

#### Scenario: Route removed
- **WHEN** the control plane pushes a list without `github`
- **THEN** `/webhooks/github` answers `404` from then on

#### Scenario: Restart with known routes
- **WHEN** the receiver restarts, the route `github` was known and no secrets arrived yet
- **THEN** `/webhooks/github` answers `202` for a request and spools it as unverified

### Requirement: Unverified events
While a route has no secret, the receiver SHALL spool its events as unverified and SHALL NOT deliver them. When the secret arrives, it SHALL verify each unverified event, mark valid ones deliverable and delete and count the rest as rejected.

#### Scenario: Secrets return
- **WHEN** three events are unverified and one has a wrong signature
- **THEN** after the route list arrives two events are delivered and one is deleted and counted as rejected

#### Scenario: Flood while unverified
- **WHEN** unverified events exceed `retention.maxBytes`
- **THEN** the oldest are dropped and counted, like any other event

### Requirement: Ordered delivery with acks
The receiver SHALL send deliverable events in ULID order with at most `delivery.inFlight` (default 8) unacked events, each with its ULID, plugin, raw headers and raw body. It SHALL delete an event's file only after an ack with outcome `applied` or `rejected`. A rejected event SHALL be counted. Without an ack the receiver SHALL resend it after a backoff that grows from 1 s to a cap of 5 min, and after a reconnect.

#### Scenario: Ack deletes
- **WHEN** the control plane acks a ULID as `applied`
- **THEN** its spool file is deleted and the next event is sent

#### Scenario: No ack
- **WHEN** the control plane does not ack within the backoff
- **THEN** the same event is sent again with the same ULID

#### Scenario: Window
- **WHEN** 20 events are deliverable and `delivery.inFlight` is 8
- **THEN** 8 events are sent and the next one goes out after an ack

### Requirement: Control plane connection and routes
The control plane leader SHALL dial the receiver when `webhookReceiver.address` is set, authenticate with a JWT signed by `webhookReceiver.signingKey` (`aud` = `webhookReceiver.id`, lifetime 5 minutes, sent once per connection), push the routes of the plugins with `webhookReceiver: true`, and reconnect with backoff. A non-leader replica SHALL NOT dial.

#### Scenario: Leader dials
- **WHEN** a replica becomes leader and `webhookReceiver.address` is set
- **THEN** it opens the stream, sends its token and pushes the routes

#### Scenario: Not the leader
- **WHEN** a replica is not the leader
- **THEN** it opens no connection to the receiver

#### Scenario: Receiver unreachable
- **WHEN** the receiver is down
- **THEN** the control plane retries with growing delay, serves its other routes, and the status view shows "not connected"

### Requirement: Signing key
`webhookReceiver.signingKey` SHALL hold a secret reference (`ref`) and whether the control plane may generate the key pair (`generate`), like `webhookSecret`. With generation allowed and no value, the control plane SHALL create an ES384 private key with create-if-absent and SHALL use the stored value if another replica won. It SHALL fail startup naming `webhookReceiver.signingKey` when the key cannot be read or created. It SHALL never change an existing value.

#### Scenario: First start
- **WHEN** `generate` is true and the reference has no value
- **THEN** a private key is stored under the reference and used

#### Scenario: Unreadable key
- **WHEN** the reference points to a store that refuses it
- **THEN** startup fails naming `webhookReceiver.signingKey` and the reference

### Requirement: Config bundle download
An admin SHALL be able to download a configuration bundle from the admin UI: the public key, the receiver ID and the receiver settings the control plane knows. The bundle SHALL NOT contain the private key or any webhook secret.

#### Scenario: Download
- **WHEN** an admin downloads the bundle
- **THEN** it contains the public key and the receiver ID, and no private key or webhook secret

#### Scenario: Without admin
- **WHEN** a user with only `board-member` requests the bundle
- **THEN** the response is `403`

### Requirement: Webhook port TLS
The webhook port SHALL support three modes: plain HTTP (behind a proxy or Gateway), certificate and key files that the receiver reloads when they change, and built-in ACME. The mode SHALL be set in the receiver's configuration; without a TLS setting the mode is plain HTTP.

#### Scenario: Files reloaded
- **WHEN** the certificate file is replaced while the receiver runs
- **THEN** new connections use the new certificate without a restart

#### Scenario: Plain behind a proxy
- **WHEN** no TLS setting is configured
- **THEN** the webhook port serves plain HTTP

### Requirement: gRPC port TLS
The gRPC port SHALL serve TLS from certificate and key files (reloaded), built-in ACME, or, in the Helm chart, a cert-manager `Certificate` for `issuerRef`. The receiver SHALL refuse to start the gRPC port without one of them.

#### Scenario: No certificate
- **WHEN** the configuration has no gRPC certificate source
- **THEN** the receiver fails to start and names the setting

### Requirement: Receiver metrics
The receiver SHALL expose Prometheus metrics: spool depth (events and bytes), age of the oldest event, events accepted, rejected (by reason) and dropped (by limit), and whether a control plane is connected. Metrics SHALL carry no plugin secret and no event content.

#### Scenario: Accepted and dropped
- **WHEN** one event is accepted and one is dropped by `maxBytes`
- **THEN** the accepted counter and the dropped counter for `maxBytes` each rise by one

### Requirement: Status in the admin UI
The admin UI SHALL show the receiver's state: connected or not, time last seen, spool depth, age of the oldest event (lag) and dropped events. The receiver SHALL send these over the stream. The page SHALL be reachable only by an `admin`.

#### Scenario: Connected
- **WHEN** the control plane holds a stream and the receiver reported 3 spooled events
- **THEN** the page shows "connected", a recent last-seen time and 3 events in the spool

#### Scenario: Not connected
- **WHEN** no stream is open
- **THEN** the page shows "not connected" and the last time the receiver was seen

### Requirement: Event ordering is not a promise across restarts
Delivery order SHALL follow the ULID within one stream. A redelivery after a transient failure MAY arrive after later events. The control plane SHALL NOT rely on the order for correctness.

#### Scenario: Redelivery
- **WHEN** event A gets no ack and event B is acked
- **THEN** A is sent again later and the control plane applies it correctly regardless of B
