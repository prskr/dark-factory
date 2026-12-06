//! MCP server OAuth credential references: an `oauth` reference whose client has a resource
//! (`mcp-oauth-servers`, design D2, D4 step 5, D6 and D12). Discovery and registration happen
//! before, in `df-orchestrator`; this module stores the result in one transaction.

use df_core::mcp::canonical_of;
use df_core::{CredentialRef, SecretRef};
use secrecy::SecretString;
use sqlx::PgPool;
use uuid::Uuid;

use super::oauth::{INSTANCE_SUBJECT, OAuthCredentialAudit, clear_authorization_needed};
use super::{Actor, KIND_FIXED, audit, conflict_or, credential_ref};
use crate::data_keys::DataKeys;
use crate::oauth_clients::{
    self, Client, ClientSecret, GrantType, NewClient, StoredSecret, TokenEndpointAuth,
};
use crate::oauth_grants::{self, TokenSet};
use crate::pool::DbError;

const NAME_TAKEN: &str = "a credential reference with this name already exists";

/// The role that may turn on "Private network" and change the URL of such a credential.
pub const ADMIN_ROLE: &str = "admin";

/// Why saving an MCP server OAuth credential was refused, and which field it concerns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpOAuthRefusal {
    /// Only admins turn "Private network" on or off.
    PrivateNetwork,
    /// Only admins change the URL while "Private network" is on.
    UrlWhilePrivate,
    /// An MCP server (its name) uses the credential and the URL would change.
    UrlOfUsedCredential(String),
}

impl McpOAuthRefusal {
    /// The text the form shows.
    pub fn message(&self) -> String {
        match self {
            Self::PrivateNetwork => "Only admins change Private network.".into(),
            Self::UrlWhilePrivate => {
                "Only admins change the URL while Private network is on.".into()
            }
            Self::UrlOfUsedCredential(server) => {
                format!("MCP server {server} uses this credential with another URL.")
            }
        }
    }
}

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

/// Fields of an MCP server OAuth credential reference and its OAuth client, after discovery and
/// registration.
pub struct McpOAuthInput {
    pub name: String,
    /// The protected resource, as the server wrote it (design D3).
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
    /// The inverse of "Private network".
    pub block_private_addresses: bool,
    /// Dark Factory registered the client (RFC 7591) instead of the person entering it.
    pub registered_automatically: bool,
}

/// Saves a sign-in MCP server OAuth credential reference with its client, without a grant.
pub async fn save_mcp_oauth_credential(
    pool: &PgPool,
    keys: &DataKeys,
    actor: Actor<'_>,
    id: Option<Uuid>,
    input: McpOAuthInput,
) -> Result<CredentialRef, DbError> {
    if input.grant_type != GrantType::AuthorizationCode {
        return Err(DbError::InvalidData(
            "a client credentials client is saved with its first token".into(),
        ));
    }
    save(pool, keys, actor, id, input, None).await
}

/// Saves a client credentials MCP server OAuth credential reference with its client and the
/// token the save requested, in one transaction: locks the client, then the grant, writes
/// reference, client and grant, clears the "authorization needed" mark, increases `config_version`
/// of the servers that use it and publishes (design D12).
pub async fn store_client_credentials_grant(
    pool: &PgPool,
    keys: &DataKeys,
    actor: Actor<'_>,
    id: Option<Uuid>,
    input: McpOAuthInput,
    tokens: &TokenSet,
) -> Result<CredentialRef, DbError> {
    if input.grant_type != GrantType::ClientCredentials {
        return Err(DbError::InvalidData(
            "a sign-in client has no token before it is connected".into(),
        ));
    }
    save(pool, keys, actor, id, input, Some(tokens)).await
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
        // A sealed secret stays through `update` below; the placeholder is never written.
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

/// Locks reference `id` and its client for an edit. An MCP server OAuth reference keeps its
/// resource; a Forgejo one never gets one, so any other reference is [`KIND_FIXED`].
async fn lock_stored(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    id: Uuid,
) -> Result<Option<Client>, DbError> {
    let kind = sqlx::query_scalar!(
        "SELECT kind FROM credential_refs WHERE id = $1 FOR UPDATE",
        id
    )
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| DbError::NotFound(format!("credential reference `{id}`")))?;
    let before = oauth_clients::lock_by_credential(tx, id).await?;
    if kind != "oauth" || before.as_ref().is_none_or(|c| !c.is_mcp_server_oauth()) {
        return Err(DbError::CredentialKind(KIND_FIXED.into()));
    }
    Ok(before)
}

/// What only an admin may do (design D6): turn "Private network" on or off, and change the URL
/// of a credential whose "Private network" is on.
fn check_admin_rules(before: Option<&Client>, input: &McpOAuthInput) -> Result<(), DbError> {
    match before {
        None if !input.block_private_addresses => {
            Err(DbError::McpOAuth(McpOAuthRefusal::PrivateNetwork))
        }
        Some(before) if before.block_private_addresses != input.block_private_addresses => {
            Err(DbError::McpOAuth(McpOAuthRefusal::PrivateNetwork))
        }
        Some(before)
            if !before.block_private_addresses
                && before.resource.as_deref().and_then(canonical_of)
                    != canonical_of(&input.resource) =>
        {
            Err(DbError::McpOAuth(McpOAuthRefusal::UrlWhilePrivate))
        }
        _ => Ok(()),
    }
}

async fn save(
    pool: &PgPool,
    keys: &DataKeys,
    actor: Actor<'_>,
    id: Option<Uuid>,
    input: McpOAuthInput,
    tokens: Option<&TokenSet>,
) -> Result<CredentialRef, DbError> {
    let admin = actor.roles.iter().any(|role| role == ADMIN_ROLE);
    let name = input.name.clone();
    let registered_automatically = input.registered_automatically;
    let keeps_secret = matches!(input.secret, McpClientSecret::Unchanged);
    let mut tx = pool.begin().await?;
    let (credential_id, before) = match id {
        Some(id) => (id, lock_stored(&mut tx, id).await?),
        None => (Uuid::now_v7(), None),
    };
    if !admin {
        check_admin_rules(before.as_ref(), &input)?;
    }
    let audit_before = before
        .as_ref()
        .map(|client| OAuthCredentialAudit::of(&name, Some(client)));
    let client = new_client(input, credential_id, before.as_ref())?;
    let mut lost_grant = false;
    if let Some(before) = &before {
        if before.resource.as_deref().and_then(canonical_of)
            != client.resource.as_deref().and_then(canonical_of)
            && let Some(server) =
                crate::mcp_servers::servers_using_credential(&mut *tx, credential_id)
                    .await?
                    .into_iter()
                    .next()
        {
            return Err(DbError::McpOAuth(McpOAuthRefusal::UrlOfUsedCredential(
                server,
            )));
        }
        if keeps_secret && matches!(before.secret, StoredSecret::Registered(_)) {
            oauth_clients::update_unsealed(&mut tx, before.id, &client).await?;
        } else {
            oauth_clients::update(&mut tx, keys, before.id, &client).await?;
        }
        if tokens.is_some() || !same_client(before, &client) {
            oauth_clients::forget_grants(&mut tx, before.id).await?;
            clear_authorization_needed(&mut tx, credential_id).await?;
            lost_grant = true;
        }
    } else {
        sqlx::query!(
            "INSERT INTO credential_refs (id, name, kind) VALUES ($1, $2, 'oauth')",
            credential_id,
            name
        )
        .execute(&mut *tx)
        .await
        .map_err(|e| conflict_or(e, NAME_TAKEN))?;
        oauth_clients::create(&mut *tx, keys, &client).await?;
    }
    sqlx::query!(
        "UPDATE credential_refs SET name = $2, updated_at = now() WHERE id = $1",
        credential_id,
        name
    )
    .execute(&mut *tx)
    .await
    .map_err(|e| conflict_or(e, NAME_TAKEN))?;
    let saved = oauth_clients::lock_by_credential(&mut tx, credential_id).await?;
    sqlx::query!(
        "UPDATE oauth_clients SET registered_automatically = $2 WHERE credential_ref_id = $1",
        credential_id,
        registered_automatically
    )
    .execute(&mut *tx)
    .await?;
    if let (Some(tokens), Some(saved)) = (tokens, &saved) {
        oauth_grants::store(&mut tx, keys, saved.id, INSTANCE_SUBJECT, tokens).await?;
        clear_authorization_needed(&mut tx, credential_id).await?;
    }
    if lost_grant || tokens.is_some() {
        crate::mcp_servers::touch_servers_of_credential(&mut tx, credential_id).await?;
    }
    audit(
        &mut tx,
        actor,
        "credential_ref",
        &name,
        credential_id,
        audit_before.as_ref(),
        &OAuthCredentialAudit::of(&name, saved.as_ref()),
    )
    .await?;
    let row = super::get_credential_row(&mut *tx, credential_id)
        .await?
        .ok_or_else(|| DbError::NotFound(format!("credential reference `{credential_id}`")))?;
    tx.commit().await?;
    credential_ref(row)
}

#[cfg(test)]
mod tests;
