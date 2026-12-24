# Webhook receiver with Compose

The [webhook receiver](../../../docs/content/operations/webhook-receiver.md) on a host the forge can reach, without Kubernetes. Works with `docker compose` and `podman compose`.

1. Set `webhookReceiver` on the control plane, deploy it and download the config bundle ([setup order](../../../docs/content/operations/webhook-receiver.md#set-up-the-link)).
2. Put the `[auth]` and `[retention]` sections of the bundle into `receiver.toml`, in place of the example ones. The receiver does not start with the example key.
3. Put the certificate and key of the gRPC port into `tls/` as `grpc.crt` and `grpc.key`. The receiver runs as user 65532, which must be able to read them:

   ```sh
   mkdir -p tls && cp fullchain.pem tls/grpc.crt && cp privkey.pem tls/grpc.key
   sudo chown 65532 tls/grpc.key && sudo chmod 400 tls/grpc.key
   ```

   The control plane checks the certificate. A control plane from the Helm chart trusts public CAs, or the CA of the chart's own issuer ([TLS](../../../docs/content/operations/webhook-receiver.md#tls)).
4. Start it:

   ```sh
   DF_VERSION=<release> docker compose up -d
   ```

Forges such as GitHub need HTTPS on the webhook port: put a reverse proxy in front of port 8080 (and set `trustedProxies`), or configure `[webhook.tls]`. Only that port must be public; limit 9443 to the control plane where you can.

The spool lives in the volume `data`. Removing it loses the events not yet delivered.
