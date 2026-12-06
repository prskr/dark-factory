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
    #[error(transparent)]
    Db(#[from] crate::pool::DbError),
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

impl From<sqlx::Error> for OAuthStoreError {
    fn from(error: sqlx::Error) -> Self {
        Self::Db(error.into())
    }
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
        self.with_secret()
            .map_or("none", df_core::oauth_connect::SecretAuth::as_str)
    }

    pub fn from_name(name: &str) -> Option<Self> {
        [Self::None, Self::Basic, Self::Post]
            .into_iter()
            .find(|auth| auth.as_str() == name)
    }

    /// The authentication with a client secret; `None` for a public client.
    pub fn with_secret(self) -> Option<df_core::oauth_connect::SecretAuth> {
        match self {
            Self::None => None,
            Self::Basic => Some(df_core::oauth_connect::SecretAuth::Basic),
            Self::Post => Some(df_core::oauth_connect::SecretAuth::Post),
        }
    }
}

impl From<df_core::oauth_connect::SecretAuth> for TokenEndpointAuth {
    fn from(auth: df_core::oauth_connect::SecretAuth) -> Self {
        match auth {
            df_core::oauth_connect::SecretAuth::Basic => Self::Basic,
            df_core::oauth_connect::SecretAuth::Post => Self::Post,
        }
    }
}

/// How the client obtains tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrantType {
    /// A person signs in (`authorization_code`, refreshed with a refresh token).
    AuthorizationCode,
    /// A machine client without sign-in (`client_credentials`, RFC 6749 §4.4).
    ClientCredentials,
}

impl GrantType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AuthorizationCode => "authorization_code",
            Self::ClientCredentials => "client_credentials",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        [Self::AuthorizationCode, Self::ClientCredentials]
            .into_iter()
            .find(|grant| grant.as_str() == name)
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
    /// The authorization server the client is registered at (RFC 8414 `issuer`).
    pub issuer: String,
    /// `None` for client credentials.
    pub authorization_endpoint: Option<String>,
    pub token_endpoint: String,
    /// RFC 8707 resource indicator.
    pub resource: Option<String>,
    pub scopes: Vec<String>,
    pub auth: TokenEndpointAuth,
    pub secret: ClientSecret,
    pub grant_type: GrantType,
    /// The control plane refuses private addresses for every request it makes for this client.
    pub block_private_addresses: bool,
}

impl NewClient {
    /// A public client: no client secret, no resource, no scopes.
    pub fn public(credential_ref_id: Uuid, client_id: &str, issuer: &str) -> Self {
        Self {
            credential_ref_id,
            client_id: client_id.to_owned(),
            issuer: issuer.to_owned(),
            authorization_endpoint: Some(format!("{issuer}/authorize")),
            token_endpoint: format!("{issuer}/token"),
            resource: None,
            scopes: Vec::new(),
            auth: TokenEndpointAuth::None,
            secret: ClientSecret::None,
            grant_type: GrantType::AuthorizationCode,
            block_private_addresses: false,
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
    /// As the authorization server wrote it, a trailing `/` included.
    pub issuer: String,
    /// `None` for client credentials.
    pub authorization_endpoint: Option<String>,
    pub token_endpoint: String,
    pub resource: Option<String>,
    pub scopes: Vec<String>,
    pub auth: TokenEndpointAuth,
    pub secret: StoredSecret,
    pub grant_type: GrantType,
    pub block_private_addresses: bool,
    /// Bumped by a disconnect and by an issuer or client ID change; a connect stores its grant
    /// only while it is unchanged since the connect started.
    pub generation: i64,
}

impl Client {
    /// The client of an MCP server OAuth credential reference: it has the resource of its server
    /// (a Forgejo application has none).
    pub fn is_mcp_server_oauth(&self) -> bool {
        self.resource.is_some()
    }

    /// The values the authorization URL of this client is built from.
    pub fn start_request(&self) -> df_core::oauth_connect::StartRequest<'_> {
        df_core::oauth_connect::StartRequest {
            credential_id: self.credential_ref_id,
            client_id: &self.client_id,
            issuer: &self.issuer,
            authorization_endpoint: self.authorization_endpoint.as_deref(),
            scopes: &self.scopes,
            resource: self.resource.as_deref(),
            generation: self.generation,
        }
    }
}

struct ClientRow {
    id: Uuid,
    credential_ref_id: Uuid,
    client_id: String,
    issuer: String,
    authorization_endpoint: Option<String>,
    generation: i64,
    token_endpoint: String,
    resource: Option<String>,
    scopes: Vec<String>,
    token_endpoint_auth: String,
    client_secret_ref: Option<String>,
    client_secret: Option<String>,
    grant_type: String,
    block_private_addresses: bool,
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
            issuer: row.issuer,
            authorization_endpoint: row.authorization_endpoint,
            grant_type: GrantType::from_name(&row.grant_type)
                .ok_or_else(|| invalid("grant type"))?,
            block_private_addresses: row.block_private_addresses,
            token_endpoint: row.token_endpoint,
            resource: row.resource,
            scopes: row.scopes,
            auth,
            secret,
            generation: row.generation,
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
    let sealed = match &client.secret {
        ClientSecret::Registered(secret) => {
            let key = keys.current().await?;
            Some(seal_secret(&key, id, secret)?)
        }
        ClientSecret::None | ClientSecret::Reference(_) => None,
    };
    insert(executor, id, client, sealed).await
}

/// Like [`create`] for a client without a registered client secret, so no data key is needed.
pub async fn create_unsealed(
    executor: impl PgExecutor<'_>,
    client: &NewClient,
) -> Result<Client, OAuthStoreError> {
    if matches!(client.secret, ClientSecret::Registered(_)) {
        return Err(OAuthStoreError::InvalidData(
            "a registered client secret needs a data key".into(),
        ));
    }
    insert(executor, Uuid::now_v7(), client, None).await
}

async fn insert(
    executor: impl PgExecutor<'_>,
    id: Uuid,
    client: &NewClient,
    sealed: Option<String>,
) -> Result<Client, OAuthStoreError> {
    let reference = match &client.secret {
        ClientSecret::Reference(reference) => Some(reference.as_str()),
        ClientSecret::None | ClientSecret::Registered(_) => None,
    };
    let row = sqlx::query_as!(
        ClientRow,
        r#"INSERT INTO oauth_clients (id, credential_ref_id, client_id, issuer, authorization_endpoint,
                                      token_endpoint, resource, scopes, token_endpoint_auth,
                                      client_secret_ref, client_secret, grant_type,
                                      block_private_addresses)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)
           RETURNING id AS "id!", credential_ref_id AS "credential_ref_id!", client_id AS "client_id!",
                     issuer AS "issuer!", authorization_endpoint,
                     generation AS "generation!",
                     token_endpoint AS "token_endpoint!", resource, scopes AS "scopes!",
                     token_endpoint_auth AS "token_endpoint_auth!", client_secret_ref, client_secret,
                     grant_type AS "grant_type!",
                     block_private_addresses AS "block_private_addresses!""#,
        id,
        client.credential_ref_id,
        client.client_id,
        client.issuer,
        client.authorization_endpoint,
        client.token_endpoint,
        client.resource,
        &client.scopes,
        client.auth.as_str(),
        reference,
        sealed,
        client.grant_type.as_str(),
        client.block_private_addresses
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
        "SELECT id, credential_ref_id, client_id, issuer, authorization_endpoint, generation,
                token_endpoint, resource, scopes, token_endpoint_auth, client_secret_ref,
                client_secret, grant_type, block_private_addresses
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
        "SELECT id, credential_ref_id, client_id, issuer, authorization_endpoint, generation,
                token_endpoint, resource, scopes, token_endpoint_auth, client_secret_ref,
                client_secret, grant_type, block_private_addresses
         FROM oauth_clients WHERE credential_ref_id = $1",
        credential_ref_id
    )
    .fetch_optional(executor)
    .await?
    .map(Client::try_from)
    .transpose()
}

/// Like [`get_by_credential`], and locks the row until the transaction ends: the connect, the
/// disconnect and the credential save serialize on it (design D3 step 9).
pub async fn lock_by_credential(
    conn: &mut PgConnection,
    credential_ref_id: Uuid,
) -> Result<Option<Client>, OAuthStoreError> {
    sqlx::query_as!(
        ClientRow,
        "SELECT id, credential_ref_id, client_id, issuer, authorization_endpoint, generation,
                token_endpoint, resource, scopes, token_endpoint_auth, client_secret_ref,
                client_secret, grant_type, block_private_addresses
         FROM oauth_clients WHERE credential_ref_id = $1 FOR UPDATE",
        credential_ref_id
    )
    .fetch_optional(&mut *conn)
    .await?
    .map(Client::try_from)
    .transpose()
}

/// Replaces the registration of client `id` (everything but the registered client secret, which
/// stays) with `client`, whose secret is a reference or none. The caller holds the row lock
/// ([`lock_by_credential`]).
pub async fn update_unsealed(
    conn: &mut PgConnection,
    id: Uuid,
    client: &NewClient,
) -> Result<(), OAuthStoreError> {
    let reference = match &client.secret {
        ClientSecret::Reference(reference) => Some(reference.as_str()),
        ClientSecret::None => None,
        ClientSecret::Registered(_) => {
            return Err(OAuthStoreError::InvalidData(
                "a registered client secret needs a data key".into(),
            ));
        }
    };
    sqlx::query!(
        "UPDATE oauth_clients
         SET client_id = $2, issuer = $3, authorization_endpoint = $4, token_endpoint = $5,
             resource = $6, scopes = $7, token_endpoint_auth = $8, client_secret_ref = $9,
             grant_type = $10, block_private_addresses = $11, updated_at = now()
         WHERE id = $1",
        id,
        client.client_id,
        client.issuer,
        client.authorization_endpoint,
        client.token_endpoint,
        client.resource,
        &client.scopes,
        client.auth.as_str(),
        reference,
        client.grant_type.as_str(),
        client.block_private_addresses
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Replaces the registration of client `id` with `client`, secret included: a registered client
/// secret is sealed with the current data key, a reference or none clears the sealed one. The
/// caller holds the row lock ([`lock_by_credential`]).
pub async fn update(
    conn: &mut PgConnection,
    keys: &DataKeys,
    id: Uuid,
    client: &NewClient,
) -> Result<(), OAuthStoreError> {
    let sealed = match &client.secret {
        ClientSecret::Registered(secret) => {
            Some(seal_secret(keys.current().await?.as_ref(), id, secret)?)
        }
        ClientSecret::None | ClientSecret::Reference(_) => None,
    };
    let reference = match &client.secret {
        ClientSecret::Reference(reference) => Some(reference.as_str()),
        ClientSecret::None | ClientSecret::Registered(_) => None,
    };
    sqlx::query!(
        "UPDATE oauth_clients
         SET client_id = $2, issuer = $3, authorization_endpoint = $4, token_endpoint = $5,
             resource = $6, scopes = $7, token_endpoint_auth = $8, client_secret_ref = $9,
             client_secret = $10, grant_type = $11, block_private_addresses = $12,
             updated_at = now()
         WHERE id = $1",
        id,
        client.client_id,
        client.issuer,
        client.authorization_endpoint,
        client.token_endpoint,
        client.resource,
        &client.scopes,
        client.auth.as_str(),
        reference,
        sealed,
        client.grant_type.as_str(),
        client.block_private_addresses
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Deletes the grants of client `id` and bumps its generation, so a connect that started earlier
/// cannot store its grant. The caller holds the row lock ([`lock_by_credential`]).
pub async fn forget_grants(conn: &mut PgConnection, id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query!("DELETE FROM oauth_grants WHERE oauth_client_id = $1", id)
        .execute(&mut *conn)
        .await?;
    sqlx::query!(
        "UPDATE oauth_clients SET generation = generation + 1, updated_at = now() WHERE id = $1",
        id
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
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
