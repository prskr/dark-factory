//! The OAuth credential reference an MCP server owns: an `oauth` reference whose client has a
//! resource (`mcp-oauth-server-form`, design D2, D3 step 4 and D4). Discovery and registration
//! happen before, in `df-orchestrator`; the server save in [`crate::mcp_servers`] stores the result
//! in its transaction through [`write_owned`].

use df_core::SecretRef;
use secrecy::SecretString;
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use super::oauth::clear_authorization_needed;
use crate::data_keys::DataKeys;
use crate::mcp_servers::McpServerConflict;
use crate::oauth_clients::{
    self, Client, ClientSecret, GrantType, NewClient, StoredSecret, TokenEndpointAuth,
};
use crate::oauth_grants::{self, TokenSet};
use crate::pool::DbError;

/// What a save does with the client secret.
pub enum McpClientSecret {
    /// Keep the stored secret or reference (an edit that did not touch the client).
    Unchanged,
    /// A public client.
    None,
    /// A secret an operator provides, stored as its reference.
    Reference(SecretRef),
    /// A secret from client registration, sealed.
    Registered(SecretString),
}

/// Fields of the OAuth client of an MCP server, after discovery and registration.
pub struct McpOAuthInput {
    /// The protected resource, as the server wrote it.
    pub resource: String,
    pub issuer: String,
    /// `None` for client credentials.
    pub authorization_endpoint: Option<String>,
    pub token_endpoint: String,
    pub client_id: String,
    pub scopes: Vec<String>,
    pub grant_type: GrantType,
    pub auth: TokenEndpointAuth,
    pub secret: McpClientSecret,
    /// The inverse of the server's "Private network" switch.
    pub block_private_addresses: bool,
    /// Dark Factory registered the client (RFC 7591) instead of the person entering it.
    pub registered_automatically: bool,
}

/// The owned credential reference of an MCP server save.
pub struct OwnedOAuth<'a> {
    /// The ID of the reference to create when the server owns none yet: the one the form showed
    /// in its redirect URI and registered the client with.
    pub new_credential_id: Uuid,
    pub client: McpOAuthInput,
    /// `generation` of the owned client the save was decided on, `None` when there was none: a
    /// client that changed since aborts the save.
    pub expected_generation: Option<i64>,
    /// The first token of a client credentials client.
    pub tokens: Option<&'a TokenSet>,
}

/// The name of the credential reference MCP server `server` owns.
pub fn owned_credential_name(server: &str) -> String {
    format!("{server}-oauth")
}

fn new_client(
    input: McpOAuthInput,
    credential_ref_id: Uuid,
    before: Option<&Client>,
) -> Result<NewClient, DbError> {
    let secret = match (input.secret, before.map(|c| &c.secret)) {
        (McpClientSecret::Reference(reference), _) => ClientSecret::Reference(reference),
        (McpClientSecret::Registered(secret), _) => ClientSecret::Registered(secret),
        (McpClientSecret::None, _) => ClientSecret::None,
        (McpClientSecret::Unchanged, Some(StoredSecret::Reference(reference))) => {
            ClientSecret::Reference(reference.clone())
        }
        // A sealed secret stays through `update_unsealed`; the placeholder is never written.
        (McpClientSecret::Unchanged, Some(StoredSecret::None | StoredSecret::Registered(_))) => {
            ClientSecret::None
        }
        (McpClientSecret::Unchanged, None) => {
            return Err(DbError::InvalidData(
                "a new client needs its client secret".into(),
            ));
        }
    };
    Ok(NewClient {
        credential_ref_id,
        client_id: input.client_id,
        issuer: input.issuer,
        authorization_endpoint: input.authorization_endpoint,
        token_endpoint: input.token_endpoint,
        resource: Some(input.resource),
        scopes: input.scopes,
        auth: input.auth,
        secret,
        grant_type: input.grant_type,
        block_private_addresses: input.block_private_addresses,
    })
}

/// The same client, as far as a grant is concerned: another secret reference, authentication
/// method or "Private network" keeps it.
fn same_client(before: &Client, new: &NewClient) -> bool {
    before.client_id == new.client_id
        && before.issuer == new.issuer
        && before.authorization_endpoint == new.authorization_endpoint
        && before.token_endpoint == new.token_endpoint
        && before.resource == new.resource
        && before.scopes == new.scopes
        && before.grant_type == new.grant_type
}

pub(crate) fn changed_meanwhile() -> DbError {
    DbError::McpServer(McpServerConflict::Changed(
        "The MCP server changed meanwhile. Save again.".into(),
    ))
}

/// Writes the owned credential reference `name` and its client in the server's transaction:
/// `existing` is the reference the server already owns (its row is locked by the caller), `None`
/// creates it with `owned.new_credential_id`. Returns the reference's ID.
pub(crate) async fn write_owned(
    tx: &mut Transaction<'_, Postgres>,
    keys: &DataKeys,
    name: &str,
    existing: Option<Uuid>,
    owned: OwnedOAuth<'_>,
) -> Result<Uuid, DbError> {
    let OwnedOAuth {
        new_credential_id,
        client: input,
        expected_generation,
        tokens,
    } = owned;
    let credential_id = existing.unwrap_or(new_credential_id);
    let registered_automatically = input.registered_automatically;
    let keeps_secret = matches!(input.secret, McpClientSecret::Unchanged);
    let before = match existing {
        Some(id) => oauth_clients::lock_by_credential(tx, id).await?,
        None => None,
    };
    if before.as_ref().map(|client| client.generation) != expected_generation {
        return Err(changed_meanwhile());
    }
    let client = new_client(input, credential_id, before.as_ref())?;
    let mut lost_grant = false;
    if let Some(before) = &before {
        if keeps_secret && matches!(before.secret, StoredSecret::Registered(_)) {
            oauth_clients::update_unsealed(tx, before.id, &client).await?;
        } else {
            oauth_clients::update(tx, keys, before.id, &client).await?;
        }
        if tokens.is_some() || !same_client(before, &client) {
            oauth_clients::forget_grants(tx, before.id).await?;
            lost_grant = true;
        }
    } else {
        if existing.is_none() {
            sqlx::query!(
                "INSERT INTO credential_refs (id, name, kind) VALUES ($1, $2, 'oauth')",
                credential_id,
                name
            )
            .execute(&mut **tx)
            .await
            .map_err(|error| match &error {
                sqlx::Error::Database(db) if db.is_unique_violation() => {
                    DbError::McpServer(McpServerConflict::Name(format!(
                        "A credential reference named `{name}` already exists."
                    )))
                }
                _ => DbError::Sqlx(error),
            })?;
        }
        oauth_clients::create(&mut **tx, keys, &client).await?;
    }
    sqlx::query!(
        "UPDATE oauth_clients SET registered_automatically = $2 WHERE credential_ref_id = $1",
        credential_id,
        registered_automatically
    )
    .execute(&mut **tx)
    .await?;
    if lost_grant || tokens.is_some() {
        clear_authorization_needed(tx, credential_id).await?;
    }
    if let Some(tokens) = tokens {
        let saved = oauth_clients::lock_by_credential(tx, credential_id)
            .await?
            .ok_or_else(|| DbError::NotFound(format!("OAuth client of `{credential_id}`")))?;
        oauth_grants::store(tx, keys, saved.id, super::oauth::INSTANCE_SUBJECT, tokens).await?;
    }
    Ok(credential_id)
}
