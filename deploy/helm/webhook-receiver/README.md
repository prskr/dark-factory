# webhook-receiver

Helm chart of the webhook receiver: the public component that takes forge webhooks, checks and spools them, and hands them to the control plane, which dials it over gRPC. What the receiver does and every configuration key: [receiver configuration](../../../crates/df-webhook-receiver/docs/configuration.md). The control plane side is in the [`dark-factory` chart](../dark-factory/README.md#webhook-receiver).

The chart renders one `Deployment` (one replica, strategy `Recreate`), a `PersistentVolumeClaim` for the spool, the `ConfigMap` with `receiver.toml`, the Services `<fullname>-webhook` and `<fullname>-grpc`, and on request an `HTTPRoute`, a cert-manager `Certificate` and a `NetworkPolicy`.

## Install

1. Set up the link on the control plane and download the config bundle ([Forge webhooks](../../../docs/content/integrations/forges/webhooks.md#webhook-receiver)). It holds `auth.id`, `auth.publicKeys` and `retention.maxAge`.
2. Write the values:

   ```yaml
   auth:
     id: df-prod
     publicKeys:
       - |
         -----BEGIN PUBLIC KEY-----
         ...
         -----END PUBLIC KEY-----
   grpc:
     tls:
       certManager:
         issuerRef:
           name: df-dark-factory-ca-issuer
   httpRoute:
     enabled: true
     parentRefs:
       - name: public
         namespace: gateway-system
     hostnames: [hooks.example.org]
   ```

3. Install from a checkout of the repository; set `image.tag` or `image.digest` to a released receiver image:

   ```sh
   helm install df deploy/helm/webhook-receiver -n df-edge --create-namespace -f values.yaml --set image.tag=<version>
   ```

## TLS

The gRPC port speaks TLS only and needs exactly one certificate source; the render fails otherwise.

| Source | Values |
|---|---|
| cert-manager | `grpc.tls.certManager.issuerRef.name`. The certificate names `<fullname>-grpc` and `<fullname>-grpc.<namespace>.svc`, plus `dnsNames`. |
| Own Secret | `grpc.tls.existingSecret` (`tls.crt`, `tls.key`). |
| ACME | `grpc.tls.acme`, together with `webhook.tls.acme` and `acme.domains`. |

The control plane verifies the certificate and the host name of `webhookReceiver.address`. With a private CA it needs `webhookReceiver.tls.ca`.

The webhook port is plain HTTP by default, for a Gateway or proxy that ends TLS; set `trustedProxies` to the proxy's addresses then. With `webhook.tls` the port speaks TLS: the chart's `HTTPRoute` does not configure TLS towards the backend, so expose the Service instead (`webhook.service.type: LoadBalancer`, `port: 443`). ACME needs that too.

## Values

| Key | Default | Effect |
|---|---|---|
| `nameOverride` | `""` | Replaces the chart name in object names and labels. |
| `fullnameOverride` | `""` | Replaces `<fullname>`. |
| `image.repository` | `ghcr.io/prskr/dark-factory/webhook-receiver` | Image repository. |
| `image.tag` | `""` | Empty: the chart's `appVersion`. |
| `image.digest` | `""` | Wins over the tag. |
| `image.pullPolicy` | `IfNotPresent` | Image pull policy. |
| `image.pullSecrets` | `[]` | Image pull Secrets. |
| `auth.id` | `""` | Required. The receiver ID. |
| `auth.publicKeys` | `[]` | Required. PEM ECDSA P-384 public keys of the control plane. |
| `retention.maxAge` | `168h` | Events older than this are dropped. |
| `retention.maxBytes` | `1073741824` | Size of the spool in bytes. |
| `trustedProxies` | `[]` | Proxies (address or CIDR) whose `X-Forwarded-For` is read. |
| `delivery.inFlight` | `8` | Unacked events, at most. |
| `rateLimit.perMinute` | `600` | Requests per minute and client address. |
| `webhook.tls.existingSecret` | `""` | TLS Secret of the webhook port. |
| `webhook.tls.acme` | `false` | ACME certificate for the webhook port. |
| `webhook.service.type` | `ClusterIP` | Type of the webhook Service. |
| `webhook.service.port` | `8080` | Port of the webhook Service. |
| `webhook.service.annotations` | `{}` | Annotations of the webhook Service. |
| `grpc.tls.existingSecret` | `""` | TLS Secret of the gRPC port. |
| `grpc.tls.certManager.issuerRef.name` | `""` | Issuer of the gRPC certificate. |
| `grpc.tls.certManager.issuerRef.kind` | `ClusterIssuer` | `Issuer` or `ClusterIssuer`. |
| `grpc.tls.certManager.issuerRef.group` | `cert-manager.io` | Issuer group. |
| `grpc.tls.certManager.dnsNames` | `[]` | Further names of the certificate. |
| `grpc.tls.certManager.duration` | `2160h` | Certificate lifetime. |
| `grpc.tls.certManager.renewBefore` | `360h` | Renewal window. |
| `grpc.tls.acme` | `false` | ACME certificate for the gRPC port. |
| `grpc.service.type` | `ClusterIP` | Type of the gRPC Service. |
| `grpc.service.port` | `9443` | Port of the gRPC Service. |
| `grpc.service.annotations` | `{}` | Annotations of the gRPC Service. |
| `acme.domains` | `[]` | Host names of the ACME certificate. |
| `acme.directory` | `""` | ACME directory; empty: Let's Encrypt production. |
| `acme.contact` | `""` | E-mail address of the ACME account. |
| `persistence.size` | `2Gi` | Size of the claim. |
| `persistence.storageClass` | `""` | Empty: the default StorageClass. |
| `httpRoute.enabled` | `false` | `HTTPRoute` to the webhook port. |
| `httpRoute.parentRefs` | `[]` | Gateways; required when enabled. |
| `httpRoute.hostnames` | `[]` | Hostnames of the route. |
| `networkPolicy.enabled` | `false` | Ingress `NetworkPolicy`. |
| `networkPolicy.webhookFrom` | `[]` | Peers of the webhook port; empty: every source. |
| `networkPolicy.grpcFrom` | `[]` | Peers of the gRPC port; empty: every source. |
| `networkPolicy.metricsFrom` | `[]` | Peers of the metrics port 9464; empty: nobody. |
| `env` | `[]` | Further environment variables (`RUST_LOG`, `DF_LOG_FORMAT`, `OTEL_*`, `DF_WEBHOOK_RECEIVER__*`). |
| `resources.requests.cpu` | `25m` | CPU request. |
| `resources.requests.memory` | `64Mi` | Memory request. |
| `resources.limits.memory` | `256Mi` | Memory limit. |

The configuration file is read at start; a change of the values replaces the pod. Certificate files are reloaded while it runs.
