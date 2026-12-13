# Design

## Context

Decisions confirmed in chat DF-69-CHAT (19 decisions); [ADR-0073](../../../docs/adr/0073-edge-webhook-receiver.md) records the choice and the rejected alternatives. This document covers how it is built.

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
- Alert rules for the receiver's metrics: backlog (proposed at archive).
- Receiver replicas or multiple receivers per instance: rejected.
- Moving OAuth or OIDC callbacks to the receiver: rejected.
- Fixing TD-115 for the direct endpoint: backlog (proposed at archive).
- Hot reload of the receiver's public key list or retention: a restart applies them (rotation is rare).

## Decisions

### D1: One ingest function, both paths

`df-orchestrator` gets one `ingest(plugin, headers, body, origin)` that verifies, parses (plugin `handle-webhook`), filters, routes and applies. The direct endpoint calls it with `origin = Direct`; the receiver link with `origin = Receiver(event_id)`. With a receiver origin the function inserts the ULID into `webhook_deliveries` in the transaction that applies the event and returns an outcome `Applied | Rejected | Transient(error)`. The outcome of the direct path maps to HTTP status as today.

The existing trait `WebhookReceiver` in `df-web` clashes in name with the new component; rename it to `WebhookIngest` when the ingest function moves (task 3.1). Whether application already runs in one transaction (`crates/dark-factory/src/forge.rs`, `crates/df-db/src/webhooks.rs`) is unverified: task 3.1 checks first and, if events are applied over several statements, wraps them in one transaction for both paths.

### D2: Opt-in routing and configuration

```yaml
webhookReceiver:               # absent: no receiver link
  address: https://receiver.example.org:9443   # gRPC endpoint the leader dials
  id: df-prod                  # receiver ID, the JWT audience
  publicUrl: https://hooks.example.org         # shown on the project webhook page
  retention: 168h              # delivery record lifetime, at least the receiver's retention.maxAge
  signingKey:
    ref: k8s://df-webhook-receiver-key/key
    generate: true
plugins:
  github:
    webhookReceiver: true      # default false
```

`signingKey` reuses `WebhookSecretConfig` semantics (`ref`, `generate`, create-if-absent, startup failure naming the key). The value is a PKCS#8 PEM P-384 private key; generation creates one. Startup validation: `plugins.<name>.webhookReceiver: true` needs `webhookReceiver.address`, an exported `webhooks` interface and a `webhookSecret` (spec `forge-webhooks`). Key names (`address`, `id`, `publicUrl`, `retention`) are proposed here; the final names are fixed in task 3.2.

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
  string secret = 3;     // hex string as stored; memory only on the receiver
}
message SignatureScheme {
  string header = 1;
  string prefix = 2;
  Algorithm algorithm = 3;
}
enum Algorithm { ALGORITHM_UNSPECIFIED = 0; ALGORITHM_HMAC_SHA256 = 1; }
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
}
message Header { string name = 1; string value = 2; }
message Status {
  uint64 spool_events = 1;
  uint64 spool_bytes = 2;
  google.protobuf.Timestamp oldest_event = 3;
  uint64 dropped_total = 4;
  uint64 rejected_total = 5;
}
```

The 1 MiB body limit keeps `Event` under tonic's 4 MiB default message size.

### D4: JWT

ES384 (P-384), claims `iss` (instance name), `aud` (receiver ID), `iat`, `exp` (5 minutes). The receiver accepts a lifetime up to 10 minutes and a clock skew of 60 seconds. The token authenticates the connection once; a stream that outlives the token stays open (the stream is the session). The receiver holds a list of public keys (config file); rotation: add the new public key, switch the control plane's key, remove the old one. The UI bundle download (D9) gives the operator the public key to paste.

### D5: Spool

One file per event in `<data>/spool/`: `<ULID>.event` (a protobuf `Event` plus a flag byte for "unverified"). A write goes to `<ULID>.tmp`, `fsync` the file, `rename`, `fsync` the directory, then the receiver answers `202`. At start the receiver removes `*.tmp`, reads file names (not contents) to build the index of ULIDs and sizes, and enforces retention on a timer and on every write. The in-flight window is the first N deliverable files in ULID order. A corrupt file is moved to `<data>/corrupt/` and counted; it never blocks the queue. `<data>/routes.json` holds route names and schemes (no secrets), written by temp and rename. ULIDs are generated by the receiver with a monotonic generator so two events in the same millisecond keep their order.

### D6: Unverified events

A route known from `routes.json` without a secret in memory spools events with the unverified flag. When `Routes` arrive, the receiver verifies each unverified file (rewriting the flag by the same temp and rename), deletes and counts the invalid ones. The control plane's own verification stays the final authority (D1).

### D7: Redelivery and backoff

Per event: first send at once, then after 1 s, doubling to a cap of 5 min, reset on an ack. A reconnect resends all unacked events at once, within the window. The control plane's `webhook_deliveries` row makes any resend harmless. The window default 8 (`delivery.inFlight`) keeps ordering mostly intact; D1 does not depend on it.

### D8: Delivery table

Migration adds `webhook_deliveries (receiver_id text, event_id text, outcome text, applied_at timestamptz, primary key (receiver_id, event_id))`. A rejected event is recorded too, so a replay does not re-run the plugin. Queries live in a new `df-db` module `webhook_deliveries` (checked `query!`, `.sqlx/` regenerated). The leader prunes rows older than `webhookReceiver.retention` hourly.

### D9: Admin UI

An admin page "Webhook receiver" shows connected, last seen (last `Status`), spool events, lag (age of the oldest event), dropped and rejected totals, from the last `Status` held in memory by the leader. Other replicas read it from the database: the leader stores the last `Status` and connection time in a one-row table `webhook_receiver_status` (migration with D8). The page has a "Download config bundle" button: a TOML file with the public key (derived from the signing key), the receiver ID and `retention`, no private key and no secret.

### D10: Receiver crate and dependencies

`crates/df-webhook-receiver` (library plus binary): modules `config`, `http` (axum, the webhook port), `spool`, `verify`, `link` (tonic server), `auth` (JWT), `tls` (files, ACME), `metrics`. Allowed dependencies: `df-proto`, `df-tls`, `df-telemetry`; no `df-core`, `df-db` or `df-plugins` (it must stay small and carry no control plane code). The client side (`webhook_link` module with JWT signing and the stream) lives in `df-orchestrator` next to the ingest function; this adds the edge `df-orchestrator → df-tls`, recorded in `docs/architecture.md`.

New third-party dependencies, each checked against `cargo deny` and maintenance state at implementation (unverified, task 2.1): a JWT library with ES384 (candidate `jsonwebtoken`, or `p384` plus `ecdsa` directly), a ULID generator (candidate `ulid`), a rate limiter (small own token bucket per IP, no crate), and an ACME client (candidate `rustls-acme`, to confirm it supports the TLS-ALPN-01 or HTTP-01 flow this design needs). ACME is a separate cargo feature of the receiver (`acme`, default on in the static binary) so a build without it is possible.

### D11: Deployment

- **In-cluster:** `deploy/helm/webhook-receiver`: Deployment (1 replica, `Recreate`), PVC for the spool, Services for both ports, optional `HTTPRoute`, cert-manager `Certificate` for the gRPC port from `grpc.tls.certManager.issuerRef`, a ConfigMap with the public keys. A `NetworkPolicy` is optional (values) and defaults off.
- **Static binary:** musl, runs as an unprivileged user; a systemd unit example in the docs.
- **Compose:** `deploy/compose/webhook-receiver/compose.yaml` with a volume for the spool, ports for both listeners and an example config. The webhook port and the gRPC port are separate; only the webhook port must be public.
- Image: static musl image from Bazel, same pattern as the existing images in `deploy/images`.
- Configuration: one TOML file with `DF_WEBHOOK_RECEIVER__<SECTION>__<KEY>` environment overrides (convention check against how other binaries read config at task 2.1).
- Rate limit: token bucket per client IP, default 600 requests per minute (`rateLimit.perMinute`). GitHub delivers from a small set of addresses, so the default is generous; the client IP comes from the socket, or from `X-Forwarded-For` only when `trustedProxies` lists the peer (default none).

### D12: Docs and glossary

Published docs (verified with `just docs-build`): new `docs/content/operations/webhook-receiver.md` (what it is, deploy targets, TLS modes, key rotation, restart behavior, retention, sizing), update `docs/content/integrations/forges/webhooks.md` (opt-in, receiver URL, private UI), `docs/content/security/_index.md` (what the receiver exposes, what a compromised receiver can do), `docs/content/observability/telemetry.md` (receiver metrics), `docs/content/operations/upgrades.md` (WIT export, new migration), and a crate reference `crates/df-webhook-receiver/docs/`. Glossary terms **Webhook receiver** and **Spool** are added with this change; `docs/architecture.md` gets the crate as **target** `webhook-receiver`.

## Risks / Trade-offs

- **Secrets at the edge.** A compromised receiver reads the secrets of opted-in plugins. Mitigation: opt-in, memory only, small code, the control plane re-verifies. Residual: an attacker with the secret can send events the forge would send; the control plane routes them as any signed event.
- **Single receiver, single disk.** Losing the PVC loses unacked events. Accepted; the forge's redelivery covers the gap manually.
- **Replay by a compromised receiver** is bounded by `webhook_deliveries` (only within retention) and by the event semantics, which are idempotent (state transitions).
- **Reordered events** (redelivery after later events) are possible; the existing ingest handles each event independently.
- **New WIT export is breaking** for out-of-tree plugins. Pre-MVP; the WIT version stays `0.1.0` (draft).
- **Unverified items:** header names and signature encoding of both forges (task 1.1), the JWT and ACME crates (task 2.1), whether application is already one transaction (task 3.1), the exact final config key names (task 3.2).
