---
title: Secret store plugin contract
weight: 3
---

Reference for authors of secret store plugins: WebAssembly components that serve the secret
references of one scheme against one backend. Operators: [Secret stores](../../operations/secret-stores.md).
The contract is the WIT package `darkfactory:secret-store@0.1.0` in `contract/wit/secret-store/`
(`secret-store.wit`, with a copy of `contract/wit/integrations/deps`). Within `0.1` only additive
changes happen.

## World and imports

World `secret-store` exports interface `store` and imports `wasi:http/outgoing-handler`,
`wasi:config/store`, `wasi:clocks` (monotonic and wall clock), `wasi:random/insecure-seed` (seeds
`HashMap` of Rust `std`) and the `wasi:cli` interfaces that Rust `std` needs (`stderr` and the
rest, with empty context). The host rejects any other import at load time, naming it: no
filesystem, no sockets, no `wasi:random/random`, no `darkfactory:integrations`. The plugin has no
source of strong randomness; it never generates a secret.

## Functions

All take the reference as a string, `<scheme>://<path>[#<field>]`. The host has checked the shared
grammar and sends only references of the plugin's configured scheme; path and field mean something
only to the plugin. Values are UTF-8 strings.

| Function | Meaning |
| --- | --- |
| `get(reference)` | The value, or `not-found`. |
| `create-if-absent(reference, value)` | Stores the host's `value` when the reference names nothing and returns the stored value: `value`, or the one another writer stored first. Never changes existing data. **Must be atomic**: concurrent calls with different values all return the one stored value. A store that cannot guarantee this answers `unsupported`. |
| `replace(reference, value)` | Replaces an existing value; `not-found` when there is none. |
| `delete(reference)` | Removes the value; succeeds when there is none. |

The host chooses every value (webhook secrets, persona keys) and passes it in; the plugin stores
exactly that value. A store that cannot be the default store because it answers `unsupported` still
serves operator-given references.

Soft-delete stores (such as Azure Key Vault) keep a deleted name reserved: a `create-if-absent` after
`delete` can fail until the name is purged. Answer `conflict`, or purge in `delete` if the login may.

## Errors

| Variant | Use | Host result |
| --- | --- | --- |
| `not-found` | The reference names no value | not found, naming the reference |
| `invalid-reference(text)` | The store cannot use this path or field; fixed text, never a value | invalid for the store, naming the reference |
| `conflict(text)` | A concurrent change of the same item | backend error |
| `unauthorized(text)` | Login failed or access denied | backend error |
| `unavailable(text)` | Unreachable, overloaded, timeout | retried, see below |
| `config(text)` | A setting is missing or invalid; name the setting, never its value | backend error |
| `unsupported(text)` | The operation cannot be done safely | backend error |
| `internal(text)` | A bug of the plugin | backend error |

A backend error names the plugin, the reference and the variant. Plugin text reaches errors with
control characters replaced by a space and cut at 512 bytes. Put no value, token or response body
into a message.

**Retries.** The host retries `unavailable` at most 3 times, 1 s apart; every other error returns at
once. **Limits.** Each call runs in a fresh instance (no state between calls) bounded by
`callTimeoutSeconds` and `memoryMib`; exceeding a bound fails that call as a backend error.

## Settings and login

The plugin reads settings through `wasi:config/store`: `settings` of its configuration, then one
entry per file in `settingsDir`, then `settingFiles`, read anew for every call. `base-url` comes from
`settings` only, is fixed at startup and is the one authority the plugin may reach (plus
`extraHosts`, HTTPS port 443). The plugin logs in itself on every call: the host never injects or strips
a header. State across calls (reusing a login token) is not possible.

## Network

HTTPS to the authority of `base-url` and to `extraHosts`. An `http://` `base-url` is admitted by the
configuration for cluster-internal service names (and with `network.allowPlainHttp`); the plugin
then sends plain HTTP to that authority only. Other requests fail inside the plugin before a
connection. Stderr lines are logged as event "plugin stderr" (`plugin`, `line`); a line starting
with `warning: ` is logged at `warn`.

## Trust

Whoever installs the plugin trusts it with every secret stored through it and with its own login
credential: it can read, change and leak them. The host limits it to the configured hosts and
sends it only references of its scheme. A value printed to stderr reaches the log.

## Example

`plugins/openbao` implements the contract for OpenBao KV version 2 (setup in its `README.md`).
