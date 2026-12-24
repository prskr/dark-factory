# Proposal

## Why

Cloud forges can only deliver webhooks to a public URL. Today that URL is `POST /webhooks/{plugin}` on the control plane's UI listener, so receiving GitHub webhooks means exposing the whole control plane (UI, login, OAuth callbacks) to the internet. An operator who keeps the UI on a private network (NetBird) cannot receive webhooks from a cloud forge. A failed delivery is also lost (TD-115). Design confirmed by the board member in chat DF-69-CHAT (Kaneo DF-172).

## What Changes

- **New optional component: the webhook receiver** (`crates/df-webhook-receiver`, one static binary). It is the only public component: it takes `POST /webhooks/{plugin}`, verifies the HMAC with secrets the control plane pushes (memory only) and spools events in a spool directory (one file per ULID, temp + fsync + rename, deleted on ack).
- **The control plane leader dials the receiver** over a separate gRPC port (always TLS), with a bidirectional stream and a short-lived ES384 JWT (`aud` = receiver ID). The receiver holds only public keys. The signing key is generated in the default secret store on first start (like the data key), with no configuration; `webhookReceiver.signingKey.ref` is only for an operator-managed key.
- **Opt-in per plugin:** `plugins.<name>.webhookReceiver: true` (default `false`). Only opted-in plugins get a route and their secret on the receiver. The direct control-plane endpoint stays; both paths call **one** ingest function.
- **New WIT export** `signature-scheme` in the `webhooks` interface, a variant: `hmac-sha256 { header, prefix }` or `static-credential { header, format: basic | raw }`. **BREAKING** for forge plugins (`plugins/forgejo`, `plugins/github` and the test plugins implement it). The receiver runs no WASM and knows no forge.
- **Static credentials (forges that sign nothing, such as Azure DevOps and GitLab):** specified and implemented in this change, on both paths. The plugin host checks the credential before `handle-webhook` (constant time, header removed). The receiver checks it, strips the header before spooling and marks the event `verified-by-receiver`; the control plane trusts that mark only for static-credential plugins, and the admin UI shows the trust level. No Azure DevOps or GitLab plugin is part of this change; `plugins/test-probe` covers the scheme.
- **At-least-once delivery:** the control plane acks after the database commit and records the ULID in the same transaction (new table `webhook_deliveries`, rows expire with `webhookReceiver.retention`). Permanent failure: ack `rejected`. Transient failure: no ack, redelivery with backoff. This fixes TD-115 for receiver-routed forges.
- **Restart:** the receiver keeps its route names (no secrets), spools events on known routes as unverified and verifies them when the secrets return.
- **TLS:** webhook port plain, files (reloaded) or built-in ACME; gRPC port files, ACME or cert-manager (`issuerRef`).
- **Deployment:** own Helm chart `deploy/helm/webhook-receiver` (optional `HTTPRoute`), a static musl image from Bazel, a Docker Compose example under `deploy/compose/webhook-receiver/`, and a static binary for a DMZ host.
- **Visibility:** Prometheus metrics on the receiver; a status page and a config bundle download (public key, receiver ID, settings; no private key) in the admin UI; the project webhook page shows the receiver URL for opted-in plugins.
- Defaults: events stream in ULID order with an in-flight window of 8, 1 MiB body limit, a per-IP rate limit, retention 7 days / 1 GiB.

## Capabilities

### New Capabilities

- `webhook-receiver`: the receiver's public endpoint, edge verification, spool, retention, control plane link and authentication, TLS modes, metrics and status.

### Modified Capabilities

- `forge-webhooks`: one shared ingest function, opt-in routing, delivery record and ack outcome, receiver URL on the project webhook page.
- `plugin-host`: the `signature-scheme` export of the plugin WIT contract; the static credential check by the host.
- `helm-deployment`: chart values for the receiver link; the separate receiver chart.

## Impact

- **Code (planned):** new `crates/df-webhook-receiver`; new protobuf `contract/proto/darkfactory/webhook/v1`; `contract/wit/integrations/integrations.wit` and `contract/README.md`; `plugins/forgejo`, `plugins/github` and the test plugins (export); `crates/df-core/src/config.rs` (`webhookReceiver`, `PluginConfig::webhook_receiver`); `crates/df-db` (migration and module for `webhook_deliveries`); `crates/df-orchestrator` (one transaction per delivery in `WebhookApplier`); `crates/df-web` (trait `WebhookIngest`, project page, admin pages); `crates/dark-factory` (`ForgeWebhooks` with origin and outcome, receiver client `webhook_link`, wiring); `docs/architecture.md` (target row).
- **Helm and deploy:** `deploy/helm/dark-factory` (values, schema, config map), new `deploy/helm/webhook-receiver`, `deploy/compose/webhook-receiver/`, Bazel image target.
- **Dependencies:** an ES384 JWT implementation and an ACME client (design D10, decided at implementation, each checked with `cargo deny`). No SQLite.
- **Docs:** published docs (design D12) and crate references.
- **Domain model:** adds the glossary terms **Webhook receiver** and **Spool**; adds ADR-0074 "Edge webhook receiver".
- **Tech debt:** TD-115 (`crates/dark-factory/src/forge.rs`, `crates/df-web/src/webhooks.rs`) stays: the fix covers only receiver-routed forges, the direct endpoint still answers `500` and loses the event. Task 3.6 updates the entry. TD-107 (`complete_on_merge_tx` outside `tasks.rs`) was deleted by `read-only-subtasks`, which moved the function; this change touches neither. Fixed and deleted by this change, because it touches their code: TD-106, TD-112 and TD-130 (shared webhook and cursor code of the forge plugins, task 1.8), TD-127 (`extraHosts` of the GitHub plugin, task 1.9), TD-10 (streams opened during shutdown, task 2.8), TD-20 (CA issuer of the control plane chart, task 4.4).

## Out of Scope

- Alert rules for the receiver's metrics: no backlog task (rejected by the board member, 2026-12-14); the metrics and the status page are the visibility.
- Several receivers per instance, or several receivers sharing a spool: rejected (one receiver per instance, ADR-0074).
- Receiver high availability (several replicas): rejected; the spool is local disk and one replica is the design.
- TD-49, TD-76, TD-89, TD-92, TD-97, TD-98, TD-120, TD-122, TD-128, TD-131, TD-132, TD-134, TD-138, TD-139, TD-142, TD-145, TD-146, TD-147, TD-148, TD-150, TD-151, TD-152, TD-154, TD-155: not touched; they match only through a directory this change names (`crates/df-db/`, `crates/df-web/`, `crates/df-plugins/`, `crates/df-orchestrator/`, `deploy/e2e/`).
- Fixing TD-115 for the direct endpoint: stays tracked as tech debt in `docs/tech-debt/TD-115.md` (its fix: reconcile of `in_review` tasks), no backlog task.
- Azure DevOps and GitLab forge plugins: not part of this change; the `static-credential` scheme is ready for them.
- Configuring the receiver link in the admin UI without a control plane restart: backlog DF-213 (`idea`).
- Routing OAuth callbacks or any other route through the receiver: rejected (they are browser redirects and work on a private network).
