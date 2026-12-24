# webhook-receiver Specification

## Purpose

The webhook receiver is an optional public component of an instance (ADR-0074). It receives forge
webhooks, checks their signature or static credential, keeps them in an on-disk spool and hands
them to the control plane leader, which dials it over gRPC and acknowledges each event once it is
applied. The control plane then needs no public address for webhooks.

## Requirements

### Requirement: Public webhook endpoint
The receiver SHALL serve `POST /webhooks/{plugin}` on its webhook port, and nothing else except the ACME challenge path when built-in ACME is on. It SHALL answer `404` for a plugin without a route, `413` for a body over 1 MiB, `401` when the signature check fails, `429` over the per-IP rate limit, `503` when the spool write fails, and `202` once the event is in the spool. Every response body SHALL be empty.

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

### Requirement: Client address for the rate limit
The receiver SHALL rate-limit by the socket's peer address. It SHALL use the client address from `X-Forwarded-For` only when the peer is listed in `trustedProxies` (default: empty), and SHALL ignore the header from any other peer.

#### Scenario: Untrusted peer
- **WHEN** a peer that is not in `trustedProxies` sends `X-Forwarded-For: 203.0.113.7`
- **THEN** the request counts against the peer's own address, not `203.0.113.7`

#### Scenario: Trusted proxy
- **WHEN** a peer listed in `trustedProxies` forwards two requests with `X-Forwarded-For` of two different clients
- **THEN** each request counts against its client's address

### Requirement: Signature verification at the edge
For an `hmac-sha256` route the receiver SHALL verify each request against the scheme's header and prefix and the webhook secret, both pushed by the control plane: the hex value of the header after the prefix, compared in constant time with the HMAC of the raw body. It SHALL match the header name case-insensitively and trim whitespace, as the plugins do. A failed check SHALL get `401` and SHALL NOT be spooled. The receiver SHALL run no WASM and know no forge by name.

#### Scenario: Header case and whitespace
- **WHEN** a correct signature arrives in `x-hub-signature-256` with a trailing space
- **THEN** the response is `202`

#### Scenario: Missing header or wrong prefix
- **WHEN** the declared header is missing, or its value lacks the declared prefix
- **THEN** the response is `401` and nothing is spooled

#### Scenario: Wrong secret
- **WHEN** a request is signed with another secret
- **THEN** the response is `401` and nothing is spooled

#### Scenario: Scheme from the plugin
- **WHEN** the control plane pushes scheme header `X-Hub-Signature-256`, prefix `sha256=` for plugin `github`
- **THEN** a request is checked against that header and prefix, and a request that carries only another signature header gets `401`

### Requirement: Static credential check at the edge
For a `static-credential` route the receiver SHALL compare the declared header with the pushed credential in constant time (`raw`: the trimmed value; `basic`: the decoded `Basic` value). On success it SHALL remove that header before it writes the spool file and mark the event `verified-by-receiver`. A failed check SHALL get `401` and SHALL NOT be spooled. The receiver SHALL NOT create, forge or re-sign any signature.

#### Scenario: GitLab-style token
- **WHEN** route `probe` declares `static-credential` with header `X-Gitlab-Token`, format `raw`, and a request carries the correct token
- **THEN** the response is `202`, the spool file has no `X-Gitlab-Token` header, and the event is delivered marked `verified-by-receiver`

#### Scenario: Wrong Basic password
- **WHEN** a `basic` route receives `Authorization: Basic` with another password
- **THEN** the response is `401` and nothing is spooled

### Requirement: Secrets in memory only
The receiver SHALL keep webhook secrets and static credentials in memory only. It SHALL NOT write one to the spool, its route list, a log line, a metric or an error message.

#### Scenario: Restart loses secrets
- **WHEN** the receiver restarts and the control plane has not connected yet
- **THEN** no file under the receiver's data directory contains a webhook secret or a static credential

#### Scenario: Unverified static credential event
- **WHEN** a request arrives on a known static-credential route before the credential is back
- **THEN** the spool file holds the SHA-256 digest of the normalised presented credential (`raw`: the trimmed token; `basic`: the decoded `user:password`) and neither the header nor the credential

#### Scenario: Unverified Basic event accepted later
- **WHEN** an unverified `basic` event arrived with `authorization: basic <base64>` (lower-case scheme word) and the correct credential, and the credential returns
- **THEN** the event becomes deliverable and is marked `verified-by-receiver`

### Requirement: Spool directory
The receiver SHALL store each accepted event as one file named by a ULID in the spool directory, written to a temporary file, fsynced and renamed into place before it answers `202`. If the write fails, it SHALL answer `503` and leave no partial file. After a restart it SHALL ignore temporary files and remove them.

#### Scenario: Crash during a write
- **WHEN** the process dies between creating the temporary file and the rename
- **THEN** after the restart the spool holds no file for that event and the forge saw no `202`

#### Scenario: Disk full
- **WHEN** the spool directory has no space
- **THEN** the response is `503`, no partial file remains, and the forge records a failed delivery

### Requirement: Retention
The receiver SHALL delete spool files older than `retention.maxAge` (default 7 days) and, when the spool exceeds `retention.maxBytes` (default 1 GiB), the oldest unverified files first, then the oldest verified ones. Every dropped event SHALL be counted and logged with its ULID and the limit that applied.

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
While a route has no secret, the receiver SHALL spool its events as unverified and SHALL NOT deliver them. When the secret arrives, it SHALL verify each unverified event, mark valid ones deliverable and delete and count the rest as rejected. All events of a route that the new list no longer holds, verified or not, SHALL be deleted and counted as rejected: the control plane would reject them (`forge-webhooks` "Receiver events only for opted-in plugins").

#### Scenario: Secrets return
- **WHEN** three events are unverified and one has a wrong signature
- **THEN** after the route list arrives two events are delivered and one is deleted and counted as rejected

#### Scenario: Route gone after a restart
- **WHEN** two events of `github` are unverified and the pushed route list has no `github`
- **THEN** both are deleted and counted as rejected, and `/webhooks/github` answers `404`

#### Scenario: Verified events of a removed route
- **WHEN** a verified event of `github` waits for delivery and a route list without `github` arrives
- **THEN** the event is deleted and counted as rejected, and it is not delivered

#### Scenario: Flood while unverified
- **WHEN** verified events wait for delivery and unverified events push the spool over `retention.maxBytes`
- **THEN** the oldest unverified events are dropped and counted, and the verified events stay

### Requirement: Ordered delivery with acks
The receiver SHALL send deliverable events in ULID order with at most `delivery.inFlight` (default 8) unacked events, each with its ULID, plugin, raw headers and raw body. It SHALL delete an event's file only after an ack with outcome `applied` or `rejected`. A rejected event SHALL be counted. Without an ack the receiver SHALL resend it after a backoff that grows from 1 s to a cap of 5 min, and after a reconnect. Retention and route removal delete an event without an ack.

#### Scenario: Ack deletes
- **WHEN** the control plane acks a ULID as `applied`
- **THEN** its spool file is deleted and the next event is sent

#### Scenario: No ack
- **WHEN** the control plane does not ack within the backoff
- **THEN** the same event is sent again with the same ULID

#### Scenario: Route removed while in flight
- **WHEN** an event of `github` is sent but not acked and a route list without `github` arrives
- **THEN** the event is deleted and counted as rejected, it is not resent, and a later ack for it is ignored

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

### Requirement: Receiver certificate check
The control plane SHALL verify the receiver's gRPC certificate and host name against `webhookReceiver.tls.ca` when set, else against the system's trusted CAs. No setting SHALL skip the check. Over a connection that fails it, the control plane SHALL send no token and no secret.

#### Scenario: Untrusted receiver certificate
- **WHEN** the receiver presents a certificate that `webhookReceiver.tls.ca` did not issue
- **THEN** the handshake fails, no token and no secret are sent, and the control plane retries with backoff

#### Scenario: Private CA
- **WHEN** the receiver's certificate comes from the Dark Factory CA and `webhookReceiver.tls.ca` holds that CA
- **THEN** the connection succeeds and the routes are pushed

### Requirement: Signing key
Without `webhookReceiver.signingKey` the control plane SHALL use the generated key `df-webhook-receiver-key` of the default secret store, created as an ES384 private key with create-if-absent. With `signingKey.ref` it SHALL only read that key. It SHALL fail startup naming `webhookReceiver.signingKey` when the key cannot be read or created, and SHALL never change an existing value.

#### Scenario: First start without configuration
- **WHEN** `webhookReceiver.signingKey` is unset and the default store holds no `df-webhook-receiver-key`
- **THEN** a private key is created there and used

#### Scenario: Operator-managed key
- **WHEN** `signingKey.ref` points to a reference without a value
- **THEN** startup fails naming `webhookReceiver.signingKey` and the reference, and nothing is created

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
The admin UI SHALL show the receiver's state: connected or not, time last seen, spool depth, age of the oldest event (lag), dropped events, the trust level of each routed plugin, and a warning when the receiver's `retention.maxAge` is longer than `webhookReceiver.retention`. The receiver SHALL send these values over the stream. The page SHALL be reachable only by an `admin`.

#### Scenario: Connected
- **WHEN** the control plane holds a stream and the receiver reported 3 spooled events
- **THEN** the page shows "Connected", a recent last-seen time ("last seen 12 s ago") and 3 events in the spool

#### Scenario: Not connected
- **WHEN** no stream is open
- **THEN** the page shows "Not connected", the last time the receiver was seen, the note "The control plane retries with growing delay. Webhooks keep arriving at the receiver and wait in its spool. The values below are from the receiver's last status.", and the values of the last status

#### Scenario: Trust level per plugin
- **WHEN** `github` (`hmac-sha256`) and a `static-credential` plugin are routed through the receiver
- **THEN** the page shows "HMAC-SHA256: signature checked again by the control plane" for `github` and "Static credential (Basic): checked by the receiver only" for the other plugin (`Raw` for a `raw` credential)

#### Scenario: Delivery records expire too early
- **WHEN** the receiver reports a `retention.maxAge` of 14 days and `webhookReceiver.retention` is 7 days
- **THEN** the page shows, below the header, the warning "The receiver keeps events for 14 days (retention.maxAge), but delivery records expire after 7 days (webhookReceiver.retention). An event the receiver resends later is applied again. Set webhookReceiver.retention to at least 14 days.", and the leader logs it

### Requirement: Receiver status page layout
The status page "Webhook receiver" SHALL be the last entry of the settings sidebar, shown only when `webhookReceiver` is configured. It SHALL show the sections "Connection", "Spool" (rows "Events in spool", "Oldest event", "Dropped", "Rejected", "Retention") and "Routes" (one row per routed plugin), and the button "Download config bundle" in the page header.

#### Scenario: Sections
- **WHEN** an admin opens `/webhook-receiver` on an instance with `webhookReceiver` set
- **THEN** the sidebar marks "Webhook receiver" current and the page shows the sections "Connection", "Spool" and "Routes" and the button "Download config bundle"

#### Scenario: Not configured
- **WHEN** `webhookReceiver` is not set and an admin opens the settings
- **THEN** the sidebar has no "Webhook receiver" entry and `/webhook-receiver` answers `404`

### Requirement: Event ordering is not a promise across restarts
Delivery order SHALL follow the ULID within one stream. A redelivery after a transient failure MAY arrive after later events. The control plane SHALL NOT rely on the order for correctness.

#### Scenario: Redelivery
- **WHEN** event A gets no ack and event B is acked
- **THEN** A is sent again later and the control plane applies it correctly regardless of B
