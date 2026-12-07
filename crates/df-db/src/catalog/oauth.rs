//! Credential references of kind `oauth`: saved together with their OAuth client, connected and
//! disconnected, and marked "authorization needed" when their grant is lost (`forgejo-oauth-app`,
//! design D1, D2, D4 and D6).

use df_core::oauth_connect::PendingConnect;
use df_core::{ApiUrl, AuthorizationNeededReason, CredentialRef, SecretRef};
use jiff::Timestamp;
use jiff_sqlx::ToSqlx;
use serde::Serialize;
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use super::{Actor, KIND_FIXED, audit, conflict_or, credential_ref};
use crate::audit::{NewAuditEntry, write_audit_entry};
use crate::data_keys::DataKeys;
use crate::oauth_clients::{
    self, ClientSecret, GrantType, NewClient, OAuthStoreError, TokenEndpointAuth,
};

use crate::oauth_grants::{self, TokenSet};
use crate::pool::DbError;

const NAME_TAKEN: &str = "a credential reference with this name already exists";

/// The subject of the one grant behind an `oauth` credential.
pub const INSTANCE_SUBJECT: &str = "instance";

/// Fields of an `oauth` credential reference and its OAuth client. The endpoints, scopes and
/// client authentication come from the caller (`df_core::forge::forgejo_oauth_client` for a
/// Forgejo instance).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OAuthCredentialInput {
    /// The ID of a new reference, chosen before the save so the form can show its redirect URI;
    /// `None` takes a new one. Ignored when a reference is edited.
    pub new_id: Option<Uuid>,
    pub name: String,
    /// The authorization server: for a forge, the API URL of its route.
    pub issuer: ApiUrl,
    pub client_id: String,
    /// The operator's client secret, as a secret reference; `None` for a public client.
    pub client_secret_ref: Option<SecretRef>,
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    pub scopes: Vec<String>,
}

impl OAuthCredentialInput {
    fn client(&self, credential_ref_id: Uuid) -> NewClient {
        NewClient {
            credential_ref_id,
            client_id: self.client_id.clone(),
            issuer: self.issuer.to_string(),
            authorization_endpoint: Some(self.authorization_endpoint.clone()),
            token_endpoint: self.token_endpoint.clone(),
            grant_type: GrantType::AuthorizationCode,
            block_private_addresses: false,
            resource: None,
            scopes: self.scopes.clone(),
            auth: if self.client_secret_ref.is_some() {
                TokenEndpointAuth::Post
            } else {
                TokenEndpointAuth::None
            },
            secret: self
                .client_secret_ref
                .clone()
                .map_or(ClientSecret::None, ClientSecret::Reference),
        }
    }
}

/// What the credentials list and the credential's page show of an `oauth` reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OAuthState {
    pub credential_id: Uuid,
    pub client_id: Option<String>,
    /// As the authorization server wrote it, a trailing `/` included.
    pub issuer: Option<String>,
    pub client_secret_ref: Option<String>,
    pub scopes: Vec<String>,
    /// The RFC 8707 resource: set for an MCP server OAuth credential.
    pub resource: Option<String>,
    pub grant_type: Option<GrantType>,
    pub token_endpoint_auth: Option<TokenEndpointAuth>,
    /// The client secret came from client registration and is stored sealed.
    pub secret_registered: bool,
    /// Dark Factory registered the client itself.
    pub registered_automatically: bool,
    /// The control plane may reach private addresses for this credential ("Private network").
    pub private_network: bool,
    /// The login of the grant's account.
    pub account: Option<String>,
    /// Whether a grant exists.
    pub connected: bool,
    /// When the access token of the grant stops working.
    pub token_expires_at: Option<Timestamp>,
    pub needs_authorization: Option<(AuthorizationNeededReason, Timestamp)>,
}

impl OAuthState {
    /// The reference is an MCP server OAuth credential reference: its client has a resource.
    pub fn is_mcp_server_oauth(&self) -> bool {
        self.resource.is_some()
    }
}

impl From<OAuthStoreError> for DbError {
    fn from(error: OAuthStoreError) -> Self {
        match error {
            OAuthStoreError::Db(error) => error,
            other => Self::InvalidData(other.to_string()),
        }
    }
}

/// What the audit entry holds: no secret value, the reference of the client secret only.
#[derive(Debug, Serialize)]
pub(super) struct OAuthCredentialAudit {
    name: String,
    kind: &'static str,
    issuer: Option<String>,
    client_id: Option<String>,
    client_secret_ref: Option<String>,
}

impl OAuthCredentialAudit {
    pub(super) fn of(name: &str, client: Option<&oauth_clients::Client>) -> Self {
        Self {
            name: name.to_owned(),
            kind: "oauth",
            issuer: client.map(|c| c.issuer.clone()),
            client_id: client.map(|c| c.client_id.clone()),
            client_secret_ref: client.and_then(|c| match &c.secret {
                oauth_clients::StoredSecret::Reference(reference) => Some(reference.to_string()),
                oauth_clients::StoredSecret::None | oauth_clients::StoredSecret::Registered(_) => {
                    None
                }
            }),
        }
    }
}

/// Creates (`id` is `None`) or updates an `oauth` credential reference with its OAuth client and
/// audits the change. Under the row locks of the reference and its client, so a connect, a
/// disconnect and this save serialize (design D3 step 9):
///
/// - changing the issuer or the client ID deletes the grant, bumps the client's generation and
///   clears the "authorization needed" mark; changing only the client secret reference keeps them;
/// - an issuer change is refused while a project that uses the reference is not served by a
///   route with the new issuer (`project_fits` takes the project's repository URL).
pub async fn save_oauth_credential(
    pool: &PgPool,
    actor: Actor<'_>,
    id: Option<Uuid>,
    input: &OAuthCredentialInput,
    project_fits: impl Fn(&str) -> bool,
) -> Result<CredentialRef, DbError> {
    let mut tx = pool.begin().await?;
    let (credential_id, before) = match id {
        Some(id) => {
            let kind = sqlx::query_scalar!(
                "SELECT kind FROM credential_refs WHERE id = $1 FOR UPDATE",
                id
            )
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| DbError::NotFound(format!("credential reference `{id}`")))?;
            if kind != "oauth" {
                return Err(DbError::CredentialKind(KIND_FIXED.into()));
            }
            let before = oauth_clients::lock_by_credential(&mut tx, id).await?;
            // A reference of "MCP server OAuth" stays one.
            if before
                .as_ref()
                .is_some_and(oauth_clients::Client::is_mcp_server_oauth)
            {
                return Err(DbError::CredentialKind(KIND_FIXED.into()));
            }
            (id, before)
        }
        None => (input.new_id.unwrap_or_else(Uuid::now_v7), None),
    };
    if let Some(client) = &before {
        replace_client(&mut tx, credential_id, client, input, &project_fits).await?;
    } else {
        if id.is_none() {
            sqlx::query!(
                "INSERT INTO credential_refs (id, name, kind) VALUES ($1, $2, 'oauth')",
                credential_id,
                input.name
            )
            .execute(&mut *tx)
            .await
            .map_err(|e| conflict_or(e, NAME_TAKEN))?;
        }
        oauth_clients::create_unsealed(&mut *tx, &input.client(credential_id)).await?;
    }
    sqlx::query!(
        "UPDATE credential_refs SET name = $2, updated_at = now() WHERE id = $1",
        credential_id,
        input.name
    )
    .execute(&mut *tx)
    .await
    .map_err(|e| conflict_or(e, NAME_TAKEN))?;
    let saved = oauth_clients::lock_by_credential(&mut tx, credential_id).await?;
    audit(
        &mut tx,
        actor,
        "credential_ref",
        &input.name,
        credential_id,
        id.map(|_| OAuthCredentialAudit::of(&input.name, before.as_ref()))
            .as_ref(),
        &OAuthCredentialAudit::of(&input.name, saved.as_ref()),
    )
    .await?;
    let row = super::get_credential_row(&mut *tx, credential_id)
        .await?
        .ok_or_else(|| DbError::NotFound(format!("credential reference `{credential_id}`")))?;
    tx.commit().await?;
    credential_ref(row)
}

/// Stores the grant of a finished connect with its `account`, clears the "authorization needed"
/// mark and writes the audit entry of the connect (the board member, the credential and the
/// account, never a token), in one transaction under the row lock of the client (design D2, D3
/// step 9). A credential that was deleted, or whose client ID, issuer or generation differ from
/// `pending`, is [`DbError::CredentialChanged`]: nothing is stored. Returns the grant ID.
pub async fn store_connected(
    pool: &PgPool,
    keys: &DataKeys,
    actor: Actor<'_>,
    pending: &PendingConnect,
    tokens: &TokenSet,
    account: Option<&str>,
) -> Result<Uuid, DbError> {
    let mut tx = pool.begin().await?;
    let client = oauth_clients::lock_by_credential(&mut tx, pending.credential_id)
        .await?
        .filter(|client| {
            client.client_id == pending.client_id
                && client.issuer == pending.issuer
                && client.generation == pending.generation
        })
        .ok_or(DbError::CredentialChanged)?;
    let name = sqlx::query_scalar!(
        "SELECT name FROM credential_refs WHERE id = $1",
        pending.credential_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(DbError::CredentialChanged)?;
    let grant = oauth_grants::store(&mut tx, keys, client.id, INSTANCE_SUBJECT, tokens).await?;
    oauth_grants::set_account(&mut tx, grant, account).await?;
    clear_authorization_needed(&mut tx, pending.credential_id).await?;
    audit_event(
        &mut *tx,
        actor,
        "connect",
        pending.credential_id,
        &name,
        account,
    )
    .await?;
    crate::mcp_servers::touch_servers_of_credential(&mut tx, pending.credential_id).await?;
    tx.commit().await?;
    Ok(grant)
}

/// Disconnects `oauth` credential reference `id`: deletes its grant, bumps the generation of its
/// client so a connect in flight stores nothing, clears the "authorization needed" mark and
/// audits it (design D4). Under the row locks of the reference and its client.
pub async fn disconnect_oauth_credential(
    pool: &PgPool,
    actor: Actor<'_>,
    id: Uuid,
) -> Result<(), DbError> {
    let mut tx = pool.begin().await?;
    let row = sqlx::query!(
        "SELECT name, kind FROM credential_refs WHERE id = $1 FOR UPDATE",
        id
    )
    .fetch_optional(&mut *tx)
    .await?
    .filter(|row| row.kind == "oauth")
    .ok_or_else(|| DbError::NotFound(format!("credential reference `{id}`")))?;
    let mut account = None;
    if let Some(client) = oauth_clients::lock_by_credential(&mut tx, id).await? {
        account = sqlx::query_scalar!(
            "SELECT account FROM oauth_grants WHERE oauth_client_id = $1",
            client.id
        )
        .fetch_optional(&mut *tx)
        .await?
        .flatten();
        oauth_clients::forget_grants(&mut tx, client.id).await?;
    }
    clear_authorization_needed(&mut tx, id).await?;
    audit_event(
        &mut *tx,
        actor,
        "disconnect",
        id,
        &row.name,
        account.as_deref(),
    )
    .await?;
    crate::mcp_servers::touch_servers_of_credential(&mut tx, id).await?;
    tx.commit().await?;
    Ok(())
}

/// The state of every `oauth` credential reference, for the credentials list.
pub async fn oauth_states(pool: &PgPool) -> Result<Vec<OAuthState>, DbError> {
    let rows = sqlx::query!(
        r#"SELECT c.id, c.authorization_needed_reason, c.authorization_needed_since,
                  o.client_id AS "client_id?", o.issuer AS "issuer?", o.client_secret_ref,
                  o.scopes AS "scopes?", g.account, g.expires_at AS "expires_at?",
                  o.resource, o.grant_type AS "grant_type?",
                  o.token_endpoint_auth AS "token_endpoint_auth?",
                  (o.client_secret IS NOT NULL) AS "secret_registered!",
                  COALESCE(o.registered_automatically, false) AS "registered_automatically!",
                  o.block_private_addresses AS "block_private_addresses?"
           FROM credential_refs c
           LEFT JOIN oauth_clients o ON o.credential_ref_id = c.id
           LEFT JOIN oauth_grants g ON g.oauth_client_id = o.id AND g.subject = 'instance'
           WHERE c.kind = 'oauth'"#
    )
    .fetch_all(pool)
    .await?;
    rows.into_iter()
        .map(|r| {
            let needs_authorization =
                match (r.authorization_needed_reason, r.authorization_needed_since) {
                    (Some(reason), Some(since)) => {
                        Some((parse_reason(&reason, r.id)?, since.to_jiff()))
                    }
                    _ => None,
                };
            let invalid = |what: &str| {
                DbError::InvalidData(format!("{what} of credential reference `{}`", r.id))
            };
            let grant_type = r
                .grant_type
                .as_deref()
                .map(|name| GrantType::from_name(name).ok_or_else(|| invalid("grant type")))
                .transpose()?;
            let token_endpoint_auth = r
                .token_endpoint_auth
                .as_deref()
                .map(|name| {
                    TokenEndpointAuth::from_name(name).ok_or_else(|| invalid("authentication"))
                })
                .transpose()?;
            Ok(OAuthState {
                credential_id: r.id,
                client_id: r.client_id,
                issuer: r.issuer,
                resource: r.resource,
                grant_type,
                token_endpoint_auth,
                secret_registered: r.secret_registered,
                registered_automatically: r.registered_automatically,
                private_network: r.block_private_addresses == Some(false),
                client_secret_ref: r.client_secret_ref,
                scopes: r.scopes.unwrap_or_default(),
                connected: r.expires_at.is_some(),
                account: r.account,
                token_expires_at: r.expires_at.map(jiff_sqlx::Timestamp::to_jiff),
                needs_authorization,
            })
        })
        .collect()
}

/// Marks `oauth` credential reference `credential` as needing authorization, unless it is
/// already marked. Returns the name of the credential when this call set the mark, so exactly one
/// caller logs the transition. Call it in the transaction that deletes the grant.
pub async fn mark_authorization_needed(
    conn: &mut PgConnection,
    credential: Uuid,
    reason: AuthorizationNeededReason,
    now: Timestamp,
) -> Result<Option<String>, DbError> {
    let marked = sqlx::query_scalar!(
        "UPDATE credential_refs
         SET authorization_needed_since = $3, authorization_needed_reason = $2
         WHERE id = $1 AND kind = 'oauth' AND authorization_needed_since IS NULL
         RETURNING name",
        credential,
        reason.as_str(),
        now.to_sqlx()
    )
    .fetch_optional(&mut *conn)
    .await?;
    // The snapshot marks the servers of the credential within a second (design D5).
    crate::mcp_servers::touch_servers_of_credential(conn, credential).await?;
    Ok(marked)
}

/// Clears the "authorization needed" mark of `credential`.
pub async fn clear_authorization_needed(
    conn: &mut PgConnection,
    credential: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "UPDATE credential_refs
         SET authorization_needed_since = NULL, authorization_needed_reason = NULL
         WHERE id = $1",
        credential
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Why and since when credential reference `credential` needs authorization; `None` when it does
/// not.
pub async fn authorization_needed(
    executor: impl sqlx::PgExecutor<'_>,
    credential: Uuid,
) -> Result<Option<(AuthorizationNeededReason, Timestamp)>, DbError> {
    let row = sqlx::query!(
        "SELECT authorization_needed_reason, authorization_needed_since
         FROM credential_refs WHERE id = $1",
        credential
    )
    .fetch_optional(executor)
    .await?;
    let Some((Some(reason), Some(since))) =
        row.map(|r| (r.authorization_needed_reason, r.authorization_needed_since))
    else {
        return Ok(None);
    };
    Ok(Some((parse_reason(&reason, credential)?, since.to_jiff())))
}

/// The `oauth` credential reference that uses OAuth client `client`, for the code that loses a
/// grant. `None` when the client is gone.
pub async fn credential_of_client(
    conn: &mut PgConnection,
    client: Uuid,
) -> Result<Option<Uuid>, sqlx::Error> {
    sqlx::query_scalar!(
        "SELECT credential_ref_id FROM oauth_clients WHERE id = $1",
        client
    )
    .fetch_optional(&mut *conn)
    .await
}

/// The reason stored on credential reference `credential`; a name that maps to none is
/// [`DbError::InvalidData`].
pub(crate) fn parse_reason(
    reason: &str,
    credential: Uuid,
) -> Result<AuthorizationNeededReason, DbError> {
    AuthorizationNeededReason::from_name(reason).ok_or_else(|| {
        DbError::InvalidData(format!(
            "authorization needed reason of credential reference `{credential}`"
        ))
    })
}

/// Replaces the client of a saved reference; a new issuer or client ID forgets its grant.
async fn replace_client(
    tx: &mut PgConnection,
    credential_id: Uuid,
    before: &oauth_clients::Client,
    input: &OAuthCredentialInput,
    project_fits: &impl Fn(&str) -> bool,
) -> Result<(), DbError> {
    let issuer_changed = before.issuer != input.issuer.as_str();
    if issuer_changed {
        for (key, repo_url) in projects_using(tx, credential_id).await? {
            if !project_fits(&repo_url) {
                return Err(DbError::ProjectOnAnotherForge(key));
            }
        }
    }
    oauth_clients::update_unsealed(tx, before.id, &input.client(credential_id)).await?;
    if issuer_changed || before.client_id != input.client_id {
        oauth_clients::forget_grants(tx, before.id).await?;
        clear_authorization_needed(tx, credential_id).await?;
    }
    Ok(())
}

/// The key and repository URL of the projects that use credential reference `id` as their forge
/// credential, ordered by key.
async fn projects_using(
    conn: &mut PgConnection,
    id: Uuid,
) -> Result<Vec<(String, String)>, sqlx::Error> {
    let rows = sqlx::query!(
        "SELECT key, repo_url FROM projects WHERE forge_credential_id = $1 ORDER BY key",
        id
    )
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows.into_iter().map(|r| (r.key, r.repo_url)).collect())
}

async fn audit_event(
    executor: impl sqlx::PgExecutor<'_>,
    actor: Actor<'_>,
    event: &str,
    credential: Uuid,
    name: &str,
    account: Option<&str>,
) -> Result<(), DbError> {
    let entry = NewAuditEntry::new(
        actor.principal.clone(),
        actor.roles.to_vec(),
        format!("credential_ref.{event}"),
        "credential_ref",
        name,
    )
    .with_details(&serde_json::json!({ "id": credential, "account": account }))?;
    write_audit_entry(executor, &entry).await?;
    Ok(())
}

#[cfg(test)]
mod tests;
