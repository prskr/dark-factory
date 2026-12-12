---
title: Backup and restore
weight: 2
---

All state of an instance is in its PostgreSQL database: projects, personas, credential references,
tasks, runs, transcripts (binary content included), the session states of chats, requests, egress
rules, push records and the audit log. Back up the database; everything else can be recreated.

| What | Where | Back up? |
| --- | --- | --- |
| Database | PostgreSQL, schema `dark_factory` | **yes** |
| Code | the forge: task branches `factory/task/<KEY>` and WIP snapshots `factory/wip/<KEY>` | by the forge's own backup |
| Secret values (forge and harness tokens, database passwords, OIDC client secret) | Kubernetes Secrets in the instance namespace | yes, with your usual Secret handling; the database only holds references |
| Persona signing keys | Kubernetes Secrets `df-persona-key-<persona id>` (labels `app.kubernetes.io/managed-by=dark-factory` and `app.kubernetes.io/instance`; Secrets created before the labels changed carry `dark-factory.io/persona-key=true`) in the instance namespace | **yes**, together with the database: the database only holds each key's public half (see below) |
| OAuth grants and registered client secrets | the database (encrypted); the data keys are the Secrets `df-db-key-<key id>` (key `key`) in the default secret store | **yes**, both together: **a database backup without the data key in the default secret store loses all OAuth grants** ([OAuth grants](oauth-grants.md)); after a lost data key every [Forgejo OAuth credential](../integrations/forges/forgejo-oauth.md#authorization-needed) and every [MCP server OAuth credential reference](../using/mcp-servers.md) must be connected again; one with client credentials has no sign-in and is saved again instead |
| Task volumes | PVCs in the sandbox namespace | no: a cache; the next run re-clones from the task branch and the WIP snapshot |
| Session states of chats | the table `task_session_states` (PostgreSQL), at most 8 MiB per task | with the database: the harness session of the last run of each chat lives there, because chats have no volume. Without it a chat starts its next run with the summary of its transcript |
| Live traffic events | gateway memory | no: ephemeral by design |
| Helm values | your `values.yaml` | keep it in version control |

## Back up

Any PostgreSQL backup method works (`pg_dump`, your operator's scheduled backups, volume snapshots of
the database server). A logical dump of the instance's database:

```bash
pg_dump --format=custom --file=dark-factory-$(date +%F).dump \
  "postgresql://dark_factory_owner@postgres.databases.svc/dark_factory"
```

Take one before every upgrade: schema migrations cannot be undone ([Upgrades](upgrades.md)).

### Persona signing keys

Dark Factory generates one signing key per persona into the Secret `df-persona-key-<persona id>`
and never writes the private key to the database or to a backup of it. Back up these Secrets with
your usual Secret handling, for example `kubectl -n dark-factory get secret -l
app.kubernetes.io/managed-by=dark-factory,app.kubernetes.io/instance=<instanceName> -o yaml`, and
treat the output as confidential. The selector finds every Secret Dark Factory generated (persona
signing keys and generated webhook secrets); all of them need a backup. Secrets created before the
label change keep their old labels (`dark-factory.io/persona-key=true`, `app.kubernetes.io/component=webhook-secret`),
so for them select by the old label or by name.

With `secretStore.generatedPrefix` the persona keys and the generated webhook secrets live in the
default secret store instead, at `<generatedPrefix>/df-persona-key-<persona id>`. Back them up the way
that store is backed up. Every configured [secret store](secret-stores.md) holds values of its own and
needs its own backup; the database holds only references.

If the Secrets are lost (the namespace was deleted without a backup), nothing breaks that a rotation
does not repair: a persona without its Secret gets a new key before its next run, and the
persona page shows the new public key. Commits that were signed with the lost key stay in the
repositories, but the forge shows them as unverified once the old key is no longer registered on the
bot account ([Verify persona commits on the forge](../using/verify-persona-commits.md)). After a
restore of the database without the Secrets, a persona's stored public key differs from its new
key; the next signature or the next save of the persona writes the new one.

## Restore

1. Scale the control plane to zero, so nothing writes during the restore:
   `kubectl -n dark-factory scale deploy/dark-factory-control-plane --replicas=0`.
2. Restore into an empty database owned by the owner role, for example
   `pg_restore --no-owner --role=dark_factory_owner --dbname=dark_factory dark-factory-2026-11-04.dump`.
3. Run `helm upgrade` with the release that matches the backup. The `migrate` job re-applies the
   application role's grants.
4. Scale the control plane back up.

Runs that were active when the backup was taken have no sandbox anymore; they end as `sandbox_lost`
and their tasks are queued again.
