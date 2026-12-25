---
title: Webhook receiver
weight: 8
---

The webhook receiver is an optional component that takes forge webhooks in place of the control
plane, so that a cloud forge such as GitHub can deliver them while the control plane stays on a
private network. It is the only part that needs to be public: the control plane dials it, never the
other way round. The decision:
[ADR-0074](https://github.com/prskr/dark-factory/blob/main/docs/adr/0074-edge-webhook-receiver.md).

```mermaid
flowchart LR
    forge[Forge] -- "POST /webhooks/{plugin} (public)" --> receiver[Webhook receiver]
    receiver --> spool[(Spool)]
    cp[Control plane leader] -- "dials: gRPC over TLS, JWT" --> receiver
```

The receiver checks each delivery's signature, writes it to its **spool** (one file per event) and
answers `202`. The control plane applies the event and acks it, and only then the receiver deletes
it. An event that waits while the control plane is down is delivered later. The receiver runs no
plugin and knows no forge.

Only plugins that opt in use it (`plugins.<name>.webhookReceiver: true`). The endpoint
`/webhooks/<plugin>` of the control plane stays available for every plugin, so a forge on your
private network needs no receiver. Settings of the control plane, the web UI's status page and the
config bundle: [Forge webhooks](../integrations/forges/webhooks.md#webhook-receiver). Every key of
the receiver: [configuration reference](../reference/webhook-receiver/configuration.md).

Only the replica that leads dials, so a control plane without leader election (the development
backends) never connects to a receiver.

## Deploy targets

One receiver serves one instance. It runs as a single process with a local spool; run no replicas.

| Target | How |
| --- | --- |
| In the cluster | The Helm chart [`webhook-receiver`](https://github.com/prskr/dark-factory/blob/main/deploy/helm/webhook-receiver/README.md): one replica, a volume for the spool, a Service per port, on request an `HTTPRoute` for the webhook port and a cert-manager certificate for the gRPC port. Releases publish the image, not this chart: install it from a checkout of the repository. |
| Docker Compose or Podman Compose | [`deploy/compose/webhook-receiver`](https://github.com/prskr/dark-factory/tree/main/deploy/compose/webhook-receiver), with the image `ghcr.io/prskr/dark-factory/webhook-receiver:<version>`. |
| A host without containers | The image holds one static binary, `/df-webhook-receiver`. Releases publish no archive of it: copy it out of the image, or build `//crates/df-webhook-receiver` with Bazel. |

For a host without containers:

```sh
id=$(podman create ghcr.io/prskr/dark-factory/webhook-receiver:<version>)
podman cp "$id":/df-webhook-receiver /usr/local/bin/ && podman rm "$id"
```

```ini
# /etc/systemd/system/df-webhook-receiver.service
[Unit]
Description=Dark Factory webhook receiver
Wants=network-online.target
After=network-online.target

[Service]
ExecStart=/usr/local/bin/df-webhook-receiver --config /etc/df-webhook-receiver/receiver.toml
DynamicUser=yes
# /var/lib/df-webhook-receiver, the default `dataDir`
StateDirectory=df-webhook-receiver
# Hands the gRPC key to the service user; set `grpc.tls.keyFile` to
# /run/credentials/df-webhook-receiver.service/grpc.key
LoadCredential=grpc.key:/etc/df-webhook-receiver/grpc.key
Restart=on-failure
NoNewPrivileges=yes
ProtectSystem=strict

[Install]
WantedBy=multi-user.target
```

A credential is copied when the service starts: after a certificate renewal restart the service, or
give the service user read access to the key file instead, which the receiver then reloads.

## Set up the link

The link is instance configuration and read at startup, in this order:

1. Set `webhookReceiver` (`address`, `id`, `publicUrl`) and the opted-in plugins, and deploy the
   control plane. It restarts, creates its signing key and dials with growing delay; **Settings →
   Webhook receiver** shows "Not connected".
2. Download the config bundle on that page. It holds the receiver ID, the public key and the
   retention, and no private key or secret.
3. Deploy the receiver with the bundle and a certificate for the gRPC port. The next dial connects
   and pushes the routes; the control plane needs no further restart.
4. Point the forge's webhook at `<publicUrl>/webhooks/<plugin>`, shown in the project's settings,
   group **Incoming webhook**.

| Change | Restart |
| --- | --- |
| Opt a plugin in or out, another webhook secret, another `address` | Control plane |
| Public keys, retention or another setting of the receiver | Receiver |
| A renewed certificate file | None |

## TLS

The **gRPC port** always speaks TLS. The control plane checks the certificate and the host name of
`webhookReceiver.address`, against the system's CAs or against `webhookReceiver.tls.ca`. No setting
skips the check, because the webhook secrets travel over this connection.

| Certificate of the gRPC port | Settings |
| --- | --- |
| Files | `grpc.tls.certFile` and `keyFile` (chart: `grpc.tls.existingSecret`) |
| cert-manager (chart only) | `grpc.tls.certManager.issuerRef` |
| Built-in ACME | `grpc.tls.acme`, see below |

A **private CA**: `webhookReceiver.tls.ca` is the path of a PEM file in the control plane
container. The `dark-factory` chart mounts only the CA of its own issuer, at
`/etc/dark-factory/tls/ca.crt`, and has no value to mount another file. With that chart, use either
a certificate of a public CA (leave `tls.ca` empty) or one of the chart's issuer: the ClusterIssuer
`<release namespace>-<fullname>-ca-issuer`, named in `grpc.tls.certManager.issuerRef.name` when the
receiver runs in the same cluster.

The **webhook port** has three modes. Forges such as GitHub need HTTPS from one of them.

| Mode | Settings |
| --- | --- |
| Plain HTTP (default), behind a proxy or Gateway that ends TLS | none |
| Certificate files, reloaded when they change | `webhook.tls.certFile` and `keyFile` |
| Built-in ACME (TLS-ALPN-01) | `webhook.tls.acme`, `acme.domains` |

With ACME the CA connects to each name in `acme.domains` on public port 443 and must reach the
webhook port there, also for the name of the gRPC port. With the chart, expose the webhook Service
directly for this (`webhook.service.type: LoadBalancer`, `port: 443`), not through its `HTTPRoute`.

### Behind a proxy or Gateway

The receiver limits requests per client address (`rateLimit.perMinute`, default 600). Behind a
proxy every client has the proxy's address, so list the proxy in `trustedProxies` (addresses or
CIDR networks, in the cluster the Gateway's pods). Only from those addresses is `X-Forwarded-For`
read. List nothing that a client can connect from: it could then choose its own address.

## Signing key

The control plane signs in with an ES384 JWT; the receiver holds only public keys, a list so that a
key can rotate. Without `webhookReceiver.signingKey` the control plane creates the key in its
default secret store (`df-webhook-receiver-key`) on first start and never changes it.

**Rotate an operator-managed key** (`webhookReceiver.signingKey.ref`), without a gap:

1. Create the new P-384 key and derive its public key:

   ```sh
   openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-384 -out key.pem
   openssl pkey -in key.pem -pubout
   ```

2. Add the public key to the receiver's `auth.publicKeys`, next to the old one, and restart it.
3. Point `signingKey.ref` at the new key and restart the control plane.
4. Remove the old public key from the receiver and restart it.

**Rotate the generated key.** Its public key exists only once the control plane created it, so the
link is down in between:

1. Delete the key (by default the Secret `df-webhook-receiver-key` in the instance namespace) and
   restart the control plane.
2. Download the config bundle.
3. Replace the public key in the receiver's configuration and restart it.

Events keep arriving and wait in the spool meanwhile. Finish within `retention.maxAge`, and watch
`retention.maxBytes`, or events are dropped.

## Webhook secrets

The control plane pushes the webhook secret of every opted-in plugin over the link. The receiver
keeps secrets in memory only.

For a plugin with a static credential (a forge that signs nothing, see
[how a plugin authenticates deliveries](../integrations/forges/webhooks.md#how-a-plugin-authenticates-deliveries))
let the control plane generate the secret instead of choosing one. After a restart the receiver
stores a SHA-256 digest of the presented credential until it gets the credential back, and the
digest of a chosen password can be guessed from a stolen disk. A generated credential has 256
random bits.

## Restarts and outages

| Situation | What happens |
| --- | --- |
| Control plane down or restarting | The receiver keeps answering `202`; events wait in the spool. |
| Receiver restarts | It keeps the spool and the route names, not the secrets. Until the control plane connects, deliveries for known routes are stored unverified, checked when the secrets arrive and deleted if invalid. |
| Receiver with an empty data directory | Every delivery gets `404` until the control plane's first push. |
| Spool cannot be written | `503`; the forge records a failed delivery. |
| Ack lost | The event is sent again; the control plane applies it once. |

A forge does not retry a failed delivery on its own:
[redeliver it](../integrations/forges/webhooks.md#redeliver-a-failed-delivery).

## Retention and sizing

The receiver drops events older than `retention.maxAge` (default 7 days) and, when the spool passes
`retention.maxBytes` (default 1 GiB), unverified events first, then the oldest. Dropped events are
counted and logged, and are lost. A body is at most 1 MiB.

Keep `webhookReceiver.retention` of the control plane at least as long as `retention.maxAge`: it is
how long the control plane remembers an applied event. The status page and the control plane log
warn otherwise. The page's row **Retention** shows both limits of the receiver and how long the
control plane keeps delivery records.

Give the volume more room than `retention.maxBytes` (the chart's default is 2 GiB for 1 GiB). The
spool is the receiver's only state: losing the volume loses the events not yet acked.

## Upgrade

The receiver and the control plane are upgraded separately, and either may go first: the fields of
their protocol and of the spool files are only added, and an unknown field is ignored. Keep the
spool volume. Release steps: [Upgrades](upgrades.md#webhook-receiver-and-signature-schemes).

## Monitor

Scrape `GET /metrics` on port 9464 ([metrics](../reference/webhook-receiver/configuration.md#metrics)).
A growing `df.webhook_receiver.spool.oldest_age`, `df.webhook_receiver.connected` at `0` or a
rising `df.webhook_receiver.events.dropped` need attention. Dark Factory ships no alert rules.
