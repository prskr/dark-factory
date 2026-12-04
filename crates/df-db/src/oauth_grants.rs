//! OAuth grants: the access and refresh token Dark Factory obtained for one OAuth client and
//! subject, stored sealed (`specs/oauth-grants/spec.md`, design D1 to D3).
//!
//! A grant is bound to `(oauth_client_id, subject)`, not to its row ID: storing it again for the
//! same pair replaces the tokens and keeps the ID.

use std::time::Duration;

use df_core::renewal::{SWEEP_MAX_MARGIN, is_due_for_sweep};
use df_core::sealed::{self, DataKey, Place};
use jiff::Timestamp;
use jiff_sqlx::ToSqlx;
use secrecy::SecretString;
use sqlx::error::DatabaseError;
use sqlx::{PgConnection, PgExecutor, PgPool};
use uuid::Uuid;

use crate::data_keys::{ACCESS_TOKEN, DataKeys, GRANT_TABLE, REFRESH_TOKEN, grant_key};
use crate::oauth_clients::OAuthStoreError;

/// `expires_at` of a token without a known lifetime: it is never due.
pub const NO_EXPIRY: Timestamp = Timestamp::constant(253_370_764_800, 0); // 9999-01-01T00:00:00Z

/// PostgreSQL's `lock_not_available`.
const LOCK_NOT_AVAILABLE: &str = "55P03";

/// The tokens of a grant, as the token endpoint returned them.
#[derive(Debug, Clone)]
pub struct TokenSet {
    pub access_token: SecretString,
    pub refresh_token: Option<SecretString>,
    pub obtained_at: Timestamp,
    /// [`NO_EXPIRY`] when the server named no lifetime.
    pub expires_at: Timestamp,
    pub scopes: Vec<String>,
}

/// A stored grant with its tokens decrypted.
#[derive(Debug, Clone)]
pub struct Grant {
    pub id: Uuid,
    pub oauth_client_id: Uuid,
    pub subject: String,
    pub tokens: TokenSet,
}

struct GrantRow {
    id: Uuid,
    oauth_client_id: Uuid,
    subject: String,
    access_token: String,
    refresh_token: Option<String>,
    obtained_at: Timestamp,
    expires_at: Timestamp,
    scopes: Vec<String>,
}

fn place<'a>(key: &'a [&'a str], column: &'a str) -> Place<'a> {
    Place {
        table: GRANT_TABLE,
        key,
        column,
    }
}

/// Stores a grant for `client` and `subject`; one that exists keeps its ID and gets the new
/// tokens. Both tokens are sealed with the current data key. Returns the grant ID.
pub async fn store(
    conn: &mut PgConnection,
    keys: &DataKeys,
    client: Uuid,
    subject: &str,
    tokens: &TokenSet,
) -> Result<Uuid, OAuthStoreError> {
    let key = keys.current().await?;
    let (access_token, refresh_token) = seal_tokens(&key, client, subject, tokens)?;
    let row = sqlx::query!(
        r#"INSERT INTO oauth_grants (id, oauth_client_id, subject, access_token, refresh_token,
                                     obtained_at, expires_at, scopes)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
           ON CONFLICT (oauth_client_id, subject) DO UPDATE
           SET access_token = EXCLUDED.access_token, refresh_token = EXCLUDED.refresh_token,
               obtained_at = EXCLUDED.obtained_at, expires_at = EXCLUDED.expires_at,
               scopes = EXCLUDED.scopes, updated_at = now()
           RETURNING id"#,
        Uuid::now_v7(),
        client,
        subject,
        access_token,
        refresh_token,
        tokens.obtained_at.to_sqlx(),
        tokens.expires_at.to_sqlx(),
        &tokens.scopes
    )
    .fetch_one(&mut *conn)
    .await?;
    Ok(row.id)
}

/// Both tokens of a grant sealed for their place with `key`.
fn seal_tokens(
    key: &DataKey,
    client: Uuid,
    subject: &str,
    tokens: &TokenSet,
) -> Result<(String, Option<String>), OAuthStoreError> {
    let parts = grant_key(client, subject);
    let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
    let access = key.seal(&place(&parts, ACCESS_TOKEN), &tokens.access_token)?;
    let refresh = tokens
        .refresh_token
        .as_ref()
        .map(|token| key.seal(&place(&parts, REFRESH_TOKEN), token))
        .transpose()?;
    Ok((access, refresh))
}

/// The ID of the grant of `client` for `subject`.
pub async fn find(
    executor: impl PgExecutor<'_>,
    client: Uuid,
    subject: &str,
) -> Result<Option<Uuid>, sqlx::Error> {
    let row = sqlx::query!(
        "SELECT id FROM oauth_grants WHERE oauth_client_id = $1 AND subject = $2",
        client,
        subject
    )
    .fetch_optional(executor)
    .await?;
    Ok(row.map(|r| r.id))
}

/// The grant `id` with its tokens decrypted by the data key their header names. A value that does
/// not open is [`OAuthStoreError::Unreadable`].
pub async fn get(
    executor: impl PgExecutor<'_>,
    keys: &DataKeys,
    id: Uuid,
) -> Result<Option<Grant>, OAuthStoreError> {
    let row = sqlx::query_as!(
        GrantRow,
        "SELECT id, oauth_client_id, subject, access_token, refresh_token, obtained_at, expires_at,
                scopes
         FROM oauth_grants WHERE id = $1",
        id
    )
    .fetch_optional(executor)
    .await?;
    match row {
        Some(row) => open(keys, row).await.map(Some),
        None => Ok(None),
    }
}

/// Like [`get`], and locks the row until the transaction ends. The wait is bounded by
/// `lock_timeout` ([`OAuthStoreError::LockTimeout`]); the transaction is unusable after that.
pub async fn lock_for_refresh(
    conn: &mut PgConnection,
    keys: &DataKeys,
    id: Uuid,
    lock_timeout: Duration,
) -> Result<Option<Grant>, OAuthStoreError> {
    let lock_timeout = format!("{}ms", lock_timeout.as_millis());
    sqlx::query!("SELECT set_config('lock_timeout', $1, true)", lock_timeout)
        .fetch_one(&mut *conn)
        .await?;
    let locked = sqlx::query!("SELECT id FROM oauth_grants WHERE id = $1 FOR UPDATE", id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(
            |error| match error.as_database_error().and_then(DatabaseError::code) {
                Some(code) if code == LOCK_NOT_AVAILABLE => OAuthStoreError::LockTimeout(id),
                _ => OAuthStoreError::Db(error),
            },
        )?;
    match locked {
        Some(_row) => get(&mut *conn, keys, id).await,
        None => Ok(None),
    }
}

async fn open(keys: &DataKeys, row: GrantRow) -> Result<Grant, OAuthStoreError> {
    let unreadable = || OAuthStoreError::Unreadable {
        what: format!("grant `{}`", row.id),
    };
    let key = keys.for_header(&sealed::header(&row.access_token)?).await?;
    let parts = grant_key(row.oauth_client_id, &row.subject);
    let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
    let access_token = key
        .open(&place(&parts, ACCESS_TOKEN), &row.access_token)
        .map_err(|_error| unreadable())?;
    let refresh_token = row
        .refresh_token
        .as_deref()
        .map(|sealed| key.open(&place(&parts, REFRESH_TOKEN), sealed))
        .transpose()
        .map_err(|_error| unreadable())?;
    Ok(Grant {
        id: row.id,
        oauth_client_id: row.oauth_client_id,
        subject: row.subject,
        tokens: TokenSet {
            access_token,
            refresh_token,
            obtained_at: row.obtained_at,
            expires_at: row.expires_at,
            scopes: row.scopes,
        },
    })
}

/// Replaces the tokens of `grant` after a refresh, sealed with the current data key (the grant
/// moves to it).
pub async fn update_refreshed(
    conn: &mut PgConnection,
    keys: &DataKeys,
    grant: &Grant,
    tokens: &TokenSet,
) -> Result<(), OAuthStoreError> {
    let key = keys.current().await?;
    let (access_token, refresh_token) =
        seal_tokens(&key, grant.oauth_client_id, &grant.subject, tokens)?;
    sqlx::query!(
        "UPDATE oauth_grants
         SET access_token = $2, refresh_token = $3, obtained_at = $4, expires_at = $5,
             scopes = $6, updated_at = now()
         WHERE id = $1",
        grant.id,
        access_token,
        refresh_token,
        tokens.obtained_at.to_sqlx(),
        tokens.expires_at.to_sqlx(),
        &tokens.scopes
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// The first `limit` grants with a refresh token that are due for the sweep at `now`
/// ([`df_core::renewal::is_due_for_sweep`], design D9), the earliest expiry first. The query
/// selects the grants that expire within the longest sweep margin, the rule picks the due ones:
/// it is written once, in Rust. A token without expiry is never selected.
pub async fn refresh_due(
    pool: &PgPool,
    now: Timestamp,
    limit: usize,
) -> Result<Vec<Uuid>, sqlx::Error> {
    let rows = sqlx::query!(
        "SELECT id, obtained_at, expires_at FROM oauth_grants
         WHERE refresh_token IS NOT NULL
           AND expires_at <= $1::timestamptz + $2::bigint * interval '1 second'
         ORDER BY expires_at",
        now.to_sqlx(),
        SWEEP_MAX_MARGIN.as_secs()
    )
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .filter(|r| is_due_for_sweep(r.obtained_at.to_jiff(), r.expires_at.to_jiff(), now))
        .take(limit)
        .map(|r| r.id)
        .collect())
}

/// Sets the account the grant acts as (the login the forge reports); not a secret. `None` clears
/// it.
pub async fn set_account(
    conn: &mut PgConnection,
    id: Uuid,
    account: Option<&str>,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "UPDATE oauth_grants SET account = $2 WHERE id = $1",
        id,
        account
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Deletes grant `id`.
pub async fn delete(executor: impl PgExecutor<'_>, id: Uuid) -> Result<bool, sqlx::Error> {
    let result = sqlx::query!("DELETE FROM oauth_grants WHERE id = $1", id)
        .execute(executor)
        .await?;
    Ok(result.rows_affected() > 0)
}

#[cfg(test)]
mod tests;
