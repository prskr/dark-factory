---
title: Webhook receiver configuration
linkTitle: Webhook receiver
weight: 3
---
`df-webhook-receiver` is the webhook receiver, the optional public component of an instance
(ADR-0074): it takes forge webhooks, checks their signature, keeps them on disk and hands them to
the control plane, which dials it over gRPC
([control plane side](../../integrations/forges/webhooks.md#webhook-receiver),
with the config bundle that holds `[auth]` and `[retention]`).

For Kubernetes there is the Helm chart
[`webhook-receiver`](https://github.com/prskr/dark-factory/blob/main/deploy/helm/webhook-receiver/README.md):
one replica with the spool on a volume, a Service per port, the configuration file from the values,
and on request an `HTTPRoute` for the webhook port and a cert-manager certificate for the gRPC port.
It is not published to a registry: install it from a checkout of the repository.

## Configuration

One TOML file, `--config` (variable `DF_WEBHOOK_RECEIVER_CONFIG`, default
`/etc/df-webhook-receiver/receiver.toml`). Unknown keys stop the start, and the error names the
setting.

```toml
[grpc.tls]
certFile = "/etc/df-webhook-receiver/tls/tls.crt"
keyFile = "/etc/df-webhook-receiver/tls/tls.key"

[auth]
id = "df-prod"
publicKeys = ["""
-----BEGIN PUBLIC KEY-----
...
-----END PUBLIC KEY-----
"""]
```

| Key | Required | Default | Effect |
|-----|----------|---------|--------|
| `dataDir` | no | `/var/lib/df-webhook-receiver` | Directory of the spool, the routes and the ACME files. |
| `trustedProxies` | no | `[]` | Addresses or networks (CIDR) of reverse proxies. Only from these is `X-Forwarded-For` read. |
| `webhook.listen` | no | `0.0.0.0:8080` | Address of the webhook port. |
| `webhook.tls` | no | none (plain HTTP) | `certFile` and `keyFile`, or `acme = true`. |
| `grpc.listen` | no | `0.0.0.0:9443` | Address of the gRPC port. |
| `grpc.tls` | yes | none | `certFile` and `keyFile`, or `acme = true`. The port speaks TLS only. |
| `auth.id` | yes | none | ID of this receiver: the audience the control plane's token must name. |
| `auth.publicKeys` | yes | none | PEM ECDSA P-384 public keys of the control plane. A list, so that the key can rotate. |
| `retention.maxAge` | no | `168h` | Events older than this are dropped. |
| `retention.maxBytes` | no | `1073741824` | Size of the spool. When it is full, unverified events are dropped first, then the oldest. |
| `delivery.inFlight` | no | `8` | Events sent and not yet acked, at most. |
| `rateLimit.perMinute` | no | `600` | Requests per minute and client address on the webhook port. |
| `acme.domains` | with ACME | none | Host names of the certificate. |
| `acme.directory` | no | Let's Encrypt production | URL of the ACME directory. |
| `acme.contact` | no | none | E-mail address of the ACME account. |
| `acme.ca` | no | system roots | PEM CA of a private ACME server. |

Every key can be overridden by a variable `DF_WEBHOOK_RECEIVER__<SECTION>__<KEY>` in upper snake
case, for example `DF_WEBHOOK_RECEIVER__RATE_LIMIT__PER_MINUTE=60`. The value is read as TOML, so a
list is written `["a","b"]`; what does not parse is taken as a string.

| Variable | Default | Effect |
|----------|---------|--------|
| `DF_LOG_FORMAT` | `text` | Log output format (`--log-format`). |
| `RUST_LOG` | `info` | Log filter. |
| `OTEL_*` | see [Telemetry](../../observability/telemetry.md) | Metrics and traces; `service.name` is `dark-factory-webhook-receiver`. |

## Certificates

Certificate files are looked at again at most every 10 s; changed material applies to new
connections, material that does not parse is ignored with a warning.

With `acme = true` the receiver orders the certificate itself and answers the TLS-ALPN-01 challenge
on the webhook port, which must therefore use ACME and be reachable from the CA on public port 443.
Account and certificate are stored in `dataDir/acme/`. The certificate is renewed when less than a
third of its lifetime is left, or when it lacks a configured domain. Until the first one is issued,
TLS handshakes fail. A build without the cargo feature `acme` (on by default) refuses `acme = true`.

## Webhook port

`POST /webhooks/{plugin}` is the only endpoint; every answer has an empty body.

| Status | When |
|--------|------|
| `202` | The delivery passed the check and is on disk. |
| `401` | The signature or credential is missing or wrong. |
| `404` | No route for the plugin, or another path. |
| `408` | The body did not arrive within 30 s. |
| `413` | The body is larger than 1 MiB. |
| `429` | The client address is over `rateLimit.perMinute`. |
| `503` | The event could not be written to disk. |

The control plane pushes the routes: per plugin the signature scheme and the secret. Secrets stay in
memory. After a restart the routes without their secrets are still served: deliveries are stored as
unverified and checked when the secrets arrive; those that fail are deleted. Until the first push of
a receiver with an empty data directory, every delivery is answered `404`.

## Control plane link

The gRPC service `darkfactory.webhook.v1.WebhookReceiver` takes one stream; a new one replaces the
old one. The caller sends `authorization: Bearer <JWT>`, signed with ES384, with `aud` equal to
`auth.id`, `iat` and `exp`, a lifetime of at most 10 minutes and 60 s of accepted clock difference.

Events go out oldest first, at most `delivery.inFlight` unacked. An unacked event is sent again
after 1 s, doubling up to 5 minutes, and on a new stream at once. An acked event is deleted. The
receiver reports the state of its spool on connect and every 15 s. On `SIGTERM` it refuses new
streams and connections and gives running requests 20 s.

## Files

| Path in `dataDir` | Content |
|-------------------|---------|
| `spool/<ULID>.event` | One event each. |
| `corrupt/` | Spool files that could not be read. |
| `routes.json` | The routes without their secrets. |
| `acme/` | ACME account, certificate and key, readable by the receiver's user only. |

## Metrics

| Instrument | Type | Unit | Attributes | Counts |
|------------|------|------|------------|--------|
| `df.webhook_receiver.events.accepted` | counter | | | Deliveries spooled. |
| `df.webhook_receiver.events.rejected` | counter | | `reason` | Requests refused (`unknown_route`, `too_large`, `unauthorized`, `rate_limited`, `spool_failed`) and spooled events deleted as rejected (`control_plane`, `unverified_invalid`, `route_removed`). |
| `df.webhook_receiver.events.dropped` | counter | | `limit` (`maxAge`, `maxBytes`, `corrupt`) | Spooled events given up. |
| `df.webhook_receiver.spool.events` | gauge | | | Events waiting. |
| `df.webhook_receiver.spool.size` | gauge | By | | Size of the spool. |
| `df.webhook_receiver.spool.oldest_age` | gauge | s | | Age of the oldest event, `0` when empty. |
| `df.webhook_receiver.connected` | gauge | | | `1` while a control plane holds the stream. |
