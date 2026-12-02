# OpenBao plugin

WASI component implementing `darkfactory:secret-store/store@0.1.0` (`contract/wit/secret-store`) for
[OpenBao](https://openbao.org) KV version 2, run by `df-plugins`. Operator guide:
`docs/content/operations/secret-stores.md`; contract: `crates/df-plugins/docs/secret-store-plugins.md`.

```bash
cargo build -p openbao-plugin --target wasm32-wasip2 --release   # target/wasm32-wasip2/release/openbao_plugin.wasm
```

Image: `ghcr.io/prskr/dark-factory/plugin-openbao` (one file `/plugin.wasm`).

## References

`<scheme>://<mount>/<path>[#<field>]`: the first path segment is the KV version 2 mount, the rest is
the secret's path, `#<field>` the field of the secret (default `value`).

| Reference | Secret | Field |
| --- | --- | --- |
| `bao://secret/forge/github#token` | `forge/github` in mount `secret` | `token` |
| `bao://secret/df/webhook-forgejo` | `df/webhook-forgejo` in mount `secret` | `value` |
| `bao://secret` | invalid: no path (answered `invalid-reference`, no request) | |

## Settings

| Setting | Meaning |
| --- | --- |
| `base-url` | Required, set in `secretStore.plugins.<name>.settings`. |
| `auth-method` | Required: `token` or `kubernetes`. Anything else fails the call as `config`, naming `auth-method`, without a request. |
| `token` | For `token`: the token. |
| `role`, `jwt` | For `kubernetes`: the role and the service account token. A missing one fails as `config` naming it. |
| `kubernetes-mount` | Mount of the Kubernetes auth method, default `kubernetes`. |
| `namespace` | Optional, sent as `X-Vault-Namespace`. |

Put `token` and `jwt` in files (`settingsDir`, `settingFiles`), not in `settings`: they would sit in
the ConfigMap. The plugin logs in on every call.

## OpenBao setup

A policy for the mount `secret` (the plugin reads and writes data and destroys versions; it never
removes metadata):

```hcl
path "secret/data/*"    { capabilities = ["create", "read", "update"] }
path "secret/destroy/*" { capabilities = ["update"] }
```

Narrow `*` to a prefix such as `secret/data/dark-factory/*` for a dedicated area. Kubernetes login,
with batch tokens so that logins leave no stored tokens:

```bash
bao auth enable kubernetes
bao write auth/kubernetes/config kubernetes_host=https://kubernetes.default.svc
bao policy write dark-factory dark-factory.hcl
bao write auth/kubernetes/role/dark-factory \
  bound_service_account_names=dark-factory-control-plane \
  bound_service_account_namespaces=dark-factory \
  audience=openbao token_type=batch token_policies=dark-factory
```

The `audience` of the role must equal `secretStore.plugins.<name>.serviceAccountToken.audience` of the
Helm values; the chart then mounts the projected token and passes it as `jwt`:

```yaml
secretStore:
  plugins:
    openbao:
      image: {repository: ghcr.io/prskr/dark-factory/plugin-openbao}
      scheme: bao
      settings: {base-url: "https://bao.example.org", auth-method: kubernetes, role: dark-factory}
      serviceAccountToken: {audience: openbao}
```

## Writes

Every write uses check-and-set against the version the plugin read (`0` for a missing secret).

- `create-if-absent`: `cas: 0`. On a check-and-set failure it reads: the field exists, its value is
  returned (a lost race); the latest version is empty (the last field was deleted), the plugin
  writes once more against that version; other fields but not this one is `not-found`, nothing is
  written.
- `replace`: reads, keeps the other fields, writes with `cas` = the read version; a missing field is
  `not-found`, a check-and-set failure `conflict`.
- `delete`: writes the secret without the field (possibly empty) with `cas`, then destroys the
  versions `1..=<read version>`. Check-and-set failure: read again, at most 3 attempts, then `conflict`.
  The metadata is never removed (`DELETE metadata` has no check-and-set).
- Statuses: `403` is `unauthorized`, `429`, `5xx` and transport errors `unavailable`, anything else
  `internal` with the status only. Messages never contain values, tokens or response bodies.

## Observed API (task 7.1)

Checked with `curl` against `bao server -dev` of OpenBao 2.7.3 (container `openbao/openbao`), mount
`secret/` (KV version 2):

| Request | Answer |
| --- | --- |
| `POST /v1/secret/data/df/a {"options":{"cas":0},"data":{"value":"x"}}` | `200`, `data.version` 1 |
| the same again | `400`, `{"errors":["check-and-set parameter did not match the current version"]}` |
| `GET /v1/secret/data/df/a` | `200`, `data.data` the fields, `data.metadata.version` |
| `GET` of a missing secret | `404`, `{"errors":[]}` |
| `POST` with `cas: 1`, new fields | `200`, version 2; a wrong `cas` gives the `400` above |
| `POST` with `cas: 2` and `"data":{}` | `200`, version 3; `GET` then answers `200` with `data.data` `{}` |
| `POST /v1/secret/destroy/df/a {"versions":[1,2,3]}` | `204`; destroying already destroyed versions also works |
| `GET` of a destroyed latest version | `404` with `data.data` `null` and `data.metadata.version`, `destroyed: true` |
| `POST` with `cas: 3` after that | `200`, version 4; `cas: 0` gives the `400` above |
| a missing or wrong token | `403`, `{"errors":["permission denied"]}` |
| `POST /v1/auth/kubernetes/role/<role>` with `token_type=batch` | `204`; reading it back shows `"token_type":"batch"`; batch tokens start with `b.` |
| login with an unknown role | `400`, `invalid role name` |

The Kubernetes login itself (`POST /v1/auth/<mount>/login {role, jwt}` answering `auth.client_token`)
was **not exercised live**: it needs a TokenReview against a Kubernetes API. The plugin reads the
token from `auth.client_token`, the shape the token API returns, and the tests use a mock for it.
A login answered `400` or `401` is `unauthorized`.

## Tests

`cargo nextest run -p openbao-plugin` (reference and error unit tests) and
`cargo nextest run -p df-plugins --test openbao` (all scenarios against a stateful KV mock; build the
component first with `cargo build --target wasm32-wasip2 -p openbao-plugin`). Against a real server:
`BAO_ADDR=http://127.0.0.1:8200 BAO_TOKEN=root cargo nextest run -p df-plugins --test openbao_live --run-ignored only`.
