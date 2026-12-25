# df-webhook-receiver

The webhook receiver (ADR-0074): the only public component of an instance. It takes forge webhooks
on `POST /webhooks/{plugin}`, checks and spools them, and hands them to the control plane, which
dials in over `darkfactory.webhook.v1`
([`contract/proto/darkfactory/webhook/v1/webhook.proto`](../../contract/proto/darkfactory/webhook/v1/webhook.proto)).

Configuration, ports, files and metrics: [`docs/configuration.md`](docs/configuration.md).

| Module | Owns |
|--------|------|
| `intake`, `routes`, `verify` | The routes and the check of a delivery. |
| `http`, `ratelimit` | The webhook port. |
| `spool` | The events on disk and their retention. |
| `link`, `auth` | The control plane's stream and its token. |
| `tls` | Certificate files (`df-tls`) and ACME (feature `acme`). |
| `server`, `config`, `metrics` | Start and stop, settings, instruments. |

```sh
cargo nextest run -p df-webhook-receiver
```
