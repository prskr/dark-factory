# ADR-0074: Edge webhook receiver

- **Status:** Accepted (change `webhook-receiver`)
- **Date:** 2026-12-13
- **Related:** [ADR-0003](0003-control-plane-stack.md), [ADR-0012](0012-postgresql-and-blob-store.md), [ADR-0015](0015-webhook-filtering-and-routing.md), [ADR-0049](0049-lifecycle-events-outbox-and-ed25519-signatures.md)

## Context

Cloud forges (GitHub) can only deliver webhooks to a public URL. Today that URL is `POST /webhooks/{plugin}` on the control plane's UI port, so exposing webhooks means exposing the control plane to the internet, together with its UI, login and every other route on that listener. The operator wants the UI and login on a private network (for example NetBird) and only the webhooks public.

Facts that shape the design:

- The control plane runs several replicas with leader election ([ADR-0003](0003-control-plane-stack.md)). The WASM plugin parses the payload; the host checks the HMAC ([ADR-0015](0015-webhook-filtering-and-routing.md)). There is one secret per plugin.
- Processing is synchronous and has no dedup. A database error answers `500` and the event is lost until an operator redelivers it (TD-115).
- A forge retries a failed delivery rarely or never, so whatever stores events in front of the control plane must not lose them while the control plane is down or restarting.

## Decision

Add an optional, independent component, the **webhook receiver** (`crates/df-webhook-receiver`, one static binary). It is the only public component; the control plane gets no inbound internet exposure.

- **Verification at the receiver, trust in the control plane.** The receiver verifies the HMAC with the webhook secrets the control plane pushes (held in memory, never on disk) and spools accepted events. For HMAC plugins the control plane verifies every event again from the raw body and trusts nothing the receiver says. A compromised receiver can read webhook secrets and withhold or replay events, but it cannot forge more than a forge could send. Static credentials are the exception (below).
- **The control plane dials the receiver.** The leader replica opens a bidirectional gRPC stream to a separate receiver port and authenticates with a short-lived JWT (ES384, `aud` = receiver ID). The port always uses TLS, and the control plane always verifies the receiver's certificate, because that check is what authenticates the receiver before it gets the secrets. The receiver holds only a list of public keys. The signing key needs no configuration: like the data key and the persona keys it is generated in the default secret store on first start; `webhookReceiver.signingKey.ref` only points to an existing key an operator manages.
- **Spool directory.** One file per event, named by a ULID, written atomically, deleted on ack. Retention is bounded by age and size; the oldest events are dropped and counted.
- **At-least-once with a dedup table.** The receiver streams events in ULID order. The control plane applies the event and records the ULID in a new Postgres table in the same transaction, then acks (`applied`). All writes of one delivery commit in one transaction, on both paths. A permanent failure is acked `rejected`; a transient failure is not acked and the receiver delivers again with backoff. For receiver-routed forges this fixes TD-115.
- **Opt-in per plugin.** `plugins.<name>.webhookReceiver: true` (default off) gives a plugin a route and a secret on the receiver. Other plugins get 404 there and their secret never leaves the control plane. The direct endpoint stays; both paths call one ingest function.
- **No forge knowledge in the receiver.** A new WIT export of the `webhooks` interface declares the signature scheme as a variant: `hmac-sha256 { header, prefix }` (GitHub, Forgejo) or `static-credential { header, format: basic | raw }` for forges that sign nothing (Azure DevOps service hooks send Basic auth, GitLab a fixed `X-Gitlab-Token`). The credential is the plugin's webhook secret (`ref`, `generate`). The receiver runs no WASM.
- **Strip and trust for static credentials.** The receiver compares the credential in constant time, removes the header before it writes the spool file, and marks the event `verified-by-receiver`. For these plugins only, and only when they are opted in, the control plane accepts the receiver's check; it decides by the declared scheme and the opt-in, not by the mark. Receiver events of a plugin that is not opted in are always rejected. The admin UI shows the weaker trust per plugin. The receiver never signs anything. After a restart, before the credential is back, an event on a static route keeps only a SHA-256 digest of the normalised credential it carried, never the header or the credential. The direct endpoint gets the same check in the plugin host ([ADR-0015](0015-webhook-filtering-and-routing.md)): before `handle-webhook`, in constant time, with the header removed, so one plugin works on both paths.
- **After a restart** the receiver keeps its route list (without secrets), spools events on known routes as unverified and verifies them when the secrets return.
- **Deployment.** In a cluster (own Helm chart, optional `HTTPRoute`), as a static binary on a DMZ host, and in Docker Compose. TLS on the webhook port: plain behind a proxy, cert and key files (reloaded), or built-in ACME. gRPC port: files, ACME, or cert-manager (`issuerRef`).

## Consequences

- The control plane can sit on a private network. The public attack surface shrinks to one small binary with a body limit, a per-IP rate limit and two routes.
- Webhook secrets of opted-in plugins exist in two places (control plane and receiver memory). The operator chooses per plugin, so a private Forgejo needs no receiver route.
- A second component to deploy, monitor and upgrade. Metrics on the receiver and a status view in the admin UI make a stuck spool visible; Dark Factory ships no alert rules for them.
- The control plane needs a `webhook_deliveries` table and a periodic prune. Retention of that table must be at least the receiver's age limit.
- Webhook application changes from one transaction per woken task to one per delivery, for the direct path too.
- For a static-credential plugin a compromised receiver can inject any payload, and the control plane cannot tell. HMAC plugins keep the end-to-end check. The admin UI shows which plugin has which trust.
- A new WIT export breaks existing forge plugins until they implement it. Acceptable pre-MVP.
- The receiver is a single replica with local disk. Its disk is its only state; losing it loses the events not yet acked, which the forge can redeliver.

### Why ADR-0012's SQLite rejection does not apply

[ADR-0012](0012-postgresql-and-blob-store.md) rejected SQLite for the control plane because it runs several replicas that share state. The receiver is a single instance per Dark Factory instance with a local, private spool that no other process reads. It has no cross-replica state, no queries and no schema. The reason for the rejection does not exist here, and the spool still avoids SQLite for the reasons below.

## Alternatives considered

- **SQLite or redb for the spool.** Gives atomic multi-key updates the receiver does not need. Costs a dependency (C library or a young embedded store), a file format to migrate, WAL and locking behaviour to reason about, and a corrupt database loses every event instead of one. One file per event with temp, fsync and rename is atomic, inspectable with `ls`, and a damaged file loses one event. The ULID name gives the delivery order.
- **mTLS with a CA bundle between control plane and receiver.** Needs a CA, client certificates on the control plane, rotation on both sides, and a trust bundle on the receiver. A JWT with public keys on the receiver is one key pair, rotates by listing two public keys, and works the same on a DMZ host, in Compose and in a cluster. The gRPC port still uses TLS, verified by the control plane.
- **A static bearer token.** The receiver would store a secret that lets anyone who reads its config or memory impersonate the control plane. With a JWT the receiver holds only public keys, and a token expires in minutes.
- **Hard-coded forge formats in the receiver.** Every new forge plugin would need a receiver release, and the receiver would duplicate what the plugin knows. The plugin declares its scheme instead.
- **Static credentials: a forged signature.** The receiver would HMAC-sign the payload with a key the control plane knows, so the control plane could "verify again". It proves only that the receiver sent the event, which the authenticated stream already proves, and it makes the receiver a signer of payloads it did not get signed. Rejected: the receiver signs nothing.
- **Static credentials: keep the header for a second check.** The control plane would compare the credential again. A static credential does not bind the payload, so the second check adds nothing against a compromised receiver (which sees the credential anyway), and it puts the credential on the receiver's disk in every spool file. Rejected: the receiver strips it.
- **Running WASM in the receiver.** Brings the plugin host, its sandbox limits and its attack surface onto the public component, which defeats its purpose. Parsing stays in the control plane.
- **Forward everything unverified (receiver holds no secrets).** Anyone could fill the spool with junk. Verification at the receiver drops it.
- **Only the receiver verifies HMAC plugins.** The control plane would trust a public component where it does not have to. It re-verifies.
- **Receiver pushes to the control plane.** Needs an inbound path into the control plane, the exposure this decision removes.
