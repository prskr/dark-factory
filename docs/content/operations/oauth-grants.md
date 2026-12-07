---
title: OAuth grants
weight: 4
---

An **OAuth grant** is the access token and refresh token Dark Factory obtained through an
authorization flow for one OAuth client and subject. Dark Factory renews them itself, often every
hour, so they are stored in the database, encrypted, and not in a secret store. The decision:
[ADR-0066](https://github.com/prskr/dark-factory/blob/main/docs/adr/0066-oauth-grants-encrypted-in-the-database.md).

## What is stored where

| Value | Where |
| --- | --- |
| Access token and refresh token of a grant | database, table `oauth_grants`, encrypted |
| Client secret obtained by client registration | database, table `oauth_clients`, encrypted |
| Client secret an operator enters | secret store; the database holds its secret reference |
| Data key that encrypts the values above | the [default secret store](secret-stores.md#the-default-secret-store), never the database |

No table and no function stores an arbitrary secret value; only values Dark Factory obtains through
a flow are encrypted into the database.

## `oauth` credential references

A [credential reference](../using/setup.md#credential-references) of kind **OAuth** has no secret
reference. It owns at most one OAuth client (the registration at an authorization server: client ID,
token endpoint, optional resource indicator, scopes and how the client authenticates) and the
client's grants. Two kinds create one: **Forgejo OAuth application** (a board member creates it in
the credential form and connects it on the credential's page, [Connect Forgejo with an OAuth
application](../integrations/forges/forgejo-oauth.md)) and **MCP server OAuth** (the client has a
resource, the URL of an MCP server; an admin creates it with the MCP server, which owns it:
[Servers with OAuth](../using/mcp-servers.md#servers-with-oauth)).
Where this page says a grant is gone, connect the credential again, or for a client credentials
client open its MCP server and save it. A reference without a grant is **not connected**: its token
cannot be obtained, and the credentials list says "Not connected". Deleting the reference deletes
its client and grants: an unused one from the credentials list, an MCP server's together with the
server. Projects accept `oauth` references of their Forgejo; MCP servers accept their own MCP
server OAuth reference; model providers accept neither. The token of an `oauth` credential is the
access token of its grant for subject `instance`.

**One redirect URI per credential reference.** Every client uses
`<publicUrl>/oauth/callback/<credential-id>`, in its authorization request, its code exchange and
its registration. The callback accepts only the answer to the connect the session started for the
credential in the path (otherwise "This answer belongs to another credential reference. Start it again.", and
no token request). The route `/oauth/callback` without an ID is gone. After a stored grant the
browser returns to the page the connect started from (the MCP servers page, also when started in
the server form, or the credential's page; only a local path is kept).

**MCP clients next to Forgejo.** The connect flow is the same, with these differences for a client
with a resource: no forge route is needed; no account is read (the credential shows **Connected**);
the token request carries `resource=<the resource as the server wrote it>`. For every client, an
`iss` parameter in the callback must equal the issuer stored as the authorization server wrote it
(a trailing `/` included); a callback without `iss` is accepted.

## The encrypted format

Each value is one string `$<algorithm>$k=<key id>$<nonce>$<ciphertext>`: algorithm
`xchacha20poly1305` or `aes-256-gcm`, key ID 1 to 999999999, nonce and ciphertext in base64 without
padding, a fresh random nonce per value. Decryption authenticates the header, the table, the column
and, for a grant, its OAuth client and subject. A value copied to another grant, client or column, or
with a changed header, does not decrypt.

The encryption protects against readers of the database and its backups. It does not protect against
someone who can **write** to the database (they can change a client's token endpoint): write access
to the database is control of the instance.

## Configure the data key

```yaml
dataKey:
  id: 1                          # key ID for new writes
  algorithm: xchacha20poly1305   # or aes-256-gcm
  discardUnreadable: []          # key IDs that may be discarded at start, see below
```

| Setting | Default | Helm value |
| --- | --- | --- |
| `dataKey.id` | `1` | `dataKey.id` |
| `dataKey.algorithm` | `xchacha20poly1305` | `dataKey.algorithm` |
| `dataKey.discardUnreadable` | `[]` | `dataKey.discardUnreadable` |

A key ID is used with one algorithm only. To change the algorithm, set a new `dataKey.id` too;
otherwise the control plane refuses to start naming `dataKey.id`. Prefer `xchacha20poly1305`; choose
`aes-256-gcm` only when AES is required. Its random 96-bit nonces are safe up to about 2³² values per
key, so set a new `dataKey.id` about once a year.

## The data key in the default secret store

The control plane generates each data key (32 random bytes, hex, 64 characters) with `create-if-absent`
when it first writes a value with that key ID:

| `secretStore.generatedPrefix` | Reference of key ID `<id>` |
| --- | --- |
| unset | `k8s://df-db-key-<id>/key` |
| `bao://secret/dark-factory` | `bao://secret/dark-factory/df-db-key-<id>` |

A control plane without stored grants never calls the secret store for a data key. The key is read
without the [read cache](secret-stores.md#the-read-cache). The Helm chart does not create it. The
control plane's Role has the Secret verbs `create`, `update` and `delete` in the instance namespace
(`delete` only to discard a lost key). **Back up the data keys together with the database**
([Backup and restore](backup.md)).

## Rotate the data key

Set a new `dataKey.id` (and, if you want, a new `algorithm`). New writes use the new key; the next
write of an older value moves it: every refresh re-encrypts the grant's tokens and the client's
registered client secret. There is no background re-encryption. Grants without a refresh token stay on
their key, because nothing writes them again; grants without a known expiry move only when an
upstream rejects their token and they are refreshed.

Keep an old data key until no value uses its key ID:

```sql
SELECT split_part(access_token, '$', 2) AS algorithm,
       split_part(access_token, '$', 3) AS key_id, count(*) AS values
FROM oauth_grants GROUP BY 1, 2
UNION ALL
SELECT split_part(client_secret, '$', 2), split_part(client_secret, '$', 3), count(*)
FROM oauth_clients WHERE client_secret IS NOT NULL GROUP BY 1, 2;
```

`k=1` in the result is key ID 1. The refresh token of a grant always uses its access token's key.

## Refresh

A token inside its **renewal margin** is refreshed before it is handed out: 10 minutes before it
expires, or half its lifetime if that is shorter. If no refresh is possible, a token that has not
expired is still used. A refresh holds the grant's row lock, so concurrent users, also on several
replicas, refresh once; a waiter gives up after 12 seconds. When an upstream rejects a token (`401`),
the grant is refreshed once, regardless of its expiry. The refresh request has a 10 second timeout, no
redirects and reads at most 64 KiB; the `resource` of the OAuth client is sent when it has one. A
response needs `token_type` `bearer`; an `expires_in` below 60 counts as 60; a response without
`expires_in` marks the token as having no known expiry (never refreshed before use).

- `invalid_grant` or `unauthorized_client` (HTTP 400; Forgejo answers an already used refresh token
  so) from the token endpoint deletes the grant and marks the credential **Authorization needed**
  ([Connect Forgejo](../integrations/forges/forgejo-oauth.md#authorization-needed)).
- An access token that expired without a refresh token (more than 60 seconds ago; the margin
  absorbs clock differences between replicas) deletes the grant and marks the credential
  **Authorization needed** with the reason "the token expired", for every kind of OAuth credential.
- A token that an upstream rejected less than 60 seconds after it was obtained is not refreshed
  again; the stored token is kept and a warning is logged.
- A grant of a client credentials client has no refresh token: a token that is due, or that an
  upstream rejected, is replaced with a new `client_credentials` request (the `resource` and the
  scopes of the client are sent). When the authorization server refuses the client itself
  (`invalid_client`, `unauthorized_client`, `invalid_scope`, `invalid_target` or
  `unsupported_grant_type`), the grant is deleted and the credential is marked **Authorization
  needed** with the reason "the authorization server refused the client credentials"; while it is
  marked, no further request is made. A passing failure (`5xx`, timeout, `429`) keeps the stored
  token that has not expired and marks nothing.
- Every loss of a grant (rejected refresh token, expiry, refused client, discarded data key) and every
  connect or disconnect increases the configuration version of the MCP servers that use the
  credential and publishes a policy update, so gateways learn of it within about a second.
- Any other failure keeps the grant for a later attempt.
- A token endpoint with `http://` is refused unless `network.allowPlainHttp` is set; no request is
  sent. Like any failed refresh it still returns a stored access token that has not expired (the
  log names the setting); an expired one fails with an error that names it.
- Errors and logs never contain a token, a client secret, a data key or a response body.

The leader replica also refreshes, once a minute and without a request, every grant with a refresh
token that expires within 15 minutes (or within half its lifetime if shorter), up to 100 per run. A
failed refresh is logged (`refreshing an OAuth grant failed`, with grant and client ID) and does not
stop the sweep. Without a cluster (`serve --no-cluster`) there is no leader and no sweep.

## Start-up check

Before it serves anything, the control plane reads the data key of every key ID that stored values use
and decrypts up to 5 values of it, newest first. It refuses to start when:

| Error | Cause and fix |
| --- | --- |
| `data key <id> at <reference> cannot read the … grant(s)` (missing or wrong key) | The data key is lost, changed or in another store (for example `generatedPrefix` changed). Restore the data key at the named reference, or discard, below. |
| the secret store answers with an error | The store is down or refuses. Fix or wait: an outage is never discarded. |
| `` `dataKey`: key ID <id> is used with <algorithm> `` | The algorithm of the configured `dataKey.id` changed. Set a new `dataKey.id`. |
| a key ID is used with more than one algorithm | Stored values were changed by hand. |
| `` `dataKey.id` <id> is listed in `dataKey.discardUnreadable` `` | A discarded key ID is never used again: set a new `dataKey.id`. |

One damaged value does not stop the start; reading it fails for that grant, and the grant is
unusable.

## A lost data key

Grants of a key ID whose data key is gone cannot be decrypted. Restore the key from your backup, or
discard the values (a board member connects each credential again):

1. Set `dataKey.id` to a new number and `dataKey.discardUnreadable` to the lost key ID, for example
   `dataKey: {id: 2, discardUnreadable: [1]}`.
2. At start the control plane deletes the data key from the default secret store, then deletes the
   grants, and the OAuth clients with a registered client secret, sealed with it; their `oauth`
   credential references stay and are marked **Authorization needed** (reason: the data key was
   discarded). It logs the numbers. The next write creates data key 2.
3. **Remove `dataKey.discardUnreadable` right after.** While it is set, every start logs a warning,
   and a listed key ID that becomes unreadable later (also after a change of
   `secretStore.generatedPrefix` without copying the data keys) is discarded without asking. A listed
   key ID that still decrypts, or is not in use, changes nothing.

If the delete is refused (the Kubernetes Role lacks `delete`, a plugin refuses it), the start fails
and nothing is deleted.

## Backup and default store changes

A database backup without the data key in the default secret store loses all OAuth grants. See
[Backup and restore](backup.md). Changing, setting or removing `secretStore.generatedPrefix` changes
the references of all data keys: copy each `df-db-key-<id>` first, or the start is refused
([Secret stores](secret-stores.md#change-the-default-store)).
