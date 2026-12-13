# helm-deployment Specification

## ADDED Requirements

### Requirement: Receiver settings of the control plane chart
The Dark Factory chart SHALL render `webhookReceiver` (`address`, `id`, `publicUrl`, `signingKey.{ref, generate}`, `retention`) and `plugins.<name>.webhookReceiver` into the instance config. Without `webhookReceiver.address` it SHALL render none of them and create nothing for the receiver. The chart SHALL NOT deploy the receiver: that is the separate chart `webhook-receiver`.

#### Scenario: Default values
- **WHEN** the chart renders with default values
- **THEN** the instance config has no `webhookReceiver` section and no receiver object exists

#### Scenario: Receiver enabled
- **WHEN** `webhookReceiver.address` is `https://receiver.example.org:9443` and `signingKey.generate` is true
- **THEN** the instance config carries the address, the receiver ID and the signing key reference, and the control plane may create the Secret

### Requirement: Receiver chart
The chart `webhook-receiver` SHALL deploy one receiver replica (strategy `Recreate`) with a PersistentVolumeClaim for the spool, a Service for the webhook port and one for the gRPC port, and an optional `HTTPRoute` (`httpRoute.enabled`, default false) for the webhook port only. With `grpc.tls.certManager.issuerRef` set, it SHALL create a cert-manager `Certificate` for the gRPC port. The configured public keys, the receiver ID and the retention SHALL come from values.

#### Scenario: Defaults
- **WHEN** the chart renders with the required values
- **THEN** it renders a Deployment with one replica, a PVC, two Services and no `HTTPRoute`

#### Scenario: HTTPRoute
- **WHEN** `httpRoute.enabled` is true
- **THEN** the route targets the webhook Service port and never the gRPC port

#### Scenario: cert-manager
- **WHEN** `grpc.tls.certManager.issuerRef.name` is `dark-factory-ca`
- **THEN** a `Certificate` referencing that issuer exists and the gRPC port serves its Secret

#### Scenario: gRPC without certificate
- **WHEN** no gRPC certificate source is set
- **THEN** the render fails naming `grpc.tls`
