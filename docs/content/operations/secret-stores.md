---
title: Secret stores
weight: 3
---

Dark Factory keeps no secret values in its database. Credential references, webhook secrets and
persona signing keys point to a **secret store**. An instance always has the built-in Kubernetes
store and can use any number of **secret store plugins** (for example [OpenBao](https://github.com/prskr/dark-factory/blob/main/plugins/openbao/README.md))
at the same time. The scheme of a secret reference picks the store.

```mermaid
flowchart LR
    ref["secret reference<br/>scheme://path#field"] --> cache[read cache<br/>per replica]
    cache --> router{scheme}
    router -- k8s --> k8s[Kubernetes Secrets]
    router -- bao --> p1[plugin openbao] --> bao[(OpenBao)]
    router -- other --> p2[plugin ...] --> ext[(other store)]
    router -- none serves it --> err[invalid reference]
```

| Scheme | Store | Reference |
| --- | --- | --- |
| `k8s` | Built in: Secrets of the instance namespace | `k8s://<secret>/<key>` |
| the plugin's `scheme` | The plugin of that scheme | whatever the plugin documents, for example `bao://<mount>/<path>[#<field>]` |

A reference whose scheme no store serves is invalid and names the reference; no store is called.
The configuration, not the database, defines the stores, and schemes are unique: a plugin with the
scheme `k8s`, or two plugins with one scheme, stop startup.

## Configure a plugin

Section `secretStore` of the instance configuration (the chart renders it from `secretStore.*`, see
the [chart README](https://github.com/prskr/dark-factory/blob/main/deploy/helm/dark-factory/README.md)):

```yaml
secretStore:
  cacheTtlSeconds: 30                          # 0 to 300, 0 turns the cache off
  generatedPrefix: bao://secret/dark-factory   # optional, see "The default secret store"
  plugins:
    openbao:                                   # name: log tag and Helm volume name
      path: /secret-stores/openbao/plugin.wasm
      scheme: bao
      settingsDir: /etc/dark-factory/secret-stores/openbao
      settingFiles:
        jwt: /var/run/secrets/dark-factory/secret-stores/openbao/jwt
      settings:
        base-url: https://bao.example.org
        auth-method: kubernetes
        role: dark-factory
      extraHosts: []
      callTimeoutSeconds: 30                   # 1 to 300
      memoryMib: 64
```

| Key | Meaning |
| --- | --- |
| `path` | The component file. A component that does not load, or does not export `darkfactory:secret-store/store@0.1.0`, stops `serve`, naming `secretStore.plugins.<name>`. |
| `scheme` | Scheme the plugin serves: 1 to 32 characters of `a-z`, `0-9` and `-`, starting with a letter; not `k8s`; unique. |
| `settings` | Settings the plugin reads through `wasi:config/store`. `base-url` is required. |
| `settingsDir` | Directory whose files are settings too (file name is the key, content without trailing line breaks the value). A mounted Kubernetes Secret fits. Files starting with `.` are skipped, so the `..data` layout works; symbolic links are followed. |
| `settingFiles` | Setting name to file path. |
| `extraHosts` | Further HTTPS hosts (`host`, `*.suffix` or `prefix*.suffix` for one label starting with `prefix`, port 443) the plugin may reach. |
| `callTimeoutSeconds` | Upper bound of one call, 1 to 300, default 30. |
| `memoryMib` | Memory limit of an instance, default 64. |

Later sources win for the same name: `settings`, then `settingsDir`, then `settingFiles`. The files
are read on every call, so a rotated token or a projected service account token needs no restart.
A file with at most 64 KiB is read; a larger file, one that is not UTF-8 or an unreadable
directory fails the call as a backend error naming `secretStore.plugins.<name>.settingsDir` or the
file. A file named `base-url` fails the call: the network policy is fixed at startup from `settings`.

The chart configures no plugin by default. With the Helm values, a plugin image is mounted at
`/secret-stores/<name>` (Kubernetes 1.36 or later; below that, bake the component into a custom image
and set `path`), a Secret `existingSecret` becomes `settingsDir`, and
`serviceAccountToken.audience` mounts a projected token and renders it as `settingFiles.jwt`, in a
separate volume so a Secret key `jwt` cannot collide with it. The token wins.

### Network

A plugin reaches the network only through `wasi:http`, to the authority of `base-url` and to
`extraHosts`. Anything else fails inside the plugin before a connection is opened. The host adds,
replaces and removes no request header: the plugin sends its own login header.

`base-url` must be an `https://` URL without user information, query or fragment, with two
exceptions:

- **A cluster-internal service name** (at least three labels, the third `svc`, such as
  `http://openbao.openbao.svc.cluster.local:8200`) may use plain `http://`; the plugin then sends plain
  HTTP to that authority and to no other host. `extraHosts` stay HTTPS. Dark Factory does not
  encrypt in-cluster traffic: use the CNI (WireGuard, IPsec) or a service mesh for that, and a
  NetworkPolicy that admits only the control plane to the store, for example:

  ```yaml
  apiVersion: networking.k8s.io/v1
  kind: NetworkPolicy
  metadata: {name: openbao-from-dark-factory, namespace: openbao}
  spec:
    podSelector: {matchLabels: {app.kubernetes.io/name: openbao}}
    ingress:
      - from:
          - namespaceSelector: {matchLabels: {kubernetes.io/metadata.name: dark-factory}}
            podSelector: {matchLabels: {app.kubernetes.io/component: control-plane}}
        ports: [{port: 8200}]
  ```

- **`network.allowPlainHttp: true`** admits any `http://` `base-url`, for development against
  `bao server -dev`.

The host trusts the public web roots only: a store with a certificate from a private CA needs the
plain-HTTP service name instead.

## Trust

Whoever installs a secret store plugin trusts it with every secret stored through it and with its
own login credential. The plugin can read, change and leak them, because it reaches its backend.
The host cannot prevent that; it limits the plugin to the configured hosts, sends it only references
of its own scheme, never logs values, and never passes values of other schemes. A plugin that prints
a value to stderr leaks it into the log: stderr lines are logged as event "plugin stderr" with
`plugin` and `line` (`warn` when the line starts with `warning: `, else `info`).

## The read cache

The control plane keeps each successful read for `secretStore.cacheTtlSeconds` (default 30) for
every store, the Kubernetes store included. Each replica has its own cache.

- Failed reads are never cached, and an expired entry is never returned when the store fails.
- A write or delete through the control plane drops that replica's entries with the same scheme and
  path, whatever the field, and a read that ran during the write is not cached. Other replicas see a
  change after at most one lifetime, and so does this one when the value changes outside Dark Factory.
- Credential resolution (gateway snapshots, forge tokens) uses the cache. Persona signing keys,
  other generated secrets and webhook secrets at startup bypass it, so a replica never compares the
  database with a stale key.

A rotated credential therefore reaches runs after at most the lifetime. `cacheTtlSeconds: 0` keeps
no entries.

## Calls, errors and worst-case time

Every call runs in a fresh instance with no state from the call before. The host maps the
plugin's answer:

| Plugin answer | Result |
| --- | --- |
| `not-found` | not found, naming the reference |
| `invalid-reference` | invalid for the store, naming the reference |
| `conflict`, `unauthorized`, `unavailable`, `config`, `unsupported`, `internal`, a trap, the timeout, the memory limit | backend error naming the plugin, the reference and the variant |

Plugin text in an error has control characters replaced by a space and is cut at 512 bytes. A call
the plugin answered with `unavailable` is retried at most 3 times, 1 s apart; everything else is
returned at once. The worst case for one operation is 4 × `callTimeoutSeconds` + 3 s, about two
minutes with the default 30 s, and a gateway snapshot waits that long for an unreachable store.
Lower `callTimeoutSeconds` (for example 10) for secret stores. A store that is down fails only its own
references.

## The default secret store

Secrets Dark Factory generates without an operator-given reference go to the **default secret
store**: persona signing keys, generated webhook secrets and the data keys of
[OAuth grants](oauth-grants.md) (`k8s://df-db-key-<id>/key`, or `<generatedPrefix>/df-db-key-<id>`). Without `generatedPrefix` it is the
Kubernetes store with the usual names (`k8s://df-persona-key-<id>/id_ed25519`). With
`generatedPrefix: bao://secret/dark-factory` the key is at
`bao://secret/dark-factory/df-persona-key-<id>` and a generated webhook secret at
`<generatedPrefix>/<fullname>-webhook-<plugin>` (the chart renders that reference). The prefix has no
field, is at most 512 bytes and its scheme must be served by a plugin; `k8s://` prefixes are refused. The credential form
preselects the default store's scheme for new references.

The control plane creates these secrets with `create-if-absent`, so a store whose plugin answers
`unsupported` (no atomic create) cannot be the default store: creating a key fails, naming the
reference and `unsupported`. Such a store still serves operator-given references.

### Change the default store

Setting, changing or removing `generatedPrefix` changes the references of everything generated:

- **Persona keys** (`k8s://df-persona-key-<id>/id_ed25519` and `<prefix>/df-persona-key-<id>`). Without a
  copy every persona gets a new key on first use. Commits signed later carry the new keys, which must
  be registered on the forge again ([Verify persona commits](../using/verify-persona-commits.md)).
- **Generated webhook secrets**. Without a copy startup generates a new value while the forge still
  signs with the old one, and deliveries fail. Enter the new value in the forge's webhook settings
  (shown to admins on the project settings page) and redeliver.

- **Data keys** (`df-db-key-<id>`). They are not recreated while stored OAuth grants use them: without
  a copy the control plane refuses to start, naming the new reference. Remove
  `dataKey.discardUnreadable` before the change; with it set, the unreadable grants are discarded
  ([OAuth grants](oauth-grants.md#a-lost-data-key)).

To keep the values, copy each one from the old reference to the new one before the change. Credential
references are not affected: they keep their own schemes.

## Move credential references one by one

Create the value in the new store, then edit the credential reference in the web UI (**Settings →
Credentials**) and choose the new scheme. `k8s://` references keep working meanwhile. A reference whose
plugin was removed fails as invalid, names the reference, and shows a note in the edit form.

## Roll a plugin back

1. If `generatedPrefix` uses its scheme, copy the generated values back to their Kubernetes
   references (`k8s://df-persona-key-<id>/id_ed25519`, `k8s://<fullname>-webhook-<name>/secret`,
   `k8s://df-db-key-<id>/key`) or accept new persona keys and webhook secrets. Without the data keys
   the control plane refuses to start while OAuth grants exist.
2. Remove `generatedPrefix`. Startup refuses a prefix whose scheme no store serves, so it goes first
   or together with the plugin entry.
3. Remove the plugin entry and change its credential references back to `k8s://`.

## Backup

Every configured store holds values of its own and needs its own backup. With `generatedPrefix` the
persona keys, generated webhook secrets and the data keys of OAuth grants are in the default store
([Backup and restore](backup.md)).
