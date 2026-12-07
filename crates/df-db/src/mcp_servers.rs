//! MCP servers (iter4-mcp-gateway design D2): an upstream HTTP MCP server with the credential
//! reference Dark Factory uses for it, the projects that enable it, and the calls of runs.
//!
//! Every change is audited in the same transaction and publishes `egress_policy`, so gateways
//! pick it up within about a second. A server never holds a secret value, only the id of a
//! credential reference. Its URL may carry a query, so no `Debug` output prints it.

use std::collections::HashMap;
use std::fmt;

use df_core::mcp::{McpCredentialScheme, McpSchemeKind, url_without_query};
use serde::Serialize;
use sqlx::{PgExecutor, PgPool, Postgres, Transaction};
use uuid::Uuid;

use crate::audit::{NewAuditEntry, write_audit_entry};
use crate::catalog::{
    Actor, OwnedOAuth, audit, changed_meanwhile, owned_credential_name, write_owned,
};
use crate::data_keys::DataKeys;
use crate::notify::{Notification, publish};
use crate::pool::DbError;

mod calls;

pub use calls::{McpCallRecord, insert_mcp_call, list_mcp_calls_of_runs};

/// Why saving an MCP server was refused, and which field it concerns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpServerConflict {
    /// The name is taken, or cannot change after creation.
    Name(String),
    /// The credential reference is used by a project or a model provider.
    Credential(String),
    /// The owned OAuth client changed while the save was decided and requested.
    Changed(String),
}

impl McpServerConflict {
    /// The message naming what is in the way.
    pub fn message(&self) -> &str {
        match self {
            Self::Name(message) | Self::Credential(message) | Self::Changed(message) => message,
        }
    }
}

/// Fields of an MCP server.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct McpServerInput {
    /// 1 to 20 characters, see `df_core::mcp::validate_name`; immutable.
    pub name: String,
    /// The upstream URL with path and query; not secret.
    pub url: String,
    pub credential_ref_id: Uuid,
    #[serde(flatten)]
    pub scheme: McpCredentialScheme,
    /// Skip the gateway's private-address check.
    pub private_network: bool,
}

impl fmt::Debug for McpServerInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("McpServerInput")
            .field("name", &self.name)
            .field("url", &url_without_query(&self.url))
            .field("credential_ref_id", &self.credential_ref_id)
            .field("scheme", &self.scheme)
            .field("private_network", &self.private_network)
            .finish()
    }
}

/// A stored MCP server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpServerRecord {
    pub id: Uuid,
    pub input: McpServerInput,
    /// The server created its credential reference with "OAuth" and deletes it with itself.
    pub owns_credential: bool,
    /// Increases on every edit.
    pub config_version: i64,
    /// Keys of the projects that enable the server, sorted; empty where the record is loaded
    /// for one project's runs.
    pub projects: Vec<String>,
}

struct ServerRow {
    id: Uuid,
    name: String,
    url: String,
    credential_ref_id: Uuid,
    credential_scheme: String,
    credential_header: Option<String>,
    credential_prefix: Option<String>,
    credential_query_param: Option<String>,
    private_network: bool,
    owns_credential: bool,
    config_version: i64,
    projects: Vec<String>,
}

impl TryFrom<ServerRow> for McpServerRecord {
    type Error = DbError;

    fn try_from(row: ServerRow) -> Result<Self, DbError> {
        let corrupt = |what: &str| DbError::InvalidData(format!("MCP server {}: {what}", row.id));
        let kind = row
            .credential_scheme
            .parse::<McpSchemeKind>()
            .map_err(|error| corrupt(&error.to_string()))?;
        let scheme = match kind {
            McpSchemeKind::Bearer => McpCredentialScheme::Bearer,
            McpSchemeKind::Header => McpCredentialScheme::Header {
                name: row
                    .credential_header
                    .clone()
                    .ok_or_else(|| corrupt("no header name"))?,
                prefix: row.credential_prefix.clone().unwrap_or_default(),
            },
            McpSchemeKind::Query => McpCredentialScheme::Query {
                parameter: row
                    .credential_query_param
                    .clone()
                    .ok_or_else(|| corrupt("no query parameter"))?,
            },
        };
        Ok(Self {
            id: row.id,
            input: McpServerInput {
                name: row.name,
                url: row.url,
                credential_ref_id: row.credential_ref_id,
                scheme,
                private_network: row.private_network,
            },
            owns_credential: row.owns_credential,
            config_version: row.config_version,
            projects: row.projects,
        })
    }
}

/// The servers with `ids` (all of them without), with the keys of the projects that enable
/// them, by name.
async fn load_servers(
    executor: impl PgExecutor<'_>,
    ids: Option<&[Uuid]>,
) -> Result<Vec<McpServerRecord>, DbError> {
    let rows = sqlx::query_as!(
        ServerRow,
        r#"
        SELECT s.id, s.name, s.url, s.credential_ref_id, s.credential_scheme,
               s.credential_header, s.credential_prefix, s.credential_query_param,
               s.private_network, s.owns_credential, s.config_version,
               COALESCE(array_agg(p.key ORDER BY p.key) FILTER (WHERE p.key IS NOT NULL),
                        '{}') AS "projects!"
        FROM mcp_servers s
        LEFT JOIN project_mcp_servers ps ON ps.server_id = s.id
        LEFT JOIN projects p ON p.id = ps.project_id
        WHERE ($1::uuid[] IS NULL OR s.id = ANY($1))
        GROUP BY s.id ORDER BY s.name
        "#,
        ids
    )
    .fetch_all(executor)
    .await?;
    rows.into_iter().map(McpServerRecord::try_from).collect()
}

/// Whether the OAuth credential of an MCP server has a usable grant (design D7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionState {
    Connected,
    /// No grant and no mark: a board member has not connected it yet.
    NotConnected,
    /// The grant was lost (also by expiry); the credential is marked.
    AuthorizationNeeded(df_core::AuthorizationNeededReason),
}

/// The connection of one server's OAuth credential.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ServerConnection {
    pub state: ConnectionState,
    pub credential_id: Uuid,
    /// The credential's client signs in without a person: its next step is to open the
    /// credential and save it again, not "Connect".
    pub client_credentials: bool,
}

/// The connection state of every server that uses an `oauth` credential, by server id. The state
/// comes from the existing columns: a grant, or the "authorization needed" mark.
pub async fn connection_states(pool: &PgPool) -> Result<HashMap<Uuid, ServerConnection>, DbError> {
    let rows = sqlx::query!(
        r#"SELECT s.id AS "server_id!", c.id AS "credential_id!",
                  c.authorization_needed_reason,
                  (o.grant_type = 'client_credentials') AS "client_credentials?",
                  EXISTS (SELECT 1 FROM oauth_grants g
                          WHERE g.oauth_client_id = o.id AND g.subject = 'instance') AS "connected!"
           FROM mcp_servers s
           JOIN credential_refs c ON c.id = s.credential_ref_id AND c.kind = 'oauth'
           LEFT JOIN oauth_clients o ON o.credential_ref_id = c.id"#
    )
    .fetch_all(pool)
    .await?;
    rows.into_iter()
        .map(|row| {
            let state = match row.authorization_needed_reason.as_deref() {
                Some(reason) => ConnectionState::AuthorizationNeeded(crate::catalog::parse_reason(
                    reason,
                    row.credential_id,
                )?),
                None if row.connected => ConnectionState::Connected,
                None => ConnectionState::NotConnected,
            };
            Ok((
                row.server_id,
                ServerConnection {
                    state,
                    credential_id: row.credential_id,
                    client_credentials: row.client_credentials.unwrap_or(false),
                },
            ))
        })
        .collect()
}

/// Increases `config_version` of every server that uses credential reference `credential` and
/// publishes `egress_policy`, so gateways end their upstream sessions and the snapshot reflects a
/// connected, disconnected or lost grant within a second. Call it in the transaction that changes
/// the grant.
pub async fn touch_servers_of_credential(
    conn: &mut sqlx::PgConnection,
    credential: Uuid,
) -> Result<(), DbError> {
    let touched = sqlx::query!(
        "UPDATE mcp_servers SET config_version = config_version + 1
         WHERE credential_ref_id = $1",
        credential
    )
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if touched > 0 {
        publish(&mut *conn, &Notification::EgressPolicy).await?;
    }
    Ok(())
}

/// Every server, by name.
pub async fn list_mcp_servers(pool: &PgPool) -> Result<Vec<McpServerRecord>, DbError> {
    load_servers(pool, None).await
}

pub async fn get_mcp_server(
    executor: impl PgExecutor<'_>,
    id: Uuid,
) -> Result<Option<McpServerRecord>, DbError> {
    Ok(load_servers(executor, Some(&[id])).await?.pop())
}

/// The MCP server that owns credential reference `credential_id`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Owner {
    pub id: Uuid,
    pub name: String,
}

/// The server that owns credential reference `credential_id`; `None` for a reference no server
/// owns.
pub async fn owner_of(
    executor: impl PgExecutor<'_>,
    credential_id: Uuid,
) -> Result<Option<Owner>, DbError> {
    Ok(sqlx::query_as!(
        Owner,
        "SELECT id, name FROM mcp_servers WHERE credential_ref_id = $1 AND owns_credential",
        credential_id
    )
    .fetch_optional(executor)
    .await?)
}

/// Creates (`id` is `None`) or updates a server and audits the change. An update increases
/// `config_version`. The name cannot change ([`McpServerConflict::Name`]), and the credential
/// reference cannot be one a project uses as its forge credential or a model provider uses
/// ([`McpServerConflict::Credential`]).
///
/// This is the save of a server with "Token": `input.credential_ref_id` is a token reference.
/// A server that owned its credential reference deletes it ([`save_oauth_mcp_server`] creates it).
pub async fn save_mcp_server(
    pool: &PgPool,
    actor: Actor<'_>,
    id: Option<Uuid>,
    input: &McpServerInput,
) -> Result<McpServerRecord, DbError> {
    save(pool, actor, id, input, None).await
}

/// Like [`save_mcp_server`] for a server with "OAuth" (design D3 step 4): writes the server's own
/// credential reference `<name>-oauth` with its OAuth client and, for client credentials, the
/// first token, in the same transaction. `input.credential_ref_id` is replaced by the owned
/// reference. A client that changed since `owned.expected_generation` is a
/// [`McpServerConflict::Changed`].
pub async fn save_oauth_mcp_server(
    pool: &PgPool,
    keys: &DataKeys,
    actor: Actor<'_>,
    id: Option<Uuid>,
    input: &McpServerInput,
    owned: OwnedOAuth<'_>,
) -> Result<McpServerRecord, DbError> {
    save(pool, actor, id, input, Some((keys, owned))).await
}

/// What the audit entry of a server holds: its fields and the name of the credential reference
/// it owns.
#[derive(Serialize)]
struct ServerAudit<'a> {
    #[serde(flatten)]
    input: &'a McpServerInput,
    #[serde(skip_serializing_if = "Option::is_none")]
    owned_credential: Option<String>,
}

impl<'a> ServerAudit<'a> {
    fn of(record: &'a McpServerRecord) -> Self {
        Self {
            input: &record.input,
            owned_credential: record
                .owns_credential
                .then(|| owned_credential_name(&record.input.name)),
        }
    }
}

async fn save(
    pool: &PgPool,
    actor: Actor<'_>,
    id: Option<Uuid>,
    input: &McpServerInput,
    owned: Option<(&DataKeys, OwnedOAuth<'_>)>,
) -> Result<McpServerRecord, DbError> {
    let mut tx = pool.begin().await?;
    // The credential before the server, the order of a connect.
    let owned_before = lock_owned_credential(&mut tx, id).await?;
    if owned.is_none() {
        crate::catalog::lock_token_credential(&mut tx, input.credential_ref_id).await?;
        check_credential_free_of_factory_use(&mut tx, input.credential_ref_id).await?;
    }
    let before = match id {
        Some(id) => Some(lock_server(&mut tx, id).await?),
        None => None,
    };
    if let Some(before) = &before {
        if before.input.name != input.name {
            return Err(DbError::McpServer(McpServerConflict::Name(
                "the name cannot change after creation".into(),
            )));
        }
        if before
            .owns_credential
            .then_some(before.input.credential_ref_id)
            != owned_before
        {
            return Err(changed_meanwhile());
        }
    }
    let saved_id = id.unwrap_or_else(Uuid::now_v7);
    let owns_credential = owned.is_some();
    let mut input = input.clone();
    if let Some((keys, owned)) = owned {
        let name = owned_credential_name(&input.name);
        input.credential_ref_id = write_owned(&mut tx, keys, &name, owned_before, owned).await?;
    }
    if before.is_some() {
        update_server(&mut tx, saved_id, &input, owns_credential).await?;
    } else {
        insert_server(&mut tx, saved_id, &input, owns_credential).await?;
    }
    if let Some(old) = owned_before.filter(|old| *old != input.credential_ref_id) {
        // Switched to "Token": the reference and with it the client and the grant go.
        sqlx::query!("DELETE FROM credential_refs WHERE id = $1", old)
            .execute(&mut *tx)
            .await?;
    }
    let record = get_mcp_server(&mut *tx, saved_id)
        .await?
        .ok_or_else(|| DbError::NotFound(format!("MCP server `{saved_id}`")))?;
    audit(
        &mut tx,
        actor,
        "mcp_server",
        &input.name,
        saved_id,
        before.as_ref().map(ServerAudit::of).as_ref(),
        &ServerAudit::of(&record),
    )
    .await?;
    publish(&mut *tx, &Notification::EgressPolicy).await?;
    tx.commit().await?;
    Ok(record)
}

/// The credential reference server `id` owns, locked for the rest of the transaction.
async fn lock_owned_credential(
    tx: &mut Transaction<'_, Postgres>,
    id: Option<Uuid>,
) -> Result<Option<Uuid>, DbError> {
    let Some(id) = id else {
        return Ok(None);
    };
    let owned = sqlx::query_scalar!(
        "SELECT credential_ref_id FROM mcp_servers WHERE id = $1 AND owns_credential",
        id
    )
    .fetch_optional(&mut **tx)
    .await?;
    if let Some(credential) = owned {
        sqlx::query!(
            "SELECT id FROM credential_refs WHERE id = $1 FOR UPDATE",
            credential
        )
        .fetch_optional(&mut **tx)
        .await?;
    }
    Ok(owned)
}

/// Locks server `id` for the rest of the transaction and loads it; a missing one is
/// [`DbError::NotFound`].
async fn lock_server(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
) -> Result<McpServerRecord, DbError> {
    let not_found = || DbError::NotFound(format!("MCP server `{id}`"));
    sqlx::query!("SELECT id FROM mcp_servers WHERE id = $1 FOR UPDATE", id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(not_found)?;
    get_mcp_server(&mut **tx, id).await?.ok_or_else(not_found)
}

/// Stores a new server.
async fn insert_server(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    input: &McpServerInput,
    owns_credential: bool,
) -> Result<(), DbError> {
    let (header, prefix, query_param) = scheme_columns(&input.scheme);
    sqlx::query!(
        "INSERT INTO mcp_servers (id, name, url, credential_ref_id, credential_scheme,
             credential_header, credential_prefix, credential_query_param, private_network,
             owns_credential)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
        id,
        input.name,
        input.url,
        input.credential_ref_id,
        input.scheme.as_str(),
        header,
        prefix,
        query_param,
        input.private_network,
        owns_credential
    )
    .execute(&mut **tx)
    .await
    .map_err(name_conflict)?;
    Ok(())
}

/// Changes a stored server and increases its `config_version`; the name stays.
async fn update_server(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    input: &McpServerInput,
    owns_credential: bool,
) -> Result<(), DbError> {
    let (header, prefix, query_param) = scheme_columns(&input.scheme);
    sqlx::query!(
        "UPDATE mcp_servers SET url = $3, credential_ref_id = $4, credential_scheme = $5,
             credential_header = $6, credential_prefix = $7, credential_query_param = $8,
             private_network = $9, owns_credential = $10, config_version = config_version + 1,
             updated_at = now()
         WHERE id = $1 AND name = $2",
        id,
        input.name,
        input.url,
        input.credential_ref_id,
        input.scheme.as_str(),
        header,
        prefix,
        query_param,
        input.private_network,
        owns_credential
    )
    .execute(&mut **tx)
    .await
    .map_err(name_conflict)?;
    Ok(())
}

fn name_conflict(error: sqlx::Error) -> DbError {
    match &error {
        sqlx::Error::Database(db) if db.is_unique_violation() => DbError::McpServer(
            McpServerConflict::Name("an MCP server with this name already exists".into()),
        ),
        _ => DbError::Sqlx(error),
    }
}

/// Deletes a server no project enables and audits it; the credential reference it owns goes with
/// it, with its OAuth client and grant. A server in use is a [`DbError::Conflict`] naming the
/// projects.
pub async fn delete_mcp_server(pool: &PgPool, actor: Actor<'_>, id: Uuid) -> Result<(), DbError> {
    let mut tx = pool.begin().await?;
    let owned = lock_owned_credential(&mut tx, Some(id)).await?;
    let record = lock_server(&mut tx, id).await?;
    if !record.projects.is_empty() {
        return Err(DbError::Conflict(format!(
            "MCP server {} is enabled for {}; disable it there first.",
            record.input.name,
            record.projects.join(", ")
        )));
    }
    sqlx::query!("DELETE FROM mcp_servers WHERE id = $1", id)
        .execute(&mut *tx)
        .await?;
    if let Some(credential) = owned {
        sqlx::query!("DELETE FROM credential_refs WHERE id = $1", credential)
            .execute(&mut *tx)
            .await?;
    }
    let entry = NewAuditEntry::new(
        actor.principal.clone(),
        actor.roles.to_vec(),
        "mcp_server.delete",
        "mcp_server",
        &record.input.name,
    )
    .with_details(&serde_json::json!({
        "id": id,
        "owned_credential": owned.map(|_| owned_credential_name(&record.input.name)),
    }))?;
    write_audit_entry(&mut *tx, &entry).await?;
    publish(&mut *tx, &Notification::EgressPolicy).await?;
    tx.commit().await?;
    Ok(())
}

/// The ids of the servers enabled for `project_id`.
pub async fn project_mcp_server_ids(
    executor: impl PgExecutor<'_>,
    project_id: Uuid,
) -> Result<Vec<Uuid>, DbError> {
    Ok(sqlx::query_scalar!(
        "SELECT ps.server_id FROM project_mcp_servers ps
         JOIN mcp_servers s ON s.id = ps.server_id
         WHERE ps.project_id = $1 ORDER BY s.name",
        project_id
    )
    .fetch_all(executor)
    .await?)
}

/// Makes `server_ids` the servers enabled for the project and audits the change
/// (`project.mcp_servers_update`). A server id that does not exist is a [`DbError::NotFound`].
pub async fn set_project_mcp_servers(
    pool: &PgPool,
    actor: Actor<'_>,
    project_id: Uuid,
    server_ids: &[Uuid],
) -> Result<(), DbError> {
    let mut tx = pool.begin().await?;
    let key = crate::catalog::lock_project_key(&mut tx, project_id)
        .await?
        .ok_or_else(|| DbError::NotFound(format!("project `{project_id}`")))?;
    let before = enabled_names(&mut tx, project_id).await?;
    let known = sqlx::query_scalar!(
        r#"SELECT count(*) AS "count!" FROM mcp_servers WHERE id = ANY($1)"#,
        server_ids
    )
    .fetch_one(&mut *tx)
    .await?;
    let distinct: std::collections::HashSet<&Uuid> = server_ids.iter().collect();
    if usize::try_from(known).ok() != Some(distinct.len()) {
        return Err(DbError::NotFound("MCP server".into()));
    }
    sqlx::query!(
        "DELETE FROM project_mcp_servers WHERE project_id = $1 AND server_id <> ALL($2)",
        project_id,
        server_ids
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        "INSERT INTO project_mcp_servers (project_id, server_id)
         SELECT $1, id FROM mcp_servers WHERE id = ANY($2) ON CONFLICT DO NOTHING",
        project_id,
        server_ids
    )
    .execute(&mut *tx)
    .await?;
    let after = enabled_names(&mut tx, project_id).await?;
    let entry = NewAuditEntry::new(
        actor.principal.clone(),
        actor.roles.to_vec(),
        "project.mcp_servers_update",
        "project",
        &key,
    )
    .with_details(&serde_json::json!({ "id": project_id, "before": before, "after": after }))?;
    write_audit_entry(&mut *tx, &entry).await?;
    publish(&mut *tx, &Notification::EgressPolicy).await?;
    tx.commit().await?;
    Ok(())
}

async fn enabled_names(
    tx: &mut Transaction<'_, Postgres>,
    project_id: Uuid,
) -> Result<Vec<String>, DbError> {
    Ok(sqlx::query_scalar!(
        "SELECT s.name FROM project_mcp_servers ps JOIN mcp_servers s ON s.id = ps.server_id
         WHERE ps.project_id = $1 ORDER BY s.name",
        project_id
    )
    .fetch_all(&mut **tx)
    .await?)
}

/// The servers enabled for each of `project_ids` (`projects` of the records is empty). Projects
/// without an enabled server are left out.
pub async fn enabled_servers_of_projects(
    pool: &PgPool,
    project_ids: &[Uuid],
) -> Result<HashMap<Uuid, Vec<McpServerRecord>>, DbError> {
    let pairs = sqlx::query!(
        "SELECT ps.project_id, ps.server_id FROM project_mcp_servers ps
         JOIN mcp_servers s ON s.id = ps.server_id WHERE ps.project_id = ANY($1)
         ORDER BY s.name",
        project_ids
    )
    .fetch_all(pool)
    .await?;
    let wanted: Vec<Uuid> = pairs.iter().map(|pair| pair.server_id).collect();
    let mut servers: HashMap<Uuid, McpServerRecord> = HashMap::new();
    for mut record in load_servers(pool, Some(&wanted)).await? {
        record.projects.clear();
        servers.insert(record.id, record);
    }
    let mut by_project: HashMap<Uuid, Vec<McpServerRecord>> = HashMap::new();
    for pair in pairs {
        if let Some(record) = servers.get(&pair.server_id) {
            by_project
                .entry(pair.project_id)
                .or_default()
                .push(record.clone());
        }
    }
    Ok(by_project)
}

/// Names of the servers that use credential reference `credential_ref_id`, sorted.
pub async fn servers_using_credential(
    executor: impl PgExecutor<'_>,
    credential_ref_id: Uuid,
) -> Result<Vec<String>, DbError> {
    Ok(sqlx::query_scalar!(
        "SELECT name FROM mcp_servers WHERE credential_ref_id = $1 ORDER BY name",
        credential_ref_id
    )
    .fetch_all(executor)
    .await?)
}

/// Refuses a credential reference that an MCP server uses, naming the servers: projects and
/// model providers must not share a credential with one (the other direction of
/// [`save_mcp_server`]'s check).
pub(crate) async fn check_credential_not_used_by_a_server(
    conn: &mut sqlx::PgConnection,
    credential_ref_id: Uuid,
) -> Result<(), DbError> {
    let users = crate::catalog::credential_users(conn, credential_ref_id).await?;
    if users.mcp_servers.is_empty() {
        return Ok(());
    }
    Err(DbError::Conflict(format!(
        "credential `{}` is used by MCP server {}",
        users.name,
        users.mcp_servers.join(", ")
    )))
}

/// Refuses a credential reference that a project uses as its forge credential or that a model
/// provider uses, naming the first user found.
async fn check_credential_free_of_factory_use(
    conn: &mut sqlx::PgConnection,
    credential_ref_id: Uuid,
) -> Result<(), DbError> {
    let users = crate::catalog::credential_users(conn, credential_ref_id).await?;
    let message = if let Some(key) = users.projects.first() {
        format!(
            "credential `{}` is the forge credential of project {key}",
            users.name
        )
    } else if let Some(name) = users.model_providers.first() {
        format!(
            "credential `{}` is the credential of model provider {name}",
            users.name
        )
    } else {
        return Ok(());
    };
    Err(DbError::McpServer(McpServerConflict::Credential(message)))
}

fn scheme_columns(scheme: &McpCredentialScheme) -> (Option<&str>, Option<&str>, Option<&str>) {
    match scheme {
        McpCredentialScheme::Bearer => (None, None, None),
        McpCredentialScheme::Header { name, prefix } => (
            Some(name.as_str()),
            Some(prefix.as_str()).filter(|prefix| !prefix.is_empty()),
            None,
        ),
        McpCredentialScheme::Query { parameter } => (None, None, Some(parameter.as_str())),
    }
}

#[cfg(test)]
mod tests;
