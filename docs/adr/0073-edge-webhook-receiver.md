# ADR-0073: Edge webhook receiver

- **Status:** Proposed (change `webhook-receiver`)
- **Date:** 2026-12-13
- **Related:** ADR-0003, ADR-0012, ADR-0015, ADR-0049

## Context

Cloud forges (GitHub) can only deliver webhooks to a public URL. Today that URL is `POST /webhooks/{plugin}` on the control plane's UI port, so exposing webhooks means exposing the control plane to the internet, together with its UI, login and every other route on that listener. The operator wants the UI and login on a private network (for example NetBird) and only the webhooks public.

Facts that shape the design:

- The control plane runs several replicas with leader election ([ADR-0003](0003-control-plane-stack.md)). The WASM plugin parses the payload; the host checks the HMAC ([ADR-0015](0015-webhook-filtering-and-routing.md)). There is one secret per plugin.
- Processing is synchronous and has no dedup. A database error answers `500` and the event is lost until an operator redelivers it (TD-115).
- A forge retries a failed delivery rarely or never, so a buffer in front of the control plane must not lose events while the control plane is down or restarting.

## Decision

Add an optional, independent component, the **webhook receiver** (`crates/df-webhook-receiver`, one static binary). It is the only public component; the control plane gets no inbound internet exposure.

- **Edge verification, central trust.** The receiver verifies the HMAC with the webhook secrets the control plane pushes (held in memory, never on disk) and spools accepted events. The control plane verifies every event again from the raw body and trusts nothing the receiver says. A compromised receiver can read webhook secrets and withhold or replay events, but it cannot forge more than a forge could send.
- **The control plane dials the receiver.** The leader replica opens a bidirectional gRPC stream to a separate receiver port (always TLS) and authenticates with a short-lived JWT (ES384, about 5 minutes, `aud` = receiver ID). The receiver holds only a list of public keys. The signing key follows the webhook secret pattern (`webhookReceiver.signingKey.{ref, generate}`).
- **Spool directory.** One file per event, named by a ULID, written to a temp file, fsynced and renamed; deleted on ack. Retention is bounded by age and size (default 7 days, 1 GiB); the oldest events are dropped and counted.
- **At-least-once with a dedup table.** The receiver streams events in ULID order with a small in-flight window. The control plane applies the event and records the ULID in a new Postgres table in the same transaction, then acks (`applied`). A permanent failure is acked `rejected`; a transient failure is not acked and the receiver redelivers with backoff. For receiver-routed forges this fixes TD-115.
- **Opt-in per plugin.** `plugins.<name>.webhookReceiver: true` (default off) gives a plugin a route and a secret on the receiver. Other plugins get 404 there and their secret never leaves the control plane. The direct endpoint stays; both paths call one ingest function.
- **No forge knowledge in the receiver.** A new WIT export of the `webhooks` interface declares the signature scheme (header, prefix, algorithm). The receiver runs no WASM.
- **After a restart** the receiver keeps its route list (without secrets), buffers events on known routes as unverified and verifies them when the secrets return.
- **Deployment.** In a cluster (own Helm chart, optional `HTTPRoute`), as a static binary on a DMZ host, and in Docker Compose. TLS on the webhook port: plain behind a proxy, cert and key files (reloaded), or built-in ACME. gRPC port: files, ACME, or cert-manager (`issuerRef`).

## Consequences

- The control plane can sit on a private network. The public attack surface shrinks to one small binary with a 1 MiB body limit, a per-IP rate limit and two routes.
- Webhook secrets of opted-in plugins exist in two places (control plane and receiver memory). The operator chooses per plugin, so a private Forgejo needs no receiver route.
- A second component to deploy, monitor and upgrade. Metrics on the receiver and a status view in the admin UI make a stuck buffer visible; alert rules are left to a follow-up.
- The control plane needs a `webhook_deliveries` table and a periodic prune. Retention of that table must be at least the receiver's age limit.
- A new WIT export breaks existing forge plugins until they implement it. Acceptable pre-MVP.
- The receiver is a single replica with local disk. Its disk is its only state; losing it loses the events not yet acked, which the forge can redeliver.

### Why ADR-0012's SQLite rejection does not apply

[ADR-0012](0012-postgresql-and-blob-store.md) rejected SQLite for the control plane because it runs several replicas that share state. The receiver is a single instance per Dark Factory instance with a local, private buffer that no other process reads. It has no cross-replica state, no queries and no schema. The reason for the rejection does not exist here, and the spool still avoids SQLite for the reasons below.

## Alternatives considered

- **SQLite or redb as the buffer.** Gives atomic multi-key updates the receiver does not need. Costs a dependency (C library or a young embedded store), a file format to migrate, WAL and locking behaviour to reason about, and a corrupt database loses every event instead of one. One file per event with temp, fsync and rename is atomic, inspectable with `ls`, and a damaged file loses one event. The ULID name gives the delivery order.
- **mTLS with a CA bundle between control plane and receiver.** Needs a CA, client certificates on the control plane, rotation on both sides, and a trust bundle on the receiver. A JWT with public keys on the receiver is one key pair, rotates by listing two public keys, and works the same on a DMZ host, in Compose and in a cluster. The gRPC port still uses TLS for confidentiality.
- **A static bearer token.** The receiver would store a secret that lets anyone who reads its config or memory impersonate the control plane. With a JWT the receiver holds only public keys, and a token expires in minutes.
- **Hard-coded forge formats in the receiver.** Every new forge plugin would need a receiver release, and the receiver would duplicate what the plugin knows. The plugin declares header, prefix and algorithm instead.
- **Running WASM at the edge.** Brings the plugin host, its sandbox limits and its attack surface onto the public component, which defeats its purpose. Parsing stays in the control plane.
- **Forward everything unverified (edge holds no secrets).** Anyone could fill the spool with junk. Verification at the edge drops it.
- **Only the receiver verifies.** The control plane would trust a public component. It re-verifies.
- **Receiver pushes to the control plane.** Needs an inbound path into the control plane, the exposure this decision removes.
