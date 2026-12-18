//! Configuration records edited in the UI: credential references, projects and personas.
//!
//! Every create or update writes an audit entry with the before/after values in the same
//! transaction. Credential references hold a secret reference, never a value.

use df_core::webhooks::WebhookWake;
use df_core::{
    ApiUrl, CredentialKind, CredentialKindName, CredentialRef, CredentialRefId, Principal,
    SecretRef,
};
use df_core::{ContinuationSummary, ProjectImage, RewritePolicy, SubtaskMerge};
use df_sandbox_contract::glob::protected_glob;
use serde::Serialize;
use sqlx::{PgExecutor, PgPool, Postgres, Transaction};
use uuid::Uuid;

use crate::audit::{NewAuditEntry, write_audit_entry};
use crate::persona_keys::PublicSigningKey;
use crate::pool::DbError;
use crate::push_checks::{PushPolicy, save_push_policy};

mod mcp_oauth;
mod oauth;

pub use mcp_oauth::{McpClientSecret, McpOAuthInput, OwnedOAuth, owned_credential_name};
pub(crate) use mcp_oauth::{changed_meanwhile, write_owned};
pub(crate) use oauth::parse_reason;
pub use oauth::{
    INSTANCE_SUBJECT, OAuthCredentialInput, OAuthState, authorization_needed,
    clear_authorization_needed, credential_of_client, disconnect_oauth_credential,
    mark_authorization_needed, oauth_states, save_oauth_credential, store_connected,
};

/// The error of a model provider or MCP server save with a reference that is not a token: a
/// backstop behind the check of the form.
const NOT_A_TOKEN: &str = "This credential reference is not a token.";

/// Who performs a change; recorded in the audit entry.
#[derive(Debug, Clone, Copy)]
pub struct Actor<'a> {
    pub principal: &'a Principal,
    pub roles: &'a [String],
}

/// Fields of a credential reference. Serialized flat (`name`, `kind`, `secret_ref`, and for a
/// GitHub App `app_id`, `installation_id`, `api_url`) as the audit entry holds it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CredentialRefInput {
    pub name: String,
    #[serde(flatten)]
    pub kind: CredentialKind,
}

/// Fields of a project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProjectInput {
    pub key: String,
    pub name: String,
    pub repo_url: String,
    pub issue_tracker_url: Option<String>,
    /// Where the project image comes from.
    pub image: ProjectImage,
    pub base_branch: String,
    /// Command that starts the adapter inside the project image; empty means the instance's
    /// harness image and adapter are used.
    pub adapter_command: Vec<String>,
    pub forge_credential_id: Option<Uuid>,
    /// Whose reviews and mentions wake the project's tasks.
    pub webhook_wake: WebhookWake,
    /// Whether agents may rebase their task branch (`never` or `with-lease`).
    pub branch_rewrite_policy: RewritePolicy,
    /// Globs of the existing branches an agent may start tasks on (`create_task`).
    pub agent_branch_globs: Vec<String>,
    /// Who merges the pull requests of subtasks into their parent's branch.
    pub subtask_merge: SubtaskMerge,
    /// How the summary for a new run of a task is built.
    pub continuation_summary: ContinuationSummary,
}

/// A stored project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProjectRecord {
    pub id: Uuid,
    pub key: String,
    pub name: String,
    pub repo_url: String,
    pub issue_tracker_url: Option<String>,
    pub image: ProjectImage,
    pub base_branch: String,
    pub adapter_command: Vec<String>,
    pub forge_credential_id: Option<Uuid>,
    pub webhook_wake: WebhookWake,
    pub branch_rewrite_policy: RewritePolicy,
    pub agent_branch_globs: Vec<String>,
    pub subtask_merge: SubtaskMerge,
    pub continuation_summary: ContinuationSummary,
    /// Whether tasks exist.
    pub has_tasks: bool,
}

/// Fields of a persona.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PersonaInput {
    /// Unique, lowercase `[a-z0-9-]`; how tools address the persona.
    pub handle: String,
    pub display_name: String,
    /// Author and committer of the persona's commits; unique, lowercase.
    pub commit_email: String,
    /// Role and strengths, at most [`df_core::PERSONA_DESCRIPTION_MAX_CHARS`] characters; agents read it
    /// through `list_personas`.
    pub description: String,
    pub system_prompt: String,
    pub harness: String,
    pub model: String,
    pub model_provider_id: Uuid,
}

/// The unique parts of a persona identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PersonaField {
    Handle,
    CommitEmail,
}

impl std::fmt::Display for PersonaField {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Handle => "handle",
            Self::CommitEmail => "commit email",
        })
    }
}

/// A stored persona.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PersonaRecord {
    pub id: Uuid,
    pub handle: String,
    pub display_name: String,
    pub commit_email: String,
    pub description: String,
    pub system_prompt: String,
    pub harness: String,
    pub model: String,
    pub model_provider_id: Uuid,
    /// The public half of the signing key; `None` until the key exists.
    pub signing_key: Option<PublicSigningKey>,
}

impl From<&PersonaRecord> for PersonaInput {
    fn from(p: &PersonaRecord) -> Self {
        Self {
            handle: p.handle.clone(),
            display_name: p.display_name.clone(),
            commit_email: p.commit_email.clone(),
            description: p.description.clone(),
            system_prompt: p.system_prompt.clone(),
            harness: p.harness.clone(),
            model: p.model.clone(),
            model_provider_id: p.model_provider_id,
        }
    }
}

/// The columns of a persona row: the signing key is two nullable columns.
struct PersonaRow {
    id: Uuid,
    handle: String,
    display_name: String,
    commit_email: String,
    description: String,
    system_prompt: String,
    harness: String,
    model: String,
    model_provider_id: Uuid,
    signing_public_key: Option<String>,
    signing_fingerprint: Option<String>,
}

impl From<PersonaRow> for PersonaRecord {
    fn from(row: PersonaRow) -> Self {
        let signing_key = match (row.signing_public_key, row.signing_fingerprint) {
            (Some(public_key), Some(fingerprint)) => Some(PublicSigningKey {
                public_key,
                fingerprint,
            }),
            _ => None,
        };
        Self {
            id: row.id,
            handle: row.handle,
            display_name: row.display_name,
            commit_email: row.commit_email,
            description: row.description,
            system_prompt: row.system_prompt,
            harness: row.harness,
            model: row.model,
            model_provider_id: row.model_provider_id,
            signing_key,
        }
    }
}

/// The columns of a `credential_refs` row that make a [`CredentialRef`].
pub(crate) struct CredentialRow {
    pub(crate) id: Uuid,
    pub(crate) name: String,
    pub(crate) kind: String,
    /// `None` for an `oauth` reference.
    pub(crate) secret_ref: Option<String>,
    pub(crate) github_app_id: Option<i64>,
    pub(crate) github_installation_id: Option<i64>,
    pub(crate) github_api_url: Option<String>,
    /// The issuer of the OAuth client of an `oauth` reference (`LEFT JOIN oauth_clients`); `None`
    /// for another kind and for an `oauth` reference without client.
    pub(crate) oauth_issuer: Option<String>,
    /// The RFC 8707 resource of that client: set for an MCP server OAuth credential.
    pub(crate) oauth_resource: Option<String>,
}

impl CredentialRow {
    /// Takes the OAuth issuer and resource from `before`: the client is not touched by a save of
    /// the reference.
    fn keep_oauth_of(&mut self, before: Option<&Self>) {
        self.oauth_issuer = before.and_then(|b| b.oauth_issuer.clone());
        self.oauth_resource = before.and_then(|b| b.oauth_resource.clone());
    }

    /// The row of a `LEFT JOIN credential_refs`: `None` unless the join found a row.
    pub(crate) fn joined(
        id: Option<Uuid>,
        name: Option<String>,
        kind: Option<String>,
        secret_ref: Option<String>,
        github: (Option<i64>, Option<i64>, Option<String>),
        (oauth_issuer, oauth_resource): (Option<String>, Option<String>),
    ) -> Option<Self> {
        let (github_app_id, github_installation_id, github_api_url) = github;
        Some(Self {
            id: id?,
            name: name?,
            kind: kind?,
            secret_ref,
            github_app_id,
            github_installation_id,
            github_api_url,
            oauth_issuer,
            oauth_resource,
        })
    }
}

/// Builds a [`CredentialRef`] from its columns. A value that does not map is
/// [`DbError::InvalidData`] naming the credential reference id, never the stored text.
pub(crate) fn credential_ref(r: CredentialRow) -> Result<CredentialRef, DbError> {
    let id = r.id;
    let secret_ref = || {
        let text = r.secret_ref.as_deref().ok_or_else(|| {
            DbError::InvalidData(format!(
                "secret reference of credential reference `{id}` is missing"
            ))
        })?;
        SecretRef::parse(text).map_err(|error| {
            DbError::InvalidData(format!(
                "secret reference of credential reference `{id}`: {error}"
            ))
        })
    };
    let kind = match CredentialKindName::from_name(&r.kind) {
        Some(CredentialKindName::Token) => CredentialKind::Token {
            secret_ref: secret_ref()?,
        },
        Some(CredentialKindName::GitHubApp) => github_app_kind(id, secret_ref()?, &r)?,
        Some(CredentialKindName::OAuth) => {
            if r.secret_ref.is_some() {
                return Err(DbError::InvalidData(format!(
                    "credential reference `{id}` of kind oauth has a secret reference"
                )));
            }
            CredentialKind::OAuth {
                issuer: r.oauth_issuer,
                resource: r.oauth_resource,
            }
        }
        None => {
            return Err(DbError::InvalidData(format!(
                "unknown kind of credential reference `{id}`"
            )));
        }
    };
    Ok(CredentialRef {
        id: CredentialRefId::from_uuid(id),
        name: r.name,
        kind,
    })
}

fn github_app_kind(
    id: Uuid,
    secret_ref: SecretRef,
    r: &CredentialRow,
) -> Result<CredentialKind, DbError> {
    let missing = |what: &str| {
        DbError::InvalidData(format!("{what} of credential reference `{id}` is missing"))
    };
    let positive = |value: Option<i64>, what: &str| {
        value
            .and_then(|value| u64::try_from(value).ok())
            .ok_or_else(|| missing(what))
    };
    let api_url = r
        .github_api_url
        .as_deref()
        .ok_or_else(|| missing("API URL"))?;
    Ok(CredentialKind::GitHubApp {
        secret_ref,
        app_id: positive(r.github_app_id, "App ID")?,
        installation_id: positive(r.github_installation_id, "installation ID")?,
        api_url: ApiUrl::parse(api_url).map_err(|_invalid_url| {
            DbError::InvalidData(format!("API URL of credential reference `{id}` is invalid"))
        })?,
    })
}

impl TryFrom<CredentialRow> for CredentialRef {
    type Error = DbError;

    fn try_from(r: CredentialRow) -> Result<Self, DbError> {
        credential_ref(r)
    }
}

/// The values of `github_app_id`, `github_installation_id` and `github_api_url`.
type GithubColumns<'a> = (Option<i64>, Option<i64>, Option<&'a str>);

/// The GitHub App columns of `kind`; all `None` for a token.
fn github_columns(kind: &CredentialKind) -> Result<GithubColumns<'_>, DbError> {
    let CredentialKind::GitHubApp {
        app_id,
        installation_id,
        api_url,
        ..
    } = kind
    else {
        return Ok((None, None, None));
    };
    let to_i64 = |value: u64| {
        i64::try_from(value)
            .map_err(|_overflow| DbError::InvalidData("GitHub App ID out of range".into()))
    };
    Ok((
        Some(to_i64(*app_id)?),
        Some(to_i64(*installation_id)?),
        Some(api_url.as_str()),
    ))
}

/// A project row as `query_as!` reads it; the enum columns are parsed by [`ProjectRecord::try_from`].
struct ProjectRow {
    id: Uuid,
    key: String,
    name: String,
    repo_url: String,
    issue_tracker_url: Option<String>,
    image: Option<String>,
    image_source: String,
    base_branch: String,
    adapter_command: Vec<String>,
    forge_credential_id: Option<Uuid>,
    webhook_wake: String,
    branch_rewrite_policy: String,
    agent_branch_globs: Vec<String>,
    subtask_merge: String,
    continuation_summary: String,
    has_tasks: bool,
}

impl TryFrom<ProjectRow> for ProjectRecord {
    type Error = DbError;

    fn try_from(row: ProjectRow) -> Result<Self, DbError> {
        Ok(Self {
            id: row.id,
            key: row.key,
            name: row.name,
            repo_url: row.repo_url,
            issue_tracker_url: row.issue_tracker_url,
            image: ProjectImage::from_columns(&row.image_source, row.image)
                .map_err(|e| DbError::InvalidData(e.to_string()))?,
            base_branch: row.base_branch,
            adapter_command: row.adapter_command,
            forge_credential_id: row.forge_credential_id,
            webhook_wake: row.webhook_wake.parse()?,
            branch_rewrite_policy: row.branch_rewrite_policy.parse()?,
            agent_branch_globs: row.agent_branch_globs,
            subtask_merge: row.subtask_merge.parse()?,
            continuation_summary: row.continuation_summary.parse()?,
            has_tasks: row.has_tasks,
        })
    }
}

pub async fn list_credential_refs(pool: &PgPool) -> Result<Vec<CredentialRef>, DbError> {
    let rows = sqlx::query_as!(
        CredentialRow,
        r#"SELECT c.id, c.name, c.kind, c.secret_ref, c.github_app_id, c.github_installation_id,
                  c.github_api_url, o.issuer AS "oauth_issuer?", o.resource AS "oauth_resource?"
           FROM credential_refs c LEFT JOIN oauth_clients o ON o.credential_ref_id = c.id
           ORDER BY c.name"#,
    )
    .fetch_all(pool)
    .await?;
    rows.into_iter().map(TryInto::try_into).collect()
}

pub async fn get_credential_ref(
    executor: impl PgExecutor<'_>,
    id: Uuid,
) -> Result<Option<CredentialRef>, DbError> {
    let row = get_credential_row(executor, id).await?;
    row.map(TryInto::try_into).transpose()
}

async fn get_credential_row(
    executor: impl PgExecutor<'_>,
    id: Uuid,
) -> Result<Option<CredentialRow>, sqlx::Error> {
    sqlx::query_as!(
        CredentialRow,
        r#"SELECT c.id, c.name, c.kind, c.secret_ref, c.github_app_id, c.github_installation_id,
                  c.github_api_url, o.issuer AS "oauth_issuer?", o.resource AS "oauth_resource?"
           FROM credential_refs c LEFT JOIN oauth_clients o ON o.credential_ref_id = c.id
           WHERE c.id = $1"#,
        id
    )
    .fetch_optional(executor)
    .await
}

pub async fn list_projects(pool: &PgPool) -> Result<Vec<ProjectRecord>, DbError> {
    sqlx::query_as!(
        ProjectRow,
        r#"
        SELECT p.id, p.key, p.name, p.repo_url, p.issue_tracker_url, p.image, p.image_source,
               p.base_branch,
               p.adapter_command, p.forge_credential_id, p.webhook_wake, p.branch_rewrite_policy,
               p.agent_branch_globs, p.subtask_merge, p.continuation_summary,
               EXISTS (SELECT 1 FROM tasks t WHERE t.project_id = p.id) AS "has_tasks!"
        FROM projects p ORDER BY p.key
        "#
    )
    .fetch_all(pool)
    .await?
    .into_iter()
    .map(ProjectRecord::try_from)
    .collect()
}

pub async fn get_project_by_key(
    pool: &PgPool,
    key: &str,
) -> Result<Option<ProjectRecord>, DbError> {
    sqlx::query_as!(
        ProjectRow,
        r#"
        SELECT p.id, p.key, p.name, p.repo_url, p.issue_tracker_url, p.image, p.image_source,
               p.base_branch,
               p.adapter_command, p.forge_credential_id, p.webhook_wake, p.branch_rewrite_policy,
               p.agent_branch_globs, p.subtask_merge, p.continuation_summary,
               EXISTS (SELECT 1 FROM tasks t WHERE t.project_id = p.id) AS "has_tasks!"
        FROM projects p WHERE p.key = $1
        "#,
        key
    )
    .fetch_optional(pool)
    .await?
    .map(ProjectRecord::try_from)
    .transpose()
}

pub async fn get_project(
    executor: impl PgExecutor<'_>,
    id: Uuid,
) -> Result<Option<ProjectRecord>, DbError> {
    sqlx::query_as!(
        ProjectRow,
        r#"
        SELECT p.id, p.key, p.name, p.repo_url, p.issue_tracker_url, p.image, p.image_source,
               p.base_branch,
               p.adapter_command, p.forge_credential_id, p.webhook_wake, p.branch_rewrite_policy,
               p.agent_branch_globs, p.subtask_merge, p.continuation_summary,
               EXISTS (SELECT 1 FROM tasks t WHERE t.project_id = p.id) AS "has_tasks!"
        FROM projects p WHERE p.id = $1
        "#,
        id
    )
    .fetch_optional(executor)
    .await?
    .map(ProjectRecord::try_from)
    .transpose()
}

/// The `continuation_summary` setting of the project of `task_id`, `None` for an unknown task.
pub async fn continuation_summary_of_task(
    executor: impl PgExecutor<'_>,
    task_id: df_core::TaskId,
) -> Result<Option<ContinuationSummary>, DbError> {
    sqlx::query_scalar!(
        "SELECT p.continuation_summary FROM tasks t JOIN projects p ON p.id = t.project_id
         WHERE t.id = $1",
        task_id.as_uuid()
    )
    .fetch_optional(executor)
    .await?
    .map(|value| value.parse().map_err(DbError::from))
    .transpose()
}

pub async fn list_personas(pool: &PgPool) -> Result<Vec<PersonaRecord>, DbError> {
    Ok(sqlx::query_as!(
        PersonaRow,
        "SELECT id, handle, display_name, commit_email, description, system_prompt, harness, model,
                model_provider_id, signing_public_key, signing_fingerprint
         FROM personas ORDER BY handle"
    )
    .fetch_all(pool)
    .await?
    .into_iter()
    .map(PersonaRecord::from)
    .collect())
}

pub async fn get_persona(
    executor: impl PgExecutor<'_>,
    id: Uuid,
) -> Result<Option<PersonaRecord>, DbError> {
    Ok(sqlx::query_as!(
        PersonaRow,
        "SELECT id, handle, display_name, commit_email, description, system_prompt, harness, model,
                model_provider_id, signing_public_key, signing_fingerprint
         FROM personas WHERE id = $1",
        id
    )
    .fetch_optional(executor)
    .await?
    .map(PersonaRecord::from))
}

/// The id of the persona with `handle`.
pub async fn persona_id_by_handle(
    executor: impl PgExecutor<'_>,
    handle: &str,
) -> Result<Option<Uuid>, DbError> {
    Ok(
        sqlx::query_scalar!("SELECT id FROM personas WHERE handle = $1", handle)
            .fetch_optional(executor)
            .await?,
    )
}

/// Creates (`id` is `None`) or updates a credential reference and audits the change.
pub async fn save_credential_ref(
    pool: &PgPool,
    actor: Actor<'_>,
    id: Option<Uuid>,
    input: &CredentialRefInput,
) -> Result<CredentialRef, DbError> {
    let (github_app_id, github_installation_id, github_api_url) = github_columns(&input.kind)?;
    let mut tx = pool.begin().await?;
    let before: Option<CredentialRow> = match id {
        Some(id) => Some(
            sqlx::query_as!(
                CredentialRow,
                r#"SELECT c.id, c.name, c.kind, c.secret_ref, c.github_app_id,
                          c.github_installation_id, c.github_api_url, o.issuer AS "oauth_issuer?",
                          o.resource AS "oauth_resource?"
                   FROM credential_refs c LEFT JOIN oauth_clients o ON o.credential_ref_id = c.id
                   WHERE c.id = $1 FOR UPDATE OF c"#,
                id
            )
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| DbError::NotFound(format!("credential reference `{id}`")))?,
        ),
        None => None,
    };
    if let Some(b) = &before {
        refuse_kind_change_of_connected(b, &input.kind)?;
    }
    if let Some(b) = &before
        && !matches!(input.kind, CredentialKind::Token { .. })
    {
        check_users_accept_only_tokens(&mut tx, b.id).await?;
    }
    let mut row: CredentialRow = match &before {
        Some(b) => {
            sqlx::query_as!(
                CredentialRow,
                r#"
                UPDATE credential_refs
                SET name = $2, secret_ref = $3, kind = $4, github_app_id = $5,
                    github_installation_id = $6, github_api_url = $7, updated_at = now()
                WHERE id = $1
                RETURNING id AS "id!", name AS "name!", kind AS "kind!",
                          secret_ref AS "secret_ref?", github_app_id, github_installation_id,
                          github_api_url, NULL::text AS "oauth_issuer?",
                          NULL::text AS "oauth_resource?"
                "#,
                b.id,
                input.name,
                input.kind.secret_ref().map(SecretRef::as_str),
                input.kind.kind_name().as_str(),
                github_app_id,
                github_installation_id,
                github_api_url
            )
            .fetch_one(&mut *tx)
            .await
        }
        None => {
            sqlx::query_as!(
                CredentialRow,
                r#"
                INSERT INTO credential_refs (id, name, secret_ref, kind, github_app_id,
                                             github_installation_id, github_api_url)
                VALUES ($1, $2, $3, $4, $5, $6, $7)
                RETURNING id AS "id!", name AS "name!", kind AS "kind!",
                          secret_ref AS "secret_ref?", github_app_id, github_installation_id,
                          github_api_url, NULL::text AS "oauth_issuer?",
                          NULL::text AS "oauth_resource?"
                "#,
                Uuid::now_v7(),
                input.name,
                input.kind.secret_ref().map(SecretRef::as_str),
                input.kind.kind_name().as_str(),
                github_app_id,
                github_installation_id,
                github_api_url
            )
            .fetch_one(&mut *tx)
            .await
        }
    }
    .map_err(|e| conflict_or(e, "a credential reference with this name already exists"))?;
    // The issuer is the client's, which this statement does not touch.
    row.keep_oauth_of(before.as_ref());

    let before_input = before
        .map(|b| {
            CredentialRef::try_from(b).map(|b| CredentialRefInput {
                name: b.name,
                kind: b.kind,
            })
        })
        .transpose()?;
    audit(
        &mut tx,
        actor,
        "credential_ref",
        &row.name,
        row.id,
        before_input.as_ref(),
        input,
    )
    .await?;
    tx.commit().await?;
    row.try_into()
}

/// The error of a kind change to or from `oauth`.
pub const KIND_FIXED: &str = "Create a new credential reference for another kind.";

/// Refuses a kind change of the stored reference `before` to or from a kind that a flow connects:
/// a change from it would drop its OAuth client and grants, one to it would need a client from
/// nothing.
fn refuse_kind_change_of_connected(
    before: &CredentialRow,
    new_kind: &CredentialKind,
) -> Result<(), DbError> {
    let connected = CredentialKindName::from_name(&before.kind)
        .is_some_and(CredentialKindName::is_connected_by_flow);
    if connected != new_kind.is_connected_by_flow() {
        return Err(DbError::CredentialKind(KIND_FIXED.into()));
    }
    Ok(())
}

/// Refuses a kind other than `token` for a reference that a model provider or an MCP server uses,
/// naming the first one. The caller holds the row lock of the reference.
async fn check_users_accept_only_tokens(
    conn: &mut sqlx::PgConnection,
    id: Uuid,
) -> Result<(), DbError> {
    let users = credential_users(conn, id).await?;
    let message = if let Some(name) = users.model_providers.first() {
        format!("Model provider {name} uses this reference and accepts only tokens.")
    } else if let Some(name) = users.mcp_servers.first() {
        format!("MCP server {name} uses this reference and accepts only tokens.")
    } else {
        return Ok(());
    };
    Err(DbError::CredentialKind(message))
}

/// Locks credential reference `id` against a kind change until the transaction ends and refuses
/// it unless it is a token: model providers and MCP servers accept only tokens. A missing
/// reference passes; the foreign key refuses it.
pub(crate) async fn lock_token_credential(
    conn: &mut sqlx::PgConnection,
    id: Uuid,
) -> Result<(), DbError> {
    let kind = sqlx::query_scalar!(
        "SELECT kind FROM credential_refs WHERE id = $1 FOR SHARE",
        id
    )
    .fetch_optional(&mut *conn)
    .await?;
    match kind.as_deref().map(CredentialKindName::from_name) {
        None | Some(Some(CredentialKindName::Token)) => Ok(()),
        Some(_) => Err(DbError::CredentialKind(NOT_A_TOKEN.into())),
    }
}

/// What uses a credential reference, as the guards of the MCP servers need it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CredentialUsers {
    /// The name of the credential reference.
    pub(crate) name: String,
    /// Keys of the projects that use it as their forge credential, sorted.
    pub(crate) projects: Vec<String>,
    /// Names of the model providers that use it, sorted.
    pub(crate) model_providers: Vec<String>,
    /// Names of the MCP servers that use it, sorted.
    pub(crate) mcp_servers: Vec<String>,
}

/// The users of credential reference `id`; the reference not existing is a
/// [`DbError::NotFound`].
pub(crate) async fn credential_users(
    conn: &mut sqlx::PgConnection,
    id: Uuid,
) -> Result<CredentialUsers, DbError> {
    let name = sqlx::query_scalar!("SELECT name FROM credential_refs WHERE id = $1", id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or_else(|| DbError::NotFound(format!("credential reference `{id}`")))?;
    let projects = sqlx::query_scalar!(
        "SELECT key FROM projects WHERE forge_credential_id = $1 ORDER BY key",
        id
    )
    .fetch_all(&mut *conn)
    .await?;
    Ok(CredentialUsers {
        name,
        projects,
        model_providers: crate::model_providers::names_using_credential(&mut *conn, id).await?,
        mcp_servers: crate::mcp_servers::servers_using_credential(&mut *conn, id).await?,
    })
}

/// `project DF`, `projects DF, WEB`; empty for no `names`.
fn named(singular: &str, plural: &str, names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => format!("{singular} {one}"),
        several => format!("{plural} {}", several.join(", ")),
    }
}

/// Deletes credential reference `id` that nothing uses and audits it (`credential_ref.delete`);
/// an `oauth` reference takes its OAuth client and grant with it, without a request to the
/// authorization server. The secret behind a reference stays in the secret store. A reference a
/// project, model provider or MCP server uses, or an MCP server owns, is a
/// [`DbError::CredentialInUse`] naming them.
pub async fn delete_credential_ref(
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
    .ok_or_else(|| DbError::NotFound(format!("credential reference `{id}`")))?;
    let in_use = |text: String| DbError::CredentialInUse(text);
    if let Some(owner) = crate::mcp_servers::owner_of(&mut *tx, id).await? {
        return Err(in_use(format!(
            "Credential reference {} belongs to MCP server {}. Delete the MCP server instead.",
            row.name, owner.name
        )));
    }
    let users = credential_users(&mut tx, id).await?;
    if !users.mcp_servers.is_empty() {
        return Err(in_use(format!(
            "{} {} this credential reference.",
            named("MCP server", "MCP servers", &users.mcp_servers),
            if users.mcp_servers.len() == 1 {
                "uses"
            } else {
                "use"
            }
        )));
    }
    let parts: Vec<String> = [
        named("project", "projects", &users.projects),
        named("model provider", "model providers", &users.model_providers),
    ]
    .into_iter()
    .filter(|part| !part.is_empty())
    .collect();
    if !parts.is_empty() {
        return Err(in_use(format!(
            "Credential reference {} is used by {}.",
            row.name,
            parts.join(" and ")
        )));
    }
    sqlx::query!("DELETE FROM credential_refs WHERE id = $1", id)
        .execute(&mut *tx)
        .await?;
    // No foreign key can refuse here: the row lock above conflicts with the key share lock every
    // new reference to the row takes, so a concurrent assignment either committed before the user
    // check (and was seen) or waits and fails on its own foreign key after this commit.
    let entry = NewAuditEntry::new(
        actor.principal.clone(),
        actor.roles.to_vec(),
        "credential_ref.delete",
        "credential_ref",
        &row.name,
    )
    .with_details(&serde_json::json!({ "id": id, "name": row.name, "kind": row.kind }))?;
    write_audit_entry(&mut *tx, &entry).await?;
    tx.commit().await?;
    Ok(())
}

/// The key of project `id`, locking its row for the transaction; `None` if there is no such
/// project.
pub(crate) async fn lock_project_key(
    conn: &mut sqlx::PgConnection,
    id: Uuid,
) -> Result<Option<String>, DbError> {
    Ok(
        sqlx::query_scalar!("SELECT key FROM projects WHERE id = $1 FOR UPDATE", id)
            .fetch_optional(&mut *conn)
            .await?,
    )
}

/// Creates or updates a project and audits the change. Changing the key of an existing project
/// is a [`DbError::Conflict`].
pub async fn save_project(
    pool: &PgPool,
    actor: Actor<'_>,
    id: Option<Uuid>,
    input: &ProjectInput,
) -> Result<ProjectRecord, DbError> {
    save_project_checked(pool, actor, id, input, &|_, _| true).await
}

/// Like [`save_project`], and refuses the forge credential unless `fits` accepts its kind for the
/// repository URL ([`DbError::CredentialOnAnotherForge`]). The check runs under a share lock of the
/// credential reference, so an edit of its Forgejo instance that runs at the same time cannot leave
/// a project with a credential that does not fit.
pub async fn save_project_checked(
    pool: &PgPool,
    actor: Actor<'_>,
    id: Option<Uuid>,
    input: &ProjectInput,
    fits: &CredentialFit<'_>,
) -> Result<ProjectRecord, DbError> {
    let mut tx = pool.begin().await?;
    let record = save_project_in(&mut tx, actor, id, input, fits, None).await?;
    tx.commit().await?;
    Ok(record)
}

/// Updates project `id` like [`save_project_checked`]; the push policy
/// ([`push_checks::save_push_policy`](crate::push_checks)) and the skills are stored only when
/// given. `skills` become the skills of the project in the same
/// transaction, and the one audit entry holds the skill list before and after next to the fields.
/// An unknown skill is a [`DbError::NotFound`] and nothing is saved.
pub async fn update_project_checked(
    pool: &PgPool,
    actor: Actor<'_>,
    id: Uuid,
    input: &ProjectInput,
    push_policy: Option<&PushPolicy>,
    skills: Option<&[Uuid]>,
    fits: &CredentialFit<'_>,
) -> Result<ProjectRecord, DbError> {
    let mut tx = pool.begin().await?;
    let record = save_project_in(&mut tx, actor, Some(id), input, fits, skills).await?;
    if let Some(policy) = push_policy {
        save_push_policy(&mut tx, actor, record.id, &record.key, policy).await?;
    }
    tx.commit().await?;
    Ok(record)
}

/// Whether a forge credential of the kind may act on the repository URL.
pub type CredentialFit<'a> = dyn Fn(&CredentialKind, &str) -> bool + Sync + 'a;

/// Locks the forge credential of `input` against a change and refuses one that does not fit.
async fn check_forge_credential_fits(
    tx: &mut Transaction<'_, Postgres>,
    input: &ProjectInput,
    fits: &CredentialFit<'_>,
) -> Result<(), DbError> {
    let Some(credential) = input.forge_credential_id else {
        return Ok(());
    };
    sqlx::query!(
        "SELECT id FROM credential_refs WHERE id = $1 FOR SHARE",
        credential
    )
    .fetch_optional(&mut **tx)
    .await?;
    let Some(row) = get_credential_row(&mut **tx, credential).await? else {
        return Ok(()); // the foreign key refuses it
    };
    if fits(&credential_ref(row)?.kind, &input.repo_url) {
        Ok(())
    } else {
        Err(DbError::CredentialOnAnotherForge)
    }
}

async fn save_project_in(
    tx: &mut Transaction<'_, Postgres>,
    actor: Actor<'_>,
    id: Option<Uuid>,
    input: &ProjectInput,
    fits: &CredentialFit<'_>,
    skills: Option<&[Uuid]>,
) -> Result<ProjectRecord, DbError> {
    check_forge_credential_fits(tx, input, fits).await?;
    let before: Option<ProjectRecord> = match id {
        Some(id) => {
            sqlx::query!("SELECT 1 AS one FROM projects WHERE id = $1 FOR UPDATE", id)
                .fetch_optional(&mut **tx)
                .await?
                .ok_or_else(|| DbError::NotFound(format!("project `{id}`")))?;
            Some(
                get_project(&mut **tx, id)
                    .await?
                    .ok_or_else(|| DbError::NotFound(format!("project `{id}`")))?,
            )
        }
        None => None,
    };
    for glob in &input.agent_branch_globs {
        protected_glob(glob)
            .map_err(|error| DbError::InvalidData(format!("agent branch `{glob}`: {error}")))?;
    }
    if let Some(credential) = input.forge_credential_id {
        crate::mcp_servers::check_credential_not_used_by_a_server(tx, credential).await?;
    }
    // The key is set at creation and never changes: task keys (DF-1) and branches derive from it.
    if let Some(b) = &before
        && b.key != input.key
    {
        return Err(DbError::Conflict(
            "the key cannot change after creation".into(),
        ));
    }
    let row_id = match &before {
        Some(b) => {
            sqlx::query_scalar!(
                r#"
                UPDATE projects SET key = $2, name = $3, repo_url = $4, issue_tracker_url = $5,
                    image = $6, base_branch = $7, forge_credential_id = $8, adapter_command = $9,
                    webhook_wake = $10, branch_rewrite_policy = $11, agent_branch_globs = $12,
                    subtask_merge = $13, image_source = $14, continuation_summary = $15,
                    updated_at = now()
                WHERE id = $1 RETURNING id
                "#,
                b.id,
                input.key,
                input.name,
                input.repo_url,
                input.issue_tracker_url,
                input.image.reference(),
                input.base_branch,
                input.forge_credential_id,
                &input.adapter_command,
                input.webhook_wake.as_str(),
                input.branch_rewrite_policy.as_str(),
                &input.agent_branch_globs,
                input.subtask_merge.as_str(),
                input.image.source(),
                input.continuation_summary.as_str()
            )
            .fetch_one(&mut **tx)
            .await
        }
        None => {
            sqlx::query_scalar!(
                r#"
                INSERT INTO projects (id, key, name, repo_url, issue_tracker_url, image,
                    base_branch, forge_credential_id, adapter_command, webhook_wake,
                    branch_rewrite_policy, agent_branch_globs, subtask_merge, image_source,
                    continuation_summary)
                VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15)
                RETURNING id
                "#,
                Uuid::now_v7(),
                input.key,
                input.name,
                input.repo_url,
                input.issue_tracker_url,
                input.image.reference(),
                input.base_branch,
                input.forge_credential_id,
                &input.adapter_command,
                input.webhook_wake.as_str(),
                input.branch_rewrite_policy.as_str(),
                &input.agent_branch_globs,
                input.subtask_merge.as_str(),
                input.image.source(),
                input.continuation_summary.as_str()
            )
            .fetch_one(&mut **tx)
            .await
        }
    }
    .map_err(|e| conflict_or(e, "a project with this key already exists"))?;

    let record = get_project(&mut **tx, row_id)
        .await?
        .ok_or_else(|| DbError::NotFound(format!("project `{row_id}`")))?;
    let before_input = before.as_ref().map(project_input);
    let owner = (SkillOwner::Project, record.key.as_str(), record.id);
    audit_with_skills(tx, actor, owner, before_input.as_ref(), input, skills).await?;
    follow_image_source(tx, actor, before.as_ref(), &record).await?;
    Ok(record)
}

/// Switching a project to "Build from repository" starts a build; switching it away cancels its
/// active build and keeps the history.
async fn follow_image_source(
    tx: &mut Transaction<'_, Postgres>,
    actor: Actor<'_>,
    before: Option<&ProjectRecord>,
    record: &ProjectRecord,
) -> Result<(), DbError> {
    let built_before = before.is_some_and(|b| b.image == ProjectImage::Build);
    match (built_before, record.image == ProjectImage::Build) {
        (false, true) => {
            crate::image_builds::start_build_in(tx, actor, record.id).await?;
        }
        (true, false) => crate::image_builds::cancel_active_in(tx, actor, record.id).await?,
        _ => {}
    }
    Ok(())
}

/// Creates or updates a persona and audits the change.
pub async fn save_persona(
    pool: &PgPool,
    actor: Actor<'_>,
    id: Option<Uuid>,
    input: &PersonaInput,
) -> Result<PersonaRecord, DbError> {
    save_persona_with_skills(pool, actor, id, input, None).await
}

/// [`save_persona`] that also makes `skills` the skills of the persona in the same transaction;
/// the one audit entry then holds the skill list before and after next to the fields. An unknown
/// skill is a [`DbError::NotFound`] and nothing is saved.
pub async fn save_persona_with_skills(
    pool: &PgPool,
    actor: Actor<'_>,
    id: Option<Uuid>,
    input: &PersonaInput,
    skills: Option<&[Uuid]>,
) -> Result<PersonaRecord, DbError> {
    let input = &validated(input)?;
    check_persona_model(pool, input).await?;
    let mut tx = pool.begin().await?;
    let before: Option<PersonaRecord> = match id {
        Some(id) => Some(
            sqlx::query_as!(
                PersonaRow,
                "SELECT id, handle, display_name, commit_email, description, system_prompt,
                        harness, model, model_provider_id, signing_public_key,
                        signing_fingerprint
                 FROM personas WHERE id = $1 FOR UPDATE",
                id
            )
            .fetch_optional(&mut *tx)
            .await?
            .map(PersonaRecord::from)
            .ok_or_else(|| DbError::NotFound(format!("persona `{id}`")))?,
        ),
        None => None,
    };
    check_persona_identity_free(&mut tx, before.as_ref().map(|b| b.id), input).await?;
    let record_id = match &before {
        Some(b) => {
            sqlx::query_scalar!(
                r#"
                UPDATE personas SET handle = $8, display_name = $2, commit_email = $9,
                    system_prompt = $3, harness = $4, model = $5, model_provider_id = $6,
                    description = $7, updated_at = now()
                WHERE id = $1 RETURNING id
                "#,
                b.id,
                input.display_name,
                input.system_prompt,
                input.harness,
                input.model,
                input.model_provider_id,
                input.description,
                input.handle,
                input.commit_email
            )
            .fetch_one(&mut *tx)
            .await
        }
        None => {
            sqlx::query_scalar!(
                r#"
                INSERT INTO personas (id, display_name, system_prompt, harness, model,
                    model_provider_id, description, handle, commit_email)
                VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) RETURNING id
                "#,
                Uuid::now_v7(),
                input.display_name,
                input.system_prompt,
                input.harness,
                input.model,
                input.model_provider_id,
                input.description,
                input.handle,
                input.commit_email
            )
            .fetch_one(&mut *tx)
            .await
        }
    }
    // The check above names the holder; this catches a concurrent save.
    .map_err(|e| {
        conflict_or(
            e,
            "a persona with this handle or commit email already exists",
        )
    })?;
    let record = get_persona(&mut *tx, record_id)
        .await?
        .ok_or_else(|| DbError::NotFound(format!("persona `{record_id}`")))?;

    let before_input = before.as_ref().map(PersonaInput::from);
    let owner = (SkillOwner::Persona, record.handle.as_str(), record.id);
    audit_with_skills(&mut tx, actor, owner, before_input.as_ref(), input, skills).await?;
    crate::minion::after_persona_save(&mut tx, &record).await?;
    tx.commit().await?;
    Ok(record)
}

/// Writes `description` of the persona `id` if it is still empty and the system prompt still is
/// `system_prompt`, the one the generating job read. Returns whether it wrote. Never replaces
/// text: a human who wrote a description, or changed the prompt, in the meantime wins.
pub async fn fill_empty_persona_description(
    pool: &PgPool,
    id: Uuid,
    system_prompt: &str,
    description: &str,
) -> Result<bool, DbError> {
    Ok(sqlx::query!(
        "UPDATE personas SET description = $2, updated_at = now() \
         WHERE id = $1 AND description = '' AND system_prompt = $3",
        id,
        description,
        system_prompt
    )
    .execute(pool)
    .await?
    .rows_affected()
        > 0)
}

/// The personas with an empty description and a system prompt, in handle order: the ones the
/// minion fills when it is turned on.
pub async fn personas_awaiting_description(
    conn: &mut sqlx::PgConnection,
) -> Result<Vec<Uuid>, DbError> {
    Ok(sqlx::query_scalar!(
        "SELECT id FROM personas WHERE description = '' AND system_prompt <> '' ORDER BY handle"
    )
    .fetch_all(&mut *conn)
    .await?)
}

/// Validates `input` through `PersonaIdentity::new` and the description limit; returns it with the
/// normalized identity (trimmed name, lower-case email).
fn validated(input: &PersonaInput) -> Result<PersonaInput, DbError> {
    if input.description.chars().count() > df_core::PERSONA_DESCRIPTION_MAX_CHARS {
        return Err(DbError::InvalidData(format!(
            "the description is longer than {} characters",
            df_core::PERSONA_DESCRIPTION_MAX_CHARS
        )));
    }
    let identity =
        df_core::PersonaIdentity::new(&input.handle, &input.display_name, &input.commit_email)
            .map_err(DbError::InvalidPersonaIdentity)?;
    Ok(PersonaInput {
        handle: identity.handle,
        display_name: identity.display_name,
        commit_email: identity.commit_email,
        ..input.clone()
    })
}

/// Fails with the holder's handle when another persona uses the handle or the commit email.
async fn check_persona_identity_free(
    tx: &mut Transaction<'_, Postgres>,
    own_id: Option<Uuid>,
    input: &PersonaInput,
) -> Result<(), DbError> {
    let taken = sqlx::query!(
        r#"
        SELECT handle, (handle = $2) AS "same_handle!"
        FROM personas
        WHERE (handle = $2 OR commit_email = $3) AND id IS DISTINCT FROM $1
        ORDER BY (handle = $2) DESC
        LIMIT 1
        "#,
        own_id,
        input.handle,
        input.commit_email
    )
    .fetch_optional(&mut **tx)
    .await?;
    match taken {
        Some(row) => Err(DbError::PersonaFieldTaken {
            field: if row.same_handle {
                PersonaField::Handle
            } else {
                PersonaField::CommitEmail
            },
            holder: row.handle,
        }),
        None => Ok(()),
    }
}

/// The persona's model must be a model of its provider that the harness can use.
async fn check_persona_model(pool: &PgPool, input: &PersonaInput) -> Result<(), DbError> {
    let provider = crate::model_providers::get_model_provider(pool, input.model_provider_id)
        .await?
        .ok_or_else(|| {
            DbError::NotFound(format!("model provider `{}`", input.model_provider_id))
        })?;
    let model = provider.model(&input.model).ok_or_else(|| {
        DbError::ModelConflict(format!(
            "{} is not a model of provider {}.",
            input.model, provider.input.name
        ))
    })?;
    df_core::harness::check_compatible(&input.harness, model.wire_api, provider.input.scheme)
        .map_err(|e| DbError::ModelConflict(e.to_string()))
}

pub(crate) fn project_input(p: &ProjectRecord) -> ProjectInput {
    ProjectInput {
        key: p.key.clone(),
        name: p.name.clone(),
        repo_url: p.repo_url.clone(),
        issue_tracker_url: p.issue_tracker_url.clone(),
        image: p.image.clone(),
        base_branch: p.base_branch.clone(),
        adapter_command: p.adapter_command.clone(),
        forge_credential_id: p.forge_credential_id,
        webhook_wake: p.webhook_wake,
        branch_rewrite_policy: p.branch_rewrite_policy,
        agent_branch_globs: p.agent_branch_globs.clone(),
        subtask_merge: p.subtask_merge,
        continuation_summary: p.continuation_summary,
    }
}

/// Maps a unique-constraint violation to [`DbError::Conflict`].
pub(crate) fn conflict_or(err: sqlx::Error, message: &str) -> DbError {
    match &err {
        sqlx::Error::Database(db) if db.is_unique_violation() => DbError::Conflict(message.into()),
        _ => DbError::Sqlx(err),
    }
}

/// Writes `<resource>.create` or `<resource>.update` with `{before, after}` details.
pub(crate) async fn audit<T: Serialize>(
    tx: &mut Transaction<'_, Postgres>,
    actor: Actor<'_>,
    resource: &str,
    label: &str,
    id: Uuid,
    before: Option<&T>,
    after: &T,
) -> Result<(), DbError> {
    write_audit(tx, actor, (resource, label, id), before, after, None).await
}

/// The kind of owner whose skills an audited save replaces; it also names the audited resource.
#[derive(Debug, Clone, Copy)]
pub(crate) enum SkillOwner {
    Persona,
    Project,
}

impl SkillOwner {
    fn resource(self) -> &'static str {
        match self {
            Self::Persona => "persona",
            Self::Project => "project",
        }
    }
}

/// [`audit`] of the owner `(owner, label, id)`. With `skills` it first makes them the skills of
/// the owner and puts the skill list before and after into both sides of the entry: one
/// transaction, one entry.
pub(crate) async fn audit_with_skills<T: Serialize>(
    tx: &mut Transaction<'_, Postgres>,
    actor: Actor<'_>,
    (owner, label, id): (SkillOwner, &str, Uuid),
    before: Option<&T>,
    after: &T,
    skills: Option<&[Uuid]>,
) -> Result<(), DbError> {
    let change = match (skills, owner) {
        (Some(ids), SkillOwner::Persona) => {
            Some(crate::skills::replace_persona_skills(tx, id, ids).await?)
        }
        (Some(ids), SkillOwner::Project) => {
            Some(crate::skills::replace_project_skills(tx, id, ids).await?)
        }
        (None, _) => None,
    };
    write_audit(
        tx,
        actor,
        (owner.resource(), label, id),
        before,
        after,
        change,
    )
    .await
}

async fn write_audit<T: Serialize>(
    tx: &mut Transaction<'_, Postgres>,
    actor: Actor<'_>,
    (resource, label, id): (&str, &str, Uuid),
    before: Option<&T>,
    after: &T,
    skills: Option<crate::skills::SkillsChange>,
) -> Result<(), DbError> {
    let action = format!(
        "{resource}.{}",
        if before.is_some() { "update" } else { "create" }
    );
    let mut before = serde_json::to_value(before)?;
    let mut after = serde_json::to_value(after)?;
    if let Some(change) = skills {
        for (side, names) in [(&mut before, &change.before), (&mut after, &change.after)] {
            if let Some(object) = side.as_object_mut() {
                object.insert("skills".into(), serde_json::json!(names));
            }
        }
    }
    let entry = NewAuditEntry::new(
        actor.principal.clone(),
        actor.roles.to_vec(),
        action,
        resource,
        label,
    )
    .with_details(&serde_json::json!({ "id": id, "before": before, "after": after }))?;
    write_audit_entry(&mut **tx, &entry).await?;
    Ok(())
}

#[cfg(test)]
mod credential_migration_tests;

#[cfg(test)]
mod credential_kind_tests;

#[cfg(test)]
mod kind_migration_tests;

#[cfg(test)]
mod mcp_owner_migration_tests;

#[cfg(test)]
mod credential_delete_tests;

#[cfg(test)]
mod identity_migration_tests;

#[cfg(test)]
mod tests;
