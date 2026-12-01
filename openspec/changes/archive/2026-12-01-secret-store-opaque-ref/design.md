# Design: backend-neutral secret store with opaque secret references

## Context

See proposal.md, "Why". Current state:

- `df_core::seams::SecretStore` has `get`, `get_or_create(ref, labels)` (the store generates 32 random bytes, hex), `get_or_create_with(ref, labels, value)` and `replace`. The only implementation besides test fakes is `df_k8s::K8sSecretStore` (instance namespace, `K8S_API_TIMEOUT`, 409 on create → read again, `resourceVersion` on replace).
- `SecretKeyRef { name, key }` appears in `CredentialRef` (serde-flattened as `secret_name` / `secret_key`), in `SecretError::NotFound`, in `signing_key::secret_ref` and in `WebhookSecretConfig { name, key, generate }`.
- `credential_refs (secret_name TEXT, secret_key TEXT)` in `20261017000001_initial_schema.sql` is the only table with these columns. Queries: `df-db/src/catalog.rs`, `projects.rs`, `egress.rs`; audit shape `df-db/src/audit.rs`.
- The credential form (`df-web/src/config_pages.rs`) checks the Secret name with `df_core::host::is_dns_subdomain` and the key with `is_secret_key`.
- Credential references are written by board members only (web UI) and by the e2e seed. Agents cannot create or change them. The references still reach Kubernetes API paths, logs, audit entries and HTML, so they are handled as untrusted input (`CODING_STANDARDS.md`, Security).

## Goals / Non-Goals

**Goals:**

- Fix the interfaces that changes 2–4 build on: the `SecretRef` type and grammar, the four-operation trait and the error type.
- Keep the Kubernetes store's behavior: instance namespace, timeouts, create race (409 → read), no change of an existing Secret on create, optimistic replace.

**Non-Goals:**

- Several stores at once and dispatch by scheme: change 2 of the secret storage plan (in progress). In this change the one configured store answers every reference and rejects schemes it does not serve.
- A WIT interface for stores: change 2 of the secret storage plan. D2 is written so that it maps one-to-one to WIT functions.
- Kubernetes RBAC `delete` on Secrets: change 3 of the secret storage plan (in progress), together with the first caller of `delete`.
- Choosing the store for generated persona keys: backlog DF-170.
- Caching of resolved values: rejected; resolution at use time stays (`credential-resolution`).

## Decisions

### D1: `SecretRef` — one string with a strict shared grammar

New module `crates/df-core/src/secret_ref.rs`, re-exported from `df_core`:

```rust
/// A reference to one secret value in a secret store: `<scheme>://<path>[#<field>]`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct SecretRef(String);

impl SecretRef {
    pub fn parse(s: &str) -> Result<Self, SecretRefError>;
    pub fn as_str(&self) -> &str;
    pub fn scheme(&self) -> &str;            // "k8s"
    pub fn path(&self) -> &str;              // "claude/token"
    pub fn segments(&self) -> impl Iterator<Item = &str>; // ["claude", "token"]
    pub fn field(&self) -> Option<&str>;     // after '#'
}
impl FromStr for SecretRef { type Err = SecretRefError; }
impl Display for SecretRef { /* the string as given */ }

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SecretRefError { /* one variant per rule below, no input text */ }
```

Grammar (ABNF; `ALPHA` and `DIGIT` are ASCII only):

```
secret-ref = scheme "://" path [ "#" field ]
scheme     = %x61-7A *31( %x61-7A / DIGIT / "-" )   ; lowercase, 1..=32 chars
path       = segment *( "/" segment )
segment    = 1*( ALPHA / DIGIT / "-" / "." / "_" )  ; not "." and not ".."
field      = 1*( ALPHA / DIGIT / "-" / "." / "_" )
```

- Whole string at most 1024 bytes. Checked first, before any other rule.
- No percent-encoding, no query, no user info, no whitespace or control characters, no empty segment (`a//b`), no leading or trailing `/`, at most one `#`.
- No normalization: the string is stored and compared as given. `K8S://a/b` is invalid, not lowered.
- `SecretRefError` names the broken rule (and for a segment its index), never the input: the input can hold anything a form sent, and error messages reach logs and HTML. This applies to grammar failures only. Once a string has parsed, it holds only grammar characters and is safe to show, so store errors (`NotFound`, `InvalidReference`, D2) name the reference.
- `Debug` shows the string. A reference is not secret.

Examples: `k8s://claude/token`, `k8s://df-persona-key-0193…/id_ed25519`, later `bao://kv/forge/github#token`, `azkv://corp-vault/github-pat`.

Why so strict: the characters are what every known store needs (Kubernetes names and keys, OpenBao paths, Key Vault names). `.`/`..` segments and `/`-tricks cannot reach a store's path API. Widening the grammar later is not breaking; narrowing it would be.

Alternatives: a tagged enum per store, a store column plus JSON, full RFC 3986 URIs (ADR-0065).

### D2: The `SecretStore` trait

```rust
#[async_trait]
pub trait SecretStore: Send + Sync {
    /// The value `r` names.
    /// `NotFound` when the store has no such value.
    async fn get(&self, r: &SecretRef) -> Result<SecretString, SecretError>;

    /// Stores `value` under `r` when `r` names nothing yet, and returns the stored value: `value`,
    /// or the value another writer stored first (a lost create race reads again). Never changes
    /// an existing value. A store that cannot add `r` without changing other existing data (a
    /// Kubernetes Secret that exists without the key) returns `NotFound`.
    async fn create_if_absent(&self, r: &SecretRef, value: &SecretString)
        -> Result<SecretString, SecretError>;

    /// Replaces the value of an existing `r`. `NotFound` when it does not exist; a concurrent
    /// change is `Backend`.
    async fn replace(&self, r: &SecretRef, value: &SecretString) -> Result<(), SecretError>;

    /// Removes the value `r` names. Removing a value that does not exist succeeds.
    async fn delete(&self, r: &SecretRef) -> Result<(), SecretError>;
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SecretError {
    #[error("secret `{0}` not found")]
    NotFound(SecretRef),
    /// The store does not serve the scheme, or rejects the path or field.
    #[error("secret reference `{reference}` is not valid for this secret store: {reason}")]
    InvalidReference { reference: SecretRef, reason: String },
    #[error("secret store failed: {0}")]
    Backend(String),
}
```

- No store gets labels, owner or any other store-specific argument (board decision).
- No store generates values. `df_core::random_hex_secret() -> Result<SecretString, SecretError>`, defined in `seams.rs` (32 bytes from `getrandom`, already a `df-core` dependency, hex-encoded, 64 characters) replaces `random_hex` in `df-k8s`. Webhook secrets use it. Signing keys keep `SigningKey::generate`. Change 3's data key will use its own generator with `create_if_absent`.
- `reason` in `InvalidReference` is a fixed text from the store (for example "a Kubernetes reference is `k8s://<secret>/<key>`"), never the backend's raw message.
- `create_if_absent` returns the stored value so that two replicas converge on one value (ADR-0056).
- The four operations map to WIT functions in change 2 without change: `string` reference in, `result<secret-value, secret-error>` out.

Alternatives: keeping `get_or_create` (store generates): rejected in ADR-0065. Returning `()` from `create_if_absent`: callers would need a second `get`, and a lost race would show up as a stale value.

### D3: The Kubernetes store

`K8sSecretStore::new(client, instance_namespace, instance_name)`.

- Accepts only `k8s://<secret>/<key>`: scheme `k8s`, exactly two segments, no field. `<secret>` must pass `df_core::host::is_dns_subdomain`. `<key>` passes the D1 segment grammar, which equals the Kubernetes Secret key rule (`[-._a-zA-Z0-9]+`); length at most 253. Anything else is `InvalidReference`, checked before any API call.
- Always the instance namespace. There is no namespace segment, so a reference cannot reach another namespace.
- `get` and `create_if_absent`: today's `get` and `get_or_create_with`, unchanged in behavior: timeouts, `409` on create → `get`, existing Secret without key → `NotFound` (never patched).
- `replace`: today's `replace` (edits `data` with the fetched `resourceVersion`) with one change. Today it adds a missing key to an existing Secret. Now a Secret without the key is `NotFound` and nothing is written, as the trait requires. Persona key rotation is not affected: on `NotFound` it calls `create_if_absent`, as today.
- `delete`: fetch. Missing Secret or key → `Ok(())`. Otherwise remove the key from `data` and `replace` with the fetched `resourceVersion`. If no key is left, delete the Secret instead (with a `resourceVersion` precondition). A concurrent change is `Backend`. The chart grants no `delete` yet (Non-Goals), so deleting a Secret's last key fails as `Backend` ("forbidden") until change 3 adds it. A unit test against the mocked API covers it.
- Tracing fields: `secret_ref = %r` instead of `secret`/`key`.

### D4: Labels set by the Kubernetes store

Every Secret the store creates gets:

```
app.kubernetes.io/name: dark-factory
app.kubernetes.io/managed-by: dark-factory
app.kubernetes.io/instance: <instanceName>
```

No owner reference (ADR-0056). The labels `app.kubernetes.io/component=webhook-secret`, `dark-factory.io/plugin` and `dark-factory.io/persona-key` go away with `generated_secret_labels` and `signing_key::secret_labels`. Backup selects `app.kubernetes.io/managed-by=dark-factory,app.kubernetes.io/instance=<instanceName>`. That is every Secret Dark Factory generated, and all of them need a backup. Cleanup of one plugin's Secret goes by name (`<fullname>-webhook-<plugin>`).

Existing Secrets keep their old labels; nothing relabels them.

Alternative: a store-specific "purpose" hint in the trait: this is the labels argument again, which the board removed.

### D5: Database migration

New migration `crates/df-db/migrations/<timestamp>_credential_secret_ref.sql` (timestamp after the newest one when implemented):

```sql
DO $$
DECLARE bad TEXT;
BEGIN
    SELECT string_agg(name, ', ' ORDER BY name) INTO bad
    FROM credential_refs WHERE secret_key IN ('.', '..');
    IF bad IS NOT NULL THEN
        RAISE EXCEPTION 'credential references with key "." or "..": %; Kubernetes never accepts these keys, change or delete the references, then migrate again', bad;
    END IF;
END $$;
ALTER TABLE credential_refs ADD COLUMN secret_ref TEXT;
UPDATE credential_refs SET secret_ref = 'k8s://' || secret_name || '/' || secret_key;
ALTER TABLE credential_refs
    ALTER COLUMN secret_ref SET NOT NULL,
    ADD CONSTRAINT credential_refs_secret_ref_length CHECK (octet_length(secret_ref) <= 1024),
    DROP COLUMN secret_name,
    DROP COLUMN secret_key;
```

- A new migration, not an edit of the initial schema: an edit breaks every existing development database with a checksum error (`docs/development.md` describes the last time). The backfill keeps the data.
- Old rows passed the form's checks: the Secret name is a DNS subdomain and the key uses `[-._a-zA-Z0-9]`, both at most 253 characters, so the backfilled string is at most 7 + 253 + 1 + 253 bytes. One gap: the old key check accepted `.` and `..`, which the new grammar rejects. Kubernetes rejects these keys too, so such a reference never resolved. The migration stops before any change and names these credential references. The operator changes or deletes them with the old version and runs the upgrade again. No other old row can fail `SecretRef::parse`.
- Rows written by raw SQL in tests are not a concern: tests start from empty databases.
- `df-db` parses the column with `SecretRef::parse`. A row that does not parse is `DbError::InvalidData` naming the credential reference id, not the value.
- `CatalogCredentialInput` (`catalog.rs`) becomes `{ name, secret_ref: SecretRef }`. `CredentialRef` becomes `{ id, name, secret_ref: SecretRef }`, serialized as `"secret_ref": "k8s://…"`. The audit shape in `audit.rs` follows. Old audit entries keep `secret_name`/`secret_key`; they are history and are not rewritten.
- The migration test checks the backfill (a row inserted before the migration reads `k8s://<name>/<key>` after it), in the style of `df-db/src/model_providers/migration_tests.rs`.

### D6: Instance configuration and Helm

```rust
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WebhookSecretConfig {
    #[serde(rename = "ref")]
    pub reference: SecretRef,
    #[serde(default)]
    pub generate: bool,
}
```

- `plugins.<name>.webhookSecret: { ref: "k8s://df-webhook-forgejo/secret", generate: true }`. The old `name`/`key` fields fail parsing (`deny_unknown_fields`), and an invalid reference fails parsing naming the setting.
- Startup with `generate: true` calls `create_if_absent(ref, random_hex_secret())`; with `false`, `get`. Errors: ``cannot read `plugins.<name>.webhookSecret`: secret `<ref>`: <cause>`` and `` `plugins.<name>.webhookSecret`: secret `<ref>` is empty``.
- `_helpers.tpl` renders `ref: "k8s://<existingSecret or <fullname>-webhook-<name>>/<key or secret>"`. Helm values and the values schema do not change. The values schema already limits `existingSecret` to a DNS subdomain and `key` to `[-._a-zA-Z0-9]` (`deploy/helm/dark-factory/README.md`), so the rendered reference is valid.

### D7: The credential form checks the grammar only

The form has one field "Secret reference": a fixed, non-editable `k8s://` prefix segment and a text input `secret_ref` (hint "Secret name and key in the instance namespace, for example claude/token."). The server builds `k8s://<secret_ref>` and checks it with `SecretRef::parse`. A failed check shows the `SecretRefError` text at the field and keeps the entered path. The edit form shows the stored reference without its `k8s://` prefix; in this change every stored reference has that scheme (D5, and the form writes no other). The prefix segment becomes a scheme choice once several stores exist (change 2 of the secret storage plan).

Backend rules (for example a Kubernetes Secret name in upper case) are not checked when the form is saved. They fail at use time with `InvalidReference`, which names the reference. This is a small step back from today's form, which checked the DNS subdomain. Checking it here would need either Kubernetes knowledge in `df-web` or a fifth, synchronous trait method (`validate`). Change 2 has to define that check for plugin stores anyway, so it adds it there, for all stores at once (change 2 of the secret storage plan).

Lists and detail pages show the reference in monospace where they showed `secret / key` today (credentials list, model provider and MCP server pages and pickers: "`context7-key (k8s://context7/key)`").

### D8: Persona signing keys

`signing_key::secret_ref(persona)` returns `SecretRef` `k8s://df-persona-key-<id>/id_ed25519`, the Secret name and key of today. Existing keys stay where they are. `persona_keys.rs` uses `create_if_absent` where it used `get_or_create_with`, and drops `secret_labels()`. Rotation: `replace`; on `NotFound`, `create_if_absent`, as today.

## Risks / Trade-offs

- [Form accepts references their store will refuse] → `InvalidReference` names the reference at first use (run start, gateway snapshot, plugin call); change 2 adds the static check (D7).
- [Hand-written instance configs with `webhookSecret.{name,key}` stop the control plane] → parsing fails naming the field; the upgrade notes give the new form. The Helm chart renders the new form by itself.
- [Backup or cleanup scripts that select by the removed labels find nothing] → upgrade notes and `backup.md` give the new selector; old Secrets keep their old labels, so old selectors still find old Secrets.
- [`delete` exists without RBAC] → it fails as `Backend` (forbidden) only when it would delete a whole Secret; no caller exists before change 3, which adds the verb.
- [The grammar is too narrow for a future store] → widening is not breaking; a store with other characters gets them added to the grammar in its own change.

## Migration Plan

1. `migrate` (pre-upgrade hook) adds and fills `secret_ref` and drops the old columns in one migration (PostgreSQL runs it in one transaction). A credential reference with key `.` or `..` stops it before any change, naming the references (D5): fix them with the old version first.
2. The chart renders `webhookSecret.ref`; the new control plane reads it.
3. Rollback: the old image cannot read the new column. Restore the database from the backup taken before the upgrade (`docs/content/operations/backup.md`). PRE MVP, no down migration.

## Open Questions

None that change specs, approach or tasks. Recorded for the board on the pull request: D7 (no backend check in the form until change 2) and D5 (new migration instead of an edit of the initial schema).
