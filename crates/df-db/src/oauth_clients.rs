//! OAuth clients: the registration of an `oauth` credential reference at an authorization server
//! (`specs/oauth-grants/spec.md`, design D1).
//!
//! A client secret an operator provides stays in the secret store (`client_secret_ref`); one
//! obtained by client registration is stored sealed (`client_secret`, design D2).

use df_core::SecretRef;
use df_core::sealed::{self, DataKey, Place, SealError};
use secrecy::SecretString;
use sqlx::{PgConnection, PgExecutor, PgPool};
use thiserror::Error;
use uuid::Uuid;

use crate::data_keys::{CLIENT_SECRET, CLIENT_TABLE, DataKeyError, DataKeys};

/// Why an OAuth client or grant could not be read or written. Never carries a token or a secret.
#[derive(Debug, Error)]
pub enum OAuthStoreError {
    #[error("database error: {0}")]
    Db(#[from] sqlx::Error),
    #[error("{0}")]
    Key(#[from] DataKeyError),
    #[error("{0}")]
    Seal(#[from] SealError),
    /// A stored value does not open: a wrong key, a value moved to another place, or damage.
    #[error("{what} does not decrypt")]
    Unreadable { what: String },
    /// A stored row does not map to its type.
    #[error("invalid OAuth data: {0}")]
    InvalidData(String),
    /// Waiting for the row lock of a grant timed out.
    #[error("timed out waiting for the lock of grant `{0}`")]
    LockTimeout(Uuid),
}

/// How the client authenticates at its token endpoint (RFC 6749 §2.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenEndpointAuth {
    /// No client secret: `client_id` in the body.
    None,
    /// HTTP Basic.
    Basic,
    /// `client_id` and `client_secret` in the body.
    Post,
}

impl TokenEndpointAuth {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Basic => "client_secret_basic",
            Self::Post => "client_secret_post",
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        [Self::None, Self::Basic, Self::Post]
            .into_iter()
            .find(|auth| auth.as_str() == name)
    }
}

/// The client secret of a new client.
pub enum ClientSecret {
    /// A public client.
    None,
    /// A secret an operator provides: its reference is stored, not its value.
    Reference(SecretRef),
    /// A secret obtained by client registration: stored sealed with the current data key.
    Registered(SecretString),
}

/// A client to store.
pub struct NewClient {
    pub credential_ref_id: Uuid,
    pub client_id: String,
    pub token_endpoint: String,
    /// RFC 8707 resource indicator.
    pub resource: Option<String>,
    pub scopes: Vec<String>,
    pub auth: TokenEndpointAuth,
    pub secret: ClientSecret,
}

impl NewClient {
    /// A public client: no client secret, no resource, no scopes.
    pub fn public(credential_ref_id: Uuid, client_id: &str, token_endpoint: &str) -> Self {
        Self {
            credential_ref_id,
            client_id: client_id.to_owned(),
            token_endpoint: token_endpoint.to_owned(),
            resource: None,
            scopes: Vec::new(),
            auth: TokenEndpointAuth::None,
            secret: ClientSecret::None,
        }
    }
}

/// The client secret as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoredSecret {
    None,
    Reference(SecretRef),
    /// The sealed value; [`open_secret`] decrypts it.
    Registered(String),
}

/// A stored OAuth client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Client {
    pub id: Uuid,
    pub credential_ref_id: Uuid,
    pub client_id: String,
    pub token_endpoint: String,
    pub resource: Option<String>,
    pub scopes: Vec<String>,
    pub auth: TokenEndpointAuth,
    pub secret: StoredSecret,
}

struct ClientRow {
    id: Uuid,
    credential_ref_id: Uuid,
    client_id: String,
    token_endpoint: String,
    resource: Option<String>,
    scopes: Vec<String>,
    token_endpoint_auth: String,
    client_secret_ref: Option<String>,
    client_secret: Option<String>,
}

impl TryFrom<ClientRow> for Client {
    type Error = OAuthStoreError;

    fn try_from(row: ClientRow) -> Result<Self, OAuthStoreError> {
        let id = row.id;
        let invalid =
            |what: &str| OAuthStoreError::InvalidData(format!("{what} of OAuth client `{id}`"));
        let auth = TokenEndpointAuth::from_name(&row.token_endpoint_auth)
            .ok_or_else(|| invalid("authentication method"))?;
        let secret = match (row.client_secret_ref, row.client_secret) {
            (None, None) => StoredSecret::None,
            (Some(reference), None) => StoredSecret::Reference(
                SecretRef::parse(&reference)
                    .map_err(|_error| invalid("client secret reference"))?,
            ),
            (None, Some(sealed)) => StoredSecret::Registered(sealed),
            (Some(_), Some(_)) => return Err(invalid("client secret")),
        };
        Ok(Self {
            id,
            credential_ref_id: row.credential_ref_id,
            client_id: row.client_id,
            token_endpoint: row.token_endpoint,
            resource: row.resource,
            scopes: row.scopes,
            auth,
            secret,
        })
    }
}

/// Runs `f` with the place of the registered client secret of client `id`.
fn with_secret_place<T>(id: Uuid, f: impl FnOnce(&Place<'_>) -> T) -> T {
    let id = id.to_string();
    f(&Place {
        table: CLIENT_TABLE,
        key: &[&id],
        column: CLIENT_SECRET,
    })
}

/// Seals the registered client secret of client `id`.
fn seal_secret(key: &DataKey, id: Uuid, secret: &SecretString) -> Result<String, SealError> {
    with_secret_place(id, |place| key.seal(place, secret))
}

/// Opens the registered client secret of client `id`.
fn open_sealed_secret(key: &DataKey, id: Uuid, sealed: &str) -> Result<SecretString, SealError> {
    with_secret_place(id, |place| key.open(place, sealed))
}

/// Stores a client. A registered client secret is sealed with the current data key. The database
/// refuses a client whose authentication does not match its client secret, and a client on a
/// credential reference that is not of kind `oauth`.
pub async fn create(
    executor: impl PgExecutor<'_>,
    keys: &DataKeys,
    client: &NewClient,
) -> Result<Client, OAuthStoreError> {
    let id = Uuid::now_v7();
    let (reference, sealed) = match &client.secret {
        ClientSecret::None => (None, None),
        ClientSecret::Reference(reference) => (Some(reference.as_str()), None),
        ClientSecret::Registered(secret) => {
            let key = keys.current().await?;
            (None, Some(seal_secret(&key, id, secret)?))
        }
    };
    let row = sqlx::query_as!(
        ClientRow,
        r#"INSERT INTO oauth_clients (id, credential_ref_id, client_id, token_endpoint, resource,
                                      scopes, token_endpoint_auth, client_secret_ref, client_secret)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
           RETURNING id AS "id!", credential_ref_id AS "credential_ref_id!", client_id AS "client_id!",
                     token_endpoint AS "token_endpoint!", resource, scopes AS "scopes!",
                     token_endpoint_auth AS "token_endpoint_auth!", client_secret_ref, client_secret"#,
        id,
        client.credential_ref_id,
        client.client_id,
        client.token_endpoint,
        client.resource,
        &client.scopes,
        client.auth.as_str(),
        reference,
        sealed
    )
    .fetch_one(executor)
    .await?;
    row.try_into()
}

/// The client `id`.
pub async fn get(
    executor: impl PgExecutor<'_>,
    id: Uuid,
) -> Result<Option<Client>, OAuthStoreError> {
    sqlx::query_as!(
        ClientRow,
        "SELECT id, credential_ref_id, client_id, token_endpoint, resource, scopes,
                token_endpoint_auth, client_secret_ref, client_secret
         FROM oauth_clients WHERE id = $1",
        id
    )
    .fetch_optional(executor)
    .await?
    .map(Client::try_from)
    .transpose()
}

/// The client of `oauth` credential reference `credential_ref_id`; `None` while it is not
/// connected.
pub async fn get_by_credential(
    executor: impl PgExecutor<'_>,
    credential_ref_id: Uuid,
) -> Result<Option<Client>, OAuthStoreError> {
    sqlx::query_as!(
        ClientRow,
        "SELECT id, credential_ref_id, client_id, token_endpoint, resource, scopes,
                token_endpoint_auth, client_secret_ref, client_secret
         FROM oauth_clients WHERE credential_ref_id = $1",
        credential_ref_id
    )
    .fetch_optional(executor)
    .await?
    .map(Client::try_from)
    .transpose()
}

/// The registered client secret of `client`, decrypted; `None` for a client without one or with a
/// secret reference.
pub async fn open_secret(
    keys: &DataKeys,
    client: &Client,
) -> Result<Option<SecretString>, OAuthStoreError> {
    let StoredSecret::Registered(sealed) = &client.secret else {
        return Ok(None);
    };
    let key = keys.for_header(&sealed::header(sealed)?).await?;
    open_sealed_secret(&key, client.id, sealed)
        .map(Some)
        .map_err(|_error| OAuthStoreError::Unreadable {
            what: format!("the client secret of OAuth client `{}`", client.id),
        })
}

/// Seals the registered client secret of client `id` again with the current data key when it uses
/// another one (design D4: rows move to the current key when written). Returns whether it moved.
/// Locks the client row until the transaction ends.
pub async fn reseal_client_secret(
    conn: &mut PgConnection,
    keys: &DataKeys,
    id: Uuid,
) -> Result<bool, OAuthStoreError> {
    let Some(row) = sqlx::query!(
        "SELECT client_secret FROM oauth_clients WHERE id = $1 FOR UPDATE",
        id
    )
    .fetch_optional(&mut *conn)
    .await?
    else {
        return Ok(false);
    };
    let Some(sealed) = row.client_secret else {
        return Ok(false);
    };
    let current = keys.current().await?;
    let header = sealed::header(&sealed)?;
    if header.key_id == current.id() && header.algorithm == current.algorithm() {
        return Ok(false);
    }
    let old = keys.for_header(&header).await?;
    let secret =
        open_sealed_secret(&old, id, &sealed).map_err(|_error| OAuthStoreError::Unreadable {
            what: format!("the client secret of OAuth client `{id}`"),
        })?;
    let resealed = seal_secret(&current, id, &secret)?;
    sqlx::query!(
        "UPDATE oauth_clients SET client_secret = $2, updated_at = now() WHERE id = $1",
        id,
        resealed
    )
    .execute(&mut *conn)
    .await?;
    Ok(true)
}

/// Deletes client `id` and, by cascade, its grants.
pub async fn delete(executor: impl PgExecutor<'_>, id: Uuid) -> Result<bool, sqlx::Error> {
    let result = sqlx::query!("DELETE FROM oauth_clients WHERE id = $1", id)
        .execute(executor)
        .await?;
    Ok(result.rows_affected() > 0)
}

/// What the credentials list shows of a client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientSummary {
    pub credential_ref_id: Uuid,
    pub resource: Option<String>,
    pub token_endpoint: String,
}

/// The summary of every client, for the credentials list.
pub async fn summaries(pool: &PgPool) -> Result<Vec<ClientSummary>, sqlx::Error> {
    let rows =
        sqlx::query!("SELECT credential_ref_id, resource, token_endpoint FROM oauth_clients")
            .fetch_all(pool)
            .await?;
    Ok(rows
        .into_iter()
        .map(|r| ClientSummary {
            credential_ref_id: r.credential_ref_id,
            resource: r.resource,
            token_endpoint: r.token_endpoint,
        })
        .collect())
}

#[cfg(test)]
mod schema_tests;
#[cfg(test)]
mod tests;
