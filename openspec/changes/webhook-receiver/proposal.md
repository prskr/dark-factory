# Proposal

## Why

Cloud forges can only deliver webhooks to a public URL. Today that URL is `POST /webhooks/{plugin}` on the control plane's UI listener, so receiving GitHub webhooks means exposing the whole control plane (UI, login, OAuth callbacks) to the internet. An operator who keeps the UI on a private network (NetBird) cannot receive webhooks from a cloud forge. A failed delivery is also lost (TD-115). Design confirmed by the board member in chat DF-69-CHAT (Kaneo DF-172).

## What Changes

- **New optional component: the webhook receiver** (`crates/df-webhook-receiver`, one static binary). It is the only public component: it takes `POST /webhooks/{plugin}`, verifies the HMAC with secrets the control plane pushes (memory only) and buffers events in a spool directory (one file per ULID, temp + fsync + rename, deleted on ack).
- **The control plane leader dials the receiver** over a separate gRPC port (always TLS), with a bidirectional stream and a short-lived ES384 JWT (`aud` = receiver ID). The receiver holds only public keys. The signing key is configured like the webhook secret: `webhookReceiver.signingKey.{ref, generate}`.
- **Opt-in per plugin:** `plugins.<name>.webhookReceiver: true` (default `false`). Only opted-in plugins get a route and their secret on the receiver. The direct control-plane endpoint stays; both paths call **one** ingest function.
- **New WIT export** `signature-scheme` in the `webhooks` interface: header, prefix, algorithm. **BREAKING** for forge plugins (`plugins/forgejo`, `plugins/github` and the test plugins implement it). The receiver runs no WASM and knows no forge.
- **At-least-once delivery:** the control plane acks after the database commit and records the ULID in the same transaction (new table `webhook_deliveries`, rows expire with `webhookReceiver.retention`). Permanent failure: ack `rejected`. Transient failure: no ack, redelivery with backoff. This fixes TD-115 for receiver-routed forges.
- **Restart:** the receiver keeps its route names (no secrets), buffers events on known routes as unverified and verifies them when the secrets return.
- **TLS:** webhook port plain, files (reloaded) or built-in ACME; gRPC port files, ACME or cert-manager (`issuerRef`).
- **Deployment:** own Helm chart `deploy/helm/webhook-receiver` (optional `HTTPRoute`), a static musl image from Bazel, a Docker Compose example under `deploy/compose/webhook-receiver/`, and a static binary for a DMZ host.
- **Visibility:** Prometheus metrics on the receiver; a status page and a config bundle download (public key, receiver ID, settings; no private key) in the admin UI; the project webhook page shows the receiver URL for opted-in plugins.
- Defaults: events stream in ULID order with an in-flight window of 8, 1 MiB body limit, a per-IP rate limit, retention 7 days / 1 GiB.

## Capabilities

### New Capabilities

- `webhook-receiver`: the receiver's public endpoint, edge verification, spool, retention, control plane link and authentication, TLS modes, metrics and status.

### Modified Capabilities

- `forge-webhooks`: one shared ingest function, opt-in routing, delivery record and ack outcome, receiver URL on the project webhook page.
- `plugin-host`: the `signature-scheme` export of the plugin WIT contract.
- `helm-deployment`: chart values for the receiver link; the separate receiver chart.

## Impact

- **Code (planned):** new `crates/df-webhook-receiver`; new protobuf `contract/proto/darkfactory/webhook/v1`; `contract/wit/integrations/integrations.wit` and `contract/README.md`; `plugins/forgejo`, `plugins/github` and the test plugins (export); `crates/df-core/src/config.rs` (`webhookReceiver`, `PluginConfig::webhook_receiver`); `crates/df-db` (migration and module for `webhook_deliveries`); `crates/df-orchestrator` (ingest, receiver client); `crates/df-web` (shared ingest behind the endpoint, project page, admin pages); `crates/dark-factory` (wiring); `docs/architecture.md` (target row).
- **Helm and deploy:** `deploy/helm/dark-factory` (values, schema, config map), new `deploy/helm/webhook-receiver`, `deploy/compose/webhook-receiver/`, Bazel image target.
- **Dependencies:** an ES384 JWT implementation and an ACME client (design D10, decided at implementation, each checked with `cargo deny`). No SQLite.
- **Docs:** published docs (design D12) and crate references.
- **Domain model:** adds the glossary terms **Webhook receiver** and **Spool**; adds ADR-0073 "Edge webhook receiver".
- **Tech debt:** TD-115 (`crates/dark-factory/src/forge.rs`, `crates/df-web/src/webhooks.rs`) stays: the fix covers only receiver-routed forges, the direct endpoint still answers `500` and loses the event. Task 3.6 updates the entry. TD-107 (`crates/df-db/src/webhooks.rs`) stays: the change adds a table in a new `df-db` module and does not touch `complete_on_merge_tx`.

## Out of Scope

- Alert rules for the receiver's metrics: backlog (proposed at archive).
- Several receivers per instance, or several receivers sharing a spool: rejected (one receiver per instance, ADR-0073).
- Receiver high availability (several replicas): rejected; the spool is local disk and one replica is the design.
- Fixing TD-115 for the direct endpoint: backlog (proposed at archive), reconcile of `in_review` tasks as TD-115 describes.
- Routing OAuth callbacks or any other route through the receiver: rejected (they are browser redirects and work on a private network).
