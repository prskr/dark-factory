//! Data keys: the keys that seal OAuth grants and registered client secrets in the database
//! (ADR-0066, design D5 and D7 of `oauth-grant-storage`).
//!
//! A data key is a generated secret in the **default secret store**. Every operation goes through
//! [`DefaultSecretStore::data_key`], which hands out the uncached view only, so a cached read can
//! never serve a key that was replaced or discarded.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};

use df_core::config::DataKeyConfig;
use df_core::sealed::{self, Algorithm, DataKey, Header, KeyId, Place, SealError};
use df_core::seams::random_hex_secret;
use df_core::{DefaultSecretStore, SecretError, SecretRef};
use sqlx::{PgConnection, PgPool};
use thiserror::Error;
use uuid::Uuid;

/// Key of the transaction-level advisory lock that makes replicas check their data keys one
/// after the other.
const LOCK_KEY: i64 = 0x4446_4b45_5953; // "DFKEYS"

/// Values of one key ID that the start-up check tries to open.
const SAMPLE: i64 = 5;

/// The table and column names bound into the associated data of each sealed column.
pub(crate) const GRANT_TABLE: &str = "oauth_grants";
pub(crate) const ACCESS_TOKEN: &str = "access_token";
pub(crate) const REFRESH_TOKEN: &str = "refresh_token";
pub(crate) const CLIENT_TABLE: &str = "oauth_clients";
pub(crate) const CLIENT_SECRET: &str = "client_secret";

/// Why a data key is not usable.
#[derive(Debug, Error)]
pub enum DataKeyError {
    #[error(transparent)]
    Db(#[from] crate::pool::DbError),
    /// The default secret store failed (not "not found"): never leads to a discard.
    #[error("data key {id} at `{reference}`: {source}")]
    Store {
        id: KeyId,
        reference: SecretRef,
        source: SecretError,
    },
    /// Stored values use the key ID, and the default secret store has no (valid) key for it.
    #[error(
        "data key {id} is missing or invalid at `{reference}`, and stored values use it; restore it there"
    )]
    Missing { id: KeyId, reference: SecretRef },
    /// The algorithm or key ID of a stored sealed value does not parse. The CHECK constraints
    /// of the sealed columns rule it out; a database edited around them can show it.
    #[error("a stored sealed value has no valid header")]
    InvalidHeader,
    /// A start-up refusal; the text names the key ID, the setting or the reference.
    #[error("{0}")]
    Refused(String),
    #[error("{0}")]
    Seal(#[from] SealError),
}

impl From<sqlx::Error> for DataKeyError {
    fn from(error: sqlx::Error) -> Self {
        Self::Db(error.into())
    }
}

/// The data keys of this process: the configuration, the default secret store and the keys read
/// so far. Keys are kept for the life of the process: a key with a given ID never changes while
/// values use it (`create_if_absent` never overwrites, and a discard happens only at start).
pub struct DataKeys {
    pool: PgPool,
    store: DefaultSecretStore,
    config: DataKeyConfig,
    /// Locked for a lookup or an insert only, never across a database or store call.
    keys: Mutex<BTreeMap<KeyId, Arc<DataKey>>>,
}

impl DataKeys {
    /// Data keys that have read nothing yet. [`DataKeys::check`] is the production entry.
    pub fn new(pool: PgPool, store: DefaultSecretStore, config: DataKeyConfig) -> Self {
        Self {
            pool,
            store,
            config,
            keys: Mutex::new(BTreeMap::new()),
        }
    }

    /// The key for new writes: the loaded one; else read when stored values already use its key
    /// ID, or created when none do (the first write, also after a key ID change).
    pub async fn current(&self) -> Result<Arc<DataKey>, DataKeyError> {
        let id = self.config.id;
        if let Some(key) = self.cached(id) {
            return Ok(key);
        }
        let (store, reference) = self.store.data_key(id);
        // A key that stored values use is read, never created: a lost key must not be replaced
        // by a new one while rows still need the old one.
        let hex = if in_use(&self.pool, id).await? {
            store
                .get(&reference)
                .await
                .map_err(|source| store_error(id, &reference, source))?
        } else {
            let fresh =
                random_hex_secret().map_err(|source| store_error(id, &reference, source))?;
            // Idempotent: two callers that create at once both get the value stored first.
            store
                .create_if_absent(&reference, &fresh)
                .await
                .map_err(|source| store_error(id, &reference, source))?
        };
        let key = DataKey::from_hex(id, self.config.algorithm, &hex)
            .map_err(|_error| DataKeyError::Missing { id, reference })?;
        Ok(self.remember(key))
    }

    /// The key a sealed value names: the loaded one, else read from the default secret store.
    /// [`SealError::WrongKey`] when the header names another algorithm than the one recorded for
    /// its key ID.
    pub async fn for_header(&self, header: &Header) -> Result<Arc<DataKey>, DataKeyError> {
        if let Some(key) = self.cached(header.key_id) {
            return same_algorithm(key, *header);
        }
        let (store, reference) = self.store.data_key(header.key_id);
        let hex = store.get(&reference).await.map_err(|source| match source {
            SecretError::NotFound(_) => DataKeyError::Missing {
                id: header.key_id,
                reference: reference.clone(),
            },
            other => store_error(header.key_id, &reference, other),
        })?;
        let key = DataKey::from_hex(header.key_id, header.algorithm, &hex).map_err(|_error| {
            DataKeyError::Missing {
                id: header.key_id,
                reference,
            }
        })?;
        same_algorithm(self.remember(key), *header)
    }

    /// The start-up check (design D7): reads the data key of every key ID that stored values use
    /// and opens up to 5 values of it, discarding unreadable key IDs listed in
    /// `dataKey.discardUnreadable`. Replicas check one after the other.
    pub async fn check(
        pool: &PgPool,
        store: &DefaultSecretStore,
        config: DataKeyConfig,
    ) -> Result<Self, DataKeyError> {
        if config.discard_unreadable.contains(&config.id) {
            return Err(DataKeyError::Refused(format!(
                "`dataKey.id` {} is listed in `dataKey.discardUnreadable`; a discarded key ID is \
                 never used again, set a new `dataKey.id`",
                config.id
            )));
        }
        let mut tx = pool.begin().await?;
        sqlx::query!("SELECT pg_advisory_xact_lock($1)", LOCK_KEY)
            .execute(&mut *tx)
            .await?;
        let found = key_ids_in_use(&mut tx).await?;
        let checked = Self::new(pool.clone(), store.clone(), config);
        if found.is_empty() {
            warn_while_listed(&checked.config);
            tx.commit().await?;
            return Ok(checked);
        }
        checked.check_algorithms(&found)?;
        let unreadable = checked.read_keys(&mut tx, &found).await?;
        checked.discard_or_refuse(&mut tx, &unreadable).await?;
        tx.commit().await?;
        warn_while_listed(&checked.config);
        Ok(checked)
    }

    fn cached(&self, id: KeyId) -> Option<Arc<DataKey>> {
        let keys = self.keys.lock().unwrap_or_else(PoisonError::into_inner);
        keys.get(&id).map(Arc::clone)
    }

    /// Keeps `key` unless another caller loaded its key ID first; returns the kept one.
    fn remember(&self, key: DataKey) -> Arc<DataKey> {
        let mut keys = self.keys.lock().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(keys.entry(key.id()).or_insert_with(|| Arc::new(key)))
    }

    /// One algorithm per key ID, and the configured key ID with the configured algorithm.
    fn check_algorithms(&self, found: &BTreeMap<KeyId, KeyIdUse>) -> Result<(), DataKeyError> {
        for (id, usage) in found {
            if usage.algorithms.len() > 1 {
                return Err(DataKeyError::Refused(format!(
                    "stored values use key ID {id} with more than one algorithm; a key ID has \
                     one algorithm, restore the values or discard key ID {id}"
                )));
            }
            if *id == self.config.id && !usage.algorithms.contains(&self.config.algorithm) {
                let used = usage
                    .algorithms
                    .iter()
                    .next()
                    .map_or("none", |a| a.as_str());
                return Err(DataKeyError::Refused(format!(
                    "`dataKey`: key ID {id} is used with {used}; a new algorithm needs a new \
                     `dataKey.id`"
                )));
            }
        }
        Ok(())
    }

    /// Reads and tests the key of every key ID in use. Returns the key IDs that cannot be read
    /// and why. A store error other than "not found" ends the check.
    async fn read_keys(
        &self,
        conn: &mut PgConnection,
        found: &BTreeMap<KeyId, KeyIdUse>,
    ) -> Result<Vec<Unreadable>, DataKeyError> {
        let mut unreadable = Vec::new();
        for (&id, usage) in found {
            let Some(&algorithm) = usage.algorithms.iter().next() else {
                continue;
            };
            let (store, reference) = self.store.data_key(id);
            let hex = match store.get(&reference).await {
                Ok(hex) => Some(hex),
                Err(SecretError::NotFound(_)) => None,
                Err(source) => return Err(store_error(id, &reference, source)),
            };
            let key = hex.and_then(|hex| DataKey::from_hex(id, algorithm, &hex).ok());
            let Some(key) = key else {
                unreadable.push(Unreadable {
                    id,
                    reference,
                    usage: usage.clone(),
                    reason: "its data key is missing or not a valid key",
                });
                continue;
            };
            if newest_values(conn, id)
                .await?
                .iter()
                .any(|v| v.opens_with(&key))
            {
                self.remember(key);
            } else {
                unreadable.push(Unreadable {
                    id,
                    reference,
                    usage: usage.clone(),
                    reason: "none of its newest values decrypts with its data key",
                });
            }
        }
        Ok(unreadable)
    }

    /// Discards the unreadable key IDs listed for it, refuses to start for the others.
    async fn discard_or_refuse(
        &self,
        conn: &mut PgConnection,
        unreadable: &[Unreadable],
    ) -> Result<(), DataKeyError> {
        let (listed, unlisted): (Vec<_>, Vec<_>) = unreadable
            .iter()
            .partition(|u| self.config.discard_unreadable.contains(&u.id));
        if !unlisted.is_empty() {
            let texts: Vec<String> = unlisted.iter().map(|u| u.refusal()).collect();
            return Err(DataKeyError::Refused(texts.join("\n")));
        }
        for u in listed {
            // The data key goes first: when this fails nothing has changed, and when the commit
            // fails afterwards the next start finds rows without a key and discards again.
            let (store, reference) = self.store.data_key(u.id);
            store
                .delete(&reference)
                .await
                .map_err(|source| store_error(u.id, &reference, source))?;
            let part = key_part(u.id);
            // The credential references go first: their grants and clients are the way to find
            // them, and the references stay when the clients go.
            let marked = sqlx::query_scalar!(
                "UPDATE credential_refs
                 SET authorization_needed_since = now(), authorization_needed_reason = 'key-discarded'
                 WHERE kind = 'oauth' AND authorization_needed_since IS NULL AND id IN (
                     SELECT credential_ref_id FROM oauth_clients
                     WHERE split_part(client_secret, '$', 3) = $1
                     UNION
                     SELECT c.credential_ref_id FROM oauth_grants g
                     JOIN oauth_clients c ON c.id = g.oauth_client_id
                     WHERE split_part(g.access_token, '$', 3) = $1)
                 RETURNING id",
                part
            )
            .fetch_all(&mut *conn)
            .await?;
            for credential in marked {
                crate::mcp_servers::touch_servers_of_credential(&mut *conn, credential).await?;
            }
            let clients = sqlx::query!(
                "DELETE FROM oauth_clients WHERE split_part(client_secret, '$', 3) = $1",
                part
            )
            .execute(&mut *conn)
            .await?
            .rows_affected();
            let grants = sqlx::query!(
                "DELETE FROM oauth_grants WHERE split_part(access_token, '$', 3) = $1",
                part
            )
            .execute(&mut *conn)
            .await?
            .rows_affected();
            tracing::warn!(
                key_id = u.id.get(),
                grants,
                clients,
                "discarded the OAuth grants and registered client secrets sealed with an unreadable data key"
            );
        }
        Ok(())
    }
}

/// The associated data parts of a grant: its OAuth client and subject.
pub(crate) fn grant_key(client: Uuid, subject: &str) -> [String; 2] {
    [client.to_string(), subject.to_owned()]
}

/// How a key ID is used: its algorithms, and how many grants and clients hold values sealed with
/// it.
#[derive(Debug, Clone, Default)]
struct KeyIdUse {
    algorithms: BTreeSet<Algorithm>,
    grants: i64,
    clients: i64,
}

/// A sealed value the start-up check may open.
struct Sample {
    table: &'static str,
    column: &'static str,
    key: Vec<String>,
    sealed: String,
    updated_at: jiff::Timestamp,
}

impl Sample {
    fn opens_with(&self, key: &DataKey) -> bool {
        let parts: Vec<&str> = self.key.iter().map(String::as_str).collect();
        let place = Place {
            table: self.table,
            key: &parts,
            column: self.column,
        };
        key.open(&place, &self.sealed).is_ok()
    }
}

/// A key ID whose values cannot be read.
struct Unreadable {
    id: KeyId,
    reference: SecretRef,
    usage: KeyIdUse,
    reason: &'static str,
}

impl Unreadable {
    fn refusal(&self) -> String {
        let Self {
            id,
            reference,
            usage,
            reason,
        } = self;
        format!(
            "data key {id} at `{reference}` cannot read the {} grant(s) and {} OAuth client(s) \
             sealed with it ({reason}). Restore the data key at that reference, or list key ID \
             {id} in `dataKey.discardUnreadable` and set a new `dataKey.id` to discard these values",
            usage.grants, usage.clients
        )
    }
}

/// `k=<id>`, the second header part as the database sees it (`split_part(value, '$', 3)`).
fn key_part(id: KeyId) -> String {
    format!("k={id}")
}

/// `key` when it has the algorithm of `header`, else [`SealError::WrongKey`].
fn same_algorithm(key: Arc<DataKey>, header: Header) -> Result<Arc<DataKey>, DataKeyError> {
    if key.algorithm() == header.algorithm {
        return Ok(key);
    }
    Err(SealError::WrongKey {
        key_id: key.id(),
        algorithm: key.algorithm(),
        found_id: header.key_id,
        found_algorithm: header.algorithm,
    }
    .into())
}

fn store_error(id: KeyId, reference: &SecretRef, source: SecretError) -> DataKeyError {
    DataKeyError::Store {
        id,
        reference: reference.clone(),
        source,
    }
}

/// Step 6 of the start-up check: the setting is not safe to leave in place.
fn warn_while_listed(config: &DataKeyConfig) {
    if config.discard_unreadable.is_empty() {
        return;
    }
    let ids: Vec<String> = config
        .discard_unreadable
        .iter()
        .map(ToString::to_string)
        .collect();
    tracing::warn!(
        key_ids = ids.join(", "),
        "`dataKey.discardUnreadable` is set: values of these key IDs are discarded without asking \
         if their data key is lost; remove the setting"
    );
}

/// Whether any stored sealed value uses key ID `id`.
async fn in_use(pool: &PgPool, id: KeyId) -> Result<bool, sqlx::Error> {
    let part = key_part(id);
    let row = sqlx::query!(
        r#"SELECT (EXISTS (SELECT 1 FROM oauth_grants WHERE split_part(access_token, '$', 3) = $1)
                 OR EXISTS (SELECT 1 FROM oauth_clients WHERE split_part(client_secret, '$', 3) = $1))
                AS "used!""#,
        part
    )
    .fetch_one(pool)
    .await?;
    Ok(row.used)
}

/// Algorithms and counts per key ID, over every sealed column (`refresh_token` shares the header
/// of `access_token` by constraint).
async fn key_ids_in_use(
    conn: &mut PgConnection,
) -> Result<BTreeMap<KeyId, KeyIdUse>, DataKeyError> {
    let grants = sqlx::query!(
        r#"SELECT split_part(access_token, '$', 2) AS "algorithm!",
                  split_part(access_token, '$', 3) AS "key!", count(*) AS "count!"
           FROM oauth_grants GROUP BY 1, 2"#
    )
    .fetch_all(&mut *conn)
    .await?;
    let clients = sqlx::query!(
        r#"SELECT split_part(client_secret, '$', 2) AS "algorithm!",
                  split_part(client_secret, '$', 3) AS "key!", count(*) AS "count!"
           FROM oauth_clients WHERE client_secret IS NOT NULL GROUP BY 1, 2"#
    )
    .fetch_all(&mut *conn)
    .await?;
    let mut found: BTreeMap<KeyId, KeyIdUse> = BTreeMap::new();
    let rows = grants
        .into_iter()
        .map(|r| (r.algorithm, r.key, r.count, true))
        .chain(
            clients
                .into_iter()
                .map(|r| (r.algorithm, r.key, r.count, false)),
        );
    for (algorithm, key, count, is_grant) in rows {
        let header = sealed::header_from_parts(&algorithm, &key)
            .map_err(|_error| DataKeyError::InvalidHeader)?;
        let entry = found.entry(header.key_id).or_default();
        entry.algorithms.insert(header.algorithm);
        if is_grant {
            entry.grants += count;
        } else {
            entry.clients += count;
        }
    }
    Ok(found)
}

/// The newest values of key ID `id` across the sealed columns, up to [`SAMPLE`].
async fn newest_values(conn: &mut PgConnection, id: KeyId) -> Result<Vec<Sample>, sqlx::Error> {
    let part = key_part(id);
    let grants = sqlx::query!(
        r#"SELECT oauth_client_id, subject, access_token, updated_at
           FROM oauth_grants WHERE split_part(access_token, '$', 3) = $1
           ORDER BY updated_at DESC LIMIT $2"#,
        part,
        SAMPLE
    )
    .fetch_all(&mut *conn)
    .await?;
    let clients = sqlx::query!(
        r#"SELECT id, client_secret AS "client_secret!", updated_at
           FROM oauth_clients WHERE split_part(client_secret, '$', 3) = $1
           ORDER BY updated_at DESC LIMIT $2"#,
        part,
        SAMPLE
    )
    .fetch_all(&mut *conn)
    .await?;
    let mut samples: Vec<Sample> = grants
        .into_iter()
        .map(|r| Sample {
            table: GRANT_TABLE,
            column: ACCESS_TOKEN,
            key: vec![r.oauth_client_id.to_string(), r.subject],
            sealed: r.access_token,
            updated_at: r.updated_at.to_jiff(),
        })
        .chain(clients.into_iter().map(|r| Sample {
            table: CLIENT_TABLE,
            column: CLIENT_SECRET,
            key: vec![r.id.to_string()],
            sealed: r.client_secret,
            updated_at: r.updated_at.to_jiff(),
        }))
        .collect();
    samples.sort_by_key(|s| std::cmp::Reverse(s.updated_at));
    samples.truncate(usize::try_from(SAMPLE).unwrap_or(usize::MAX));
    Ok(samples)
}

#[cfg(test)]
mod tests;
