# Design

## Context

Decisions confirmed in chat DF-69-CHAT (19 decisions); [ADR-0074](../../../docs/adr/0074-edge-webhook-receiver.md) records the choice and the rejected alternatives. This document covers how it is built.

Today: `POST /webhooks/{plugin}` lives in `crates/df-web/src/webhooks.rs` on the UI listener. The route calls a trait named `WebhookReceiver` (`receive`, `secret`, `setup`) that `crates/dark-factory/src/forge.rs` implements; the plugin parses, the host verifies through `webhook-signature.verify` ([ADR-0015](../../../docs/adr/0015-webhook-filtering-and-routing.md)). Secrets are read at startup from the secret store (`PluginConfig::webhook_secret`, `crates/df-core/src/config.rs`). The control plane runs several replicas with a leader ([ADR-0003](../../../docs/adr/0003-control-plane-stack.md)). `crates/df-tls` has certificate reloading (`reload.rs`).

```mermaid
sequenceDiagram
    participant F as Cloud forge
    participant R as Webhook receiver
    participant CP as Control plane (leader)
    CP->>R: dial gRPC (TLS) + JWT ES384
    CP->>R: push routes (plugin, signature scheme, secret)
    F->>R: POST /webhooks/{plugin}
    R->>R: verify HMAC, write spool file (ULID)
    R-->>F: 202
    R->>CP: event (ULID, raw headers + body)
    CP->>CP: verify again, plugin handle-webhook, apply + record ULID (one transaction)
    CP->>R: ack(ULID, applied | rejected)
    R->>R: delete spool file
```

## Goals / Non-Goals

**Goals:**
- No inbound internet exposure of the control plane for webhooks.
- No event lost while the control plane is down, restarting or failing a transaction, within the retention limits.
- The receiver knows no forge; adding a forge plugin needs no receiver change.
- Three deploy targets: in-cluster, DMZ host, Docker Compose.

**Non-Goals:**
- Alert rules for the receiver's metrics: no backlog task (rejected by the board member, 2026-12-14).
- Receiver replicas or multiple receivers per instance: rejected.
- Moving OAuth or OIDC callbacks to the receiver: rejected.
- Fixing TD-115 for the direct endpoint: stays tech debt (`docs/tech-debt/TD-115.md`), no backlog task.
- Hot reload of the receiver's public key list or retention: a restart applies them (rotation is rare).

## Decisions

### D1: One ingest function, both paths

The ingest path exists today and stays where it is: `ForgeWebhooks::receive` in `crates/dark-factory/src/forge.rs` verifies and parses through the plugin (`ForgeRouter::handle_webhook`, `df-plugins`) and hands the events to `WebhookApplier::apply` (`crates/df-orchestrator/src/webhooks.rs`), which matches projects, routes, filters and writes. `df-orchestrator` does not depend on `df-plugins`, so the ingest function cannot move there without a new seam; it does not need to. Both paths call `ForgeWebhooks` through the `df-web` trait, which gains the origin:

```rust
/// The receiver's ULID, the dedup key (`df-core`, next to the webhook types).
struct DeliveryId(Ulid);
enum Origin { Direct, Receiver { receiver_id: String, delivery: DeliveryId, verified_by_receiver: bool } }
enum Outcome { Applied, Rejected(WebhookRejection), Transient(IngestError) }
```

`IngestError` is a `thiserror` enum over the existing sources (`OrchestratorError` from the applier, the plugin's `WebhookError::Failed`), not a string. For a `static-credential` plugin the check is the host's pre-check on the direct path and the receiver's check on the receiver path (D13). With `Origin::Receiver` the function first checks that the plugin is opted in (`webhookReceiver: true`); any other receiver event is `Rejected`, whatever its scheme and mark. The direct endpoint maps the outcome to HTTP status as today (`Transient` → `500`). The receiver link maps it to an ack (`Applied`, `Rejected`) or no ack (`Transient`).

**Transactions today (verified).** `WebhookApplier::apply` opens one transaction per (event, task) in `apply_to_task` and commits it before the next task. The reads (`webhook_projects`, `target_tasks`) and the forge lookups of the wake filter (`whoami`, `author_role`) run between those transactions. A delivery that wakes two tasks can commit the first and fail on the second. So "apply and record the ULID in one transaction" needs a change:

1. **Plan** without writing: the existing reads and filters produce a list of writes (`QueueEvent(task, event)` or `CompleteOnMerge(task, actor)`). Forge calls stay in this step, outside any transaction.
2. **Commit** in one transaction: with a receiver origin, insert the delivery row first (`ON CONFLICT DO NOTHING`); if the row exists, roll back and return its stored outcome. Then run every planned write (`queue_event_tx`, `complete_on_merge_tx`, both already take a transaction) and commit.

The direct path uses the same two steps without the delivery row, so a delivery is all-or-nothing on both paths. A duplicate check before step 1 (read the row) skips the plugin call for a ULID that is already recorded when processing starts; the insert in step 2 is the authority, so two leaders during a hand-over cannot both apply (the second may already have called the plugin, then finds the row and rolls back).

**Rename.** The `df-web` trait `WebhookReceiver` clashes in name with the new component; it becomes `WebhookIngest` (task 3.1).

### D2: Opt-in routing and configuration

```yaml
webhookReceiver:               # absent: no receiver link
  address: https://receiver.example.org:9443   # gRPC endpoint the leader dials
  id: df-prod                  # receiver ID, the JWT audience
  publicUrl: https://hooks.example.org         # shown on the project webhook page
  retention: 168h              # delivery record lifetime, at least the receiver's retention.maxAge
  signingKey:                  # optional; absent: generated in the default secret store
    ref: bao://kv/df/receiver-key   # only to use an existing key; it is never generated
  tls:
    ca: /etc/dark-factory/receiver-ca.pem      # optional; else the system's trusted CAs
plugins:
  github:
    webhookReceiver: true      # default false
```

**Signing key.** Like the data key and the persona keys (`GeneratedSecrets`, `crates/df-core/src/secret_stores.rs`), the key needs no configuration: without `signingKey` the control plane reads `k8s://df-webhook-receiver-key/key` (or `<secretStore.generatedPrefix>/df-webhook-receiver-key`) and creates it with create-if-absent when it does not exist, so concurrent replicas end with one key. `signingKey.ref` points to a key the operator manages; that one is only read, never generated. The value is a PKCS#8 PEM P-384 private key. A key that cannot be read or created fails startup naming `webhookReceiver.signingKey` and the reference. (Board member, 2026-12-15: no `ref`/`generate` boilerplate; this replaces the `{ref, generate}` form of decision 9.) Startup validation: `plugins.<name>.webhookReceiver: true` needs `webhookReceiver.address`, an exported `webhooks` interface and a `webhookSecret` (spec `forge-webhooks`). The key names, the in-flight window, the rate limit, the `X-Forwarded-For` rule, the status table, the trait rename and the client location (D10) were confirmed by the board member (2026-12-13).

**Receiver certificate.** The JWT authenticates only the control plane; the receiver is authenticated by its gRPC certificate, and right after the handshake the leader pushes every opted-in secret. So the client always verifies the certificate and the host name of `address`: against `webhookReceiver.tls.ca` (PEM bundle) when set, else against the system's trusted CAs. There is no setting that skips verification. With the receiver chart's cert-manager `issuerRef` on a private CA (for example the Dark Factory CA), the operator sets `tls.ca` to that CA. The client uses tonic's `ClientTlsConfig`, not `df-tls`.

### D3: Wire protocol

New `contract/proto/darkfactory/webhook/v1/webhook.proto`, package `darkfactory.webhook.v1`. The receiver is the gRPC server, the control plane the client (the control plane dials out). The messages are new, so numbers are assigned here:

```proto
service WebhookReceiver {
  // The JWT travels in the `authorization` metadata of this call, once per connection.
  rpc Connect(stream ControlMessage) returns (stream ReceiverMessage);
}

message ControlMessage {
  oneof message {
    Routes routes = 1;   // full replacement of the route list
    Ack ack = 2;
  }
}
message Routes { repeated Route routes = 1; }
message Route {
  string plugin = 1;
  SignatureScheme scheme = 2;
  string secret = 3;     // the value as stored (HMAC key or static credential); memory only on the receiver
}
message SignatureScheme {          // decision 20: a variant, as in the WIT export
  oneof scheme {
    HmacSha256 hmac_sha256 = 1;
    StaticCredential static_credential = 2;
  }
}
message HmacSha256 { string header = 1; string prefix = 2; }
message StaticCredential { string header = 1; CredentialFormat format = 2; }
enum CredentialFormat { CREDENTIAL_FORMAT_UNSPECIFIED = 0; CREDENTIAL_FORMAT_BASIC = 1; CREDENTIAL_FORMAT_RAW = 2; }
message Ack { string event_id = 1; AckOutcome outcome = 2; }
enum AckOutcome { ACK_OUTCOME_UNSPECIFIED = 0; ACK_OUTCOME_APPLIED = 1; ACK_OUTCOME_REJECTED = 2; }

message ReceiverMessage {
  oneof message {
    Event event = 1;
    Status status = 2;   // sent on connect and every 15 s
  }
}
message Event {
  string event_id = 1;   // ULID, the dedup key
  string plugin = 2;
  repeated Header headers = 3;
  bytes body = 4;
  google.protobuf.Timestamp received_at = 5;
  bool verified_by_receiver = 6;  // static-credential route: header removed, check done by the receiver (D13)
}
message Header { string name = 1; string value = 2; }
message Status {
  uint64 spool_events = 1;
  uint64 spool_bytes = 2;
  google.protobuf.Timestamp oldest_event = 3;
  uint64 dropped_total = 4;
  uint64 rejected_total = 5;
  google.protobuf.Duration retention_max_age = 6;  // lets the control plane check D8's retention rule
  uint64 retention_max_bytes = 7;  // size limit of the spool, shown on the status page
}
```

The 1 MiB body limit keeps `Event` under tonic's 4 MiB default message size.

**Signature schemes (verified in the plugins).** What the plugins read today in `handle-webhook` (`plugins/*/src/webhook.rs`) and pass to `webhook-signature.verify`:

| Plugin | Header | Prefix | Encoding | Algorithm |
|---|---|---|---|---|
| `github` | `X-Hub-Signature-256` (the SHA-1 `X-Hub-Signature` is ignored) | `sha256=` | hex | HMAC-SHA256 |
| `forgejo` | `X-Forgejo-Signature` (`X-Gitea-Signature` is not read) | none | hex | HMAC-SHA256 |

Both plugins match the header name case-insensitively, trim surrounding whitespace before the prefix, and treat an empty or non-hex value as missing. The receiver's check does the same, so a delivery the plugin accepts the receiver accepts too. The `hmac-sha256` variant carries no encoding field: hex is the only encoding until a plugin needs another. Forges that sign nothing use the `static-credential` variant (D13).

### D4: JWT

ES384 (P-384), claims `iss` (instance name), `aud` (receiver ID), `iat`, `exp` (5 minutes). The receiver accepts a lifetime up to 10 minutes and a clock skew of 60 seconds. The token authenticates the connection once; a stream that outlives the token stays open (the stream is the session). The receiver holds a list of public keys (config file); rotation: add the new public key, switch the control plane's key, remove the old one. The UI bundle download (D9) gives the operator the public key to paste.

### D5: Spool

One file per event in `<data>/spool/`: `<ULID>.event`, one binary protobuf message defined in `webhook.proto` (D3):

```proto
message SpoolRecord {
  Event event = 1;               // for a static-credential route: without the credential header
  bool unverified = 2;           // spooled while the route had no secret (D6)
  bytes credential_digest = 3;   // unverified static-credential event only: SHA-256 of the normalised credential (D13)
}
```

Protobuf field rules keep old files readable after a receiver upgrade: fields are only added, never renumbered. A write goes to `<ULID>.tmp`, `fsync` the file, `rename`, `fsync` the directory, then the receiver answers `202`. At start the receiver removes `*.tmp`, reads file names (not contents) to build the index of ULIDs and sizes, and enforces retention on a timer and on every write. Defaults: `retention.maxAge` 7 days, `retention.maxBytes` 1 GiB, body limit 1 MiB. When the size limit is reached, unverified events are dropped first (oldest first), then verified ones, so a flood of unsigned requests after a restart cannot push out verified events that wait for delivery. The in-flight window is the first N deliverable files in ULID order. A corrupt file is moved to `<data>/corrupt/` and counted; it never blocks the queue. `<data>/routes.json` holds route names and schemes (no secrets), written by temp and rename. ULIDs are generated by the receiver with a monotonic generator so two events in the same millisecond keep their order.

### D6: Unverified events

A route known from `routes.json` without a secret in memory spools events with the unverified flag. When `Routes` arrive, the receiver verifies each unverified file (rewriting the flag by the same temp and rename), deletes and counts the invalid ones. For a static-credential route the check compares the stored digest (D13), then strips it and sets `verified_by_receiver`. All events of a route that is not in the new list, verified or not, are deleted and counted as rejected: the control plane rejects receiver events of plugins that are not opted in (D1), so delivering them would only cost a round trip. The control plane's own rule stays the final authority.

### D7: Redelivery and backoff

Per event: first send at once, then after 1 s, doubling to a cap of 5 min, reset on an ack. A reconnect resends all unacked events at once, within the window. The control plane's `webhook_deliveries` row makes any resend harmless. The window default 8 (`delivery.inFlight`) keeps ordering mostly intact; D1 does not depend on it.

### D8: Delivery table

Migration adds `webhook_deliveries (receiver_id text, event_id text, outcome text, recorded_at timestamptz, primary key (receiver_id, event_id))`. `outcome` is `applied` or `rejected`. A rejected event is recorded too (in its own short transaction, nothing else is written), so a redelivery does not re-run the plugin; a known ULID is acked with its stored outcome. Queries live in the new `df-db` modules `webhook_deliveries` and `webhook_receiver_status` (checked `query!`, `.sqlx/` regenerated). The leader prunes rows older than `webhookReceiver.retention` hourly.

The rows must live at least as long as the receiver may still resend the event, that is the receiver's `retention.maxAge`. The control plane cannot read the receiver's file, so the receiver reports `retention_max_age` in `Status`; when it is longer than `webhookReceiver.retention`, the leader logs a warning and the admin status page shows it. Both defaults are 7 days.

### D9: Admin UI

An admin page "Webhook receiver" shows connected, last seen (last `Status`), spool events, lag (age of the oldest event), dropped and rejected totals, the retention limits and the routes with their trust level (D13). Every replica, the leader included, reads the values from the database: the leader stores the last `Status` and connection time in a one-row table `webhook_receiver_status` (migration with D8). "Connected" means the row says connected and `last_seen` is less than 45 s old. The page has a "Download config bundle" button: a TOML file with the public key (derived from the signing key), the receiver ID, and the receiver's `retention.maxAge` set to the control plane's `webhookReceiver.retention` (so the bundle never sets up the case D8 warns about); no private key and no secret.

### D10: Receiver crate and dependencies

`crates/df-webhook-receiver` (library plus binary): modules `config` (its own config types: the crate may not depend on `df-core`; architecture rule 7 is amended to say so, as for `factory-agent`), `http` (axum, the webhook port), `spool`, `verify`, `link` (tonic server), `auth` (JWT), `tls` (wires up `df-tls`, which owns certificate files and their reload; ACME stays in this module behind the `acme` feature, since no other crate uses it, and architecture rule 4 names that exception), `metrics`. Allowed dependencies: `df-proto`, `df-tls`, `df-telemetry`; no `df-core`, `df-db` or `df-plugins` (it must stay small and carry no control plane code). The client side (module `webhook_link`: JWT signing, the stream, ack mapping, prune and status persistence) lives in `dark-factory`, next to `ForgeWebhooks` (D1). `dark-factory` already depends on `df-proto`, `df-tls`, `df-orchestrator` and `df-db`, so no crate edge is added, and `df-orchestrator` keeps no gRPC wire types (architecture rule 3).

Dependency choices (task 2.1, each checked with `cargo deny`):

- **JWT (ES384): no library.** `ring` (already in the workspace) signs and verifies the fixed-length P-384 signature that JWS uses, so the receiver parses the three parts itself, as `df-plugins` does for its RS256 App token; the public key PEM is read with `x509-parser`. Rejected: `jsonwebtoken` 12 (its `aws_lc_rs` backend is banned, its `rust_crypto` backend pulls `rsa`, `ed25519-dalek` and `p256`), `p384` plus `ecdsa` (a second crypto stack for one signature).
- **ULID: `ulid` 3.** `uuid` v7 is monotonic within a process as well, but it is not a ULID, which the spec, ADR-0074 and the wire contract name as the event ID; `ulid::Generator` gives monotonic order within one millisecond.
- **Rate limiter:** own token bucket per IP, no crate.
- **ACME: `instant-acme` 0.8** (maintained by the rustls maintainer djc) with its `ring` feature, challenge TLS-ALPN-01, which the webhook port answers itself, so no extra port or path. Rejected: `rustls-acme` 0.16 (depends on `aws-lc-rs`, banned by `deny.toml`, and on `chrono`). ACME is a cargo feature of the receiver (`acme`, default on) so a build without it is possible.
- **Configuration convention:** no binary of the workspace overlays environment variables on a config file yet (the control plane reads one YAML file with `camelCase` keys). The receiver reads TOML with `camelCase` keys; `DF_WEBHOOK_RECEIVER__<SECTION>__<KEY>` names a key in upper snake case (`DF_WEBHOOK_RECEIVER__RATE_LIMIT__PER_MINUTE` is `rateLimit.perMinute`).
- **Metrics:** `df-telemetry` (`otel`), configured by the `OTEL_*` variables like the control plane and the gateway.

### D11: Deployment

- **In-cluster:** `deploy/helm/webhook-receiver`: Deployment (1 replica, `Recreate`), PVC for the spool, Services for both ports, optional `HTTPRoute`, cert-manager `Certificate` for the gRPC port from `grpc.tls.certManager.issuerRef`, a ConfigMap with the public keys. A `NetworkPolicy` is optional (values) and defaults off.
- **Static binary:** musl, runs as an unprivileged user; a systemd unit example in the docs.
- **Compose:** `deploy/compose/webhook-receiver/compose.yaml` with a volume for the spool, ports for both listeners and an example config. The webhook port and the gRPC port are separate; only the webhook port must be public.
- Image: static musl image from Bazel, same pattern as the existing images in `deploy/images`.
- **Version skew.** The receiver and the control plane are upgraded separately. Both the stream messages and the spool records are protobuf with fields only added, so either may be upgraded first; a field the other side does not know is ignored.
- Configuration: one TOML file with `DF_WEBHOOK_RECEIVER__<SECTION>__<KEY>` environment overrides (D10).
- **Setup order.** The receiver link is instance configuration, read at startup like `webhookSecret`. (1) Set `webhookReceiver` (`address`, `id`, `publicUrl`; no key setting needed) and deploy the control plane: one restart; it creates the signing key and keeps dialing with backoff, the status page shows "not connected". (2) Download the config bundle. (3) Deploy the receiver with it; the next dial connects and pushes the routes, no further restart. Opting in another plugin restarts the control plane; key rotation with an operator-managed key (`signingKey.ref`): add the new public key to the receiver and restart it, switch `signingKey.ref` and restart the control plane, then remove the old public key; no link gap. With the generated key the new public key exists only after the control plane created it: delete the key, restart the control plane, download the bundle, add the public key to the receiver and restart it. The link is down in between; events keep spooling, within `retention.maxAge` and `retention.maxBytes` (D5), so the gap must stay shorter than `retention.maxAge`. The operator docs (task 5.2) describe this order. Configuring the link in the admin UI without a restart is a backlog idea (DF-213).
- Rate limit: token bucket per client IP, default 600 requests per minute (`rateLimit.perMinute`). GitHub delivers from a small set of addresses, so the default is generous; the client IP comes from the socket, or from `X-Forwarded-For` only when `trustedProxies` lists the peer (default none).

### D12: Docs and glossary

Published docs (verified with `just docs-build`): new `docs/content/operations/webhook-receiver.md` (what it is, deploy targets, TLS modes, key rotation, restart behavior, retention, sizing), update `docs/content/integrations/forges/webhooks.md` (opt-in, receiver URL, private UI), `docs/content/security/_index.md` (what the receiver exposes, what a compromised receiver can do), `docs/content/observability/telemetry.md` (receiver metrics), `docs/content/operations/upgrades.md` (WIT export, new migration), and a crate reference `crates/df-webhook-receiver/docs/`. Glossary terms **Webhook receiver** and **Spool** are added with this change; `docs/architecture.md` gets the crate as **target** `webhook-receiver`.

### D13: Static credentials (decisions 20–22)

Azure DevOps service hooks sign nothing and send HTTP Basic auth; GitLab sends a fixed token in `X-Gitlab-Token`. The scheme a plugin declares is therefore a variant (WIT and proto):

```wit
variant scheme { // returned by `signature-scheme: func() -> scheme`
    hmac-sha256(hmac-scheme),
    static-credential(static-credential-scheme),
}
record hmac-scheme { header: string, prefix: string }
record static-credential-scheme { header: string, format: credential-format }
enum credential-format { basic, raw }
```

**Credential.** It is the plugin's `webhookSecret` (`ref`, `generate`): the same key, store and startup rules; only its meaning depends on the scheme. `raw`: the value is the token. `basic`: the value is `user:password`; `generate` creates `dark-factory:<64 hex characters>`. The project webhook page shows it to admins like the secret today (for `basic` as user and password).

**The check.** One function, used by the receiver and by the host (they share no crate, so each has its copy with the same tests):

- `raw`: the trimmed header value equals the credential.
- `basic`: the header value is `Basic <base64>` (scheme word case-insensitive); the decoded bytes equal the credential.
- Constant-time comparison (`ring::constant_time` or `subtle`) over equal-length digests, so the length of the credential does not leak.

**Direct path (host, ADR-0015).** Today the plugin calls `webhook-signature.verify` and the host checks the HMAC. For a static-credential plugin the host checks before it calls the plugin: `handle_webhook` in `crates/df-plugins/src/forge.rs` reads the declared header, runs the check, **removes the header** and calls `handle-webhook` with the webhook already marked verified. A failed check answers `Unverified` without a plugin call. The plugin never sees the credential and does not call `verify` (it returns `false`, there is no HMAC key).

**Receiver path (decision 21: strip and trust).** The receiver runs the same check, removes the credential header **before** it writes the spool file, and sets `verified_by_receiver`. The control plane accepts that for an opted-in plugin whose declared scheme is `static-credential` and skips its own check (it has nothing to check). The control plane decides by the declared scheme, never by the flag alone: an event for an `hmac-sha256` plugin with the flag set is rejected, and an event for a static-credential plugin without it is rejected (the receiver must have checked). The receiver signs nothing and forges no signature.

**After a receiver restart (board decision, 2026-12-14).** The receiver keeps only a SHA-256 digest of the normalised presented credential in the unverified spool file (`credential_digest`, D5): the bytes the check compares, that is the trimmed token for `raw` and the decoded `user:password` for `basic`. Never the header or the credential. When the credential returns it compares the digest with the SHA-256 of the credential in constant time, so a delivery that passes the live check also passes after a restart, then removes the digest. A weak `basic` password could be cracked from a stolen disk; a generated credential (256-bit random) cannot, so the operator docs advise `generate: true`. Rejected: answering `503` until the credential returns (forges disable or give up on failing hooks, so events are lost), and keeping the header until verified (breaks decision 21).

**Trust level in the UI.** The admin page "Webhook receiver" lists each route with its trust: "signature checked again by the control plane" (`hmac-sha256`) or "checked by the receiver only" (`static-credential`).

**Tests.** No Azure DevOps or GitLab plugin is part of this change. `plugins/test-probe` declares its scheme from a plugin setting (`probe-signature-scheme`: `hmac`, `static-basic`, `static-raw`, and `empty-header` for the load refusal), so the host tests and the ingest tests run all three variants; the receiver tests use fixtures.

## Risks / Trade-offs

- **Secrets on the public host.** A compromised receiver reads the secrets of opted-in plugins. Mitigation: opt-in, memory only, small code, the control plane re-verifies. Residual: an attacker with the secret can send events the forge would send; the control plane routes them as any signed event.
- **Static credentials trust the receiver.** For a `static-credential` plugin a compromised receiver can inject any payload: the credential binds nothing, and the control plane does not check again. This is no worse than what the receiver already holds (the credential) and is shown per plugin in the admin UI. HMAC plugins keep the end-to-end check.
- **Single receiver, single disk.** Losing the PVC loses unacked events. Accepted; the forge's redelivery covers the gap manually.
- **Replay by a compromised receiver.** `webhook_deliveries` stops duplicates of one ULID, not a replay under a new ULID: a compromised receiver can resend a signed body it saw. A merge completes a task once (`complete_on_merge_tx` is idempotent); a review or comment would queue a second wake-up message. Accepted: the same attacker holds the secret and could sign new events anyway.
- **A transient failure that never heals** (for example a forge lookup of the wake filter that keeps failing) is resent with backoff until `retention.maxAge` drops it and counts it. The dropped counter and the status page make it visible.
- **Reordered events** (redelivery after later events) are possible; the existing ingest handles each event independently.
- **New WIT export is breaking** for out-of-tree plugins. Pre-MVP; the WIT version stays `0.1.0` (draft).
- **ACME issuance** is tested against a fake ACME server in the crate's tests, not against a real CA.
