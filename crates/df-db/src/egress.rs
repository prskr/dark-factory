//! Egress allowlist persistence operations.
//!
//! Changes to entries write an audit entry and publish `egress_policy` in the transaction that
//! changes them, so the notification reaches the gateways only for committed changes.

use df_core::{CredentialRef, RequestId, RewritePolicy, RunState};
use serde::Serialize;
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

use crate::audit::{NewAuditEntry, write_audit_entry};
use crate::catalog::{Actor, CredentialRow, credential_ref};
use crate::notify::{Notification, publish};
use crate::pool::DbError;
use crate::requests::Scope;
use crate::runs::state_list;

mod deny;
mod update;

pub use deny::{add_deny_rule, create_deny_rule, deny_patterns, deny_rule_for};
pub use update::{make_global, update_entry};

/// Key of the transaction-level advisory lock that serializes `http-host` entry creation with
/// denial handling (iter2-egress-approvals design D2, D3).
const ALLOWLIST_LOCK_KEY: i64 = 0x6466_5f65_6772_6573; // "df_egres"

/// What an allowlist entry allows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum EntryKind {
    /// Outbound HTTP(S) to a hostname (or `*.suffix`) and port through the gateway proxy.
    HttpHost { host: String, port: u16 },
    /// Direct access to an in-cluster Service.
    ClusterService {
        namespace: String,
        service: String,
        ports: Vec<u16>,
        allow_dns: bool,
    },
    /// A deny rule: a silencer for one host (or `*.suffix`) on every port, instance scope only.
    /// It does not change what the gateway allows.
    HttpDeny { host: String },
}

/// A stored allowlist entry: `project_key` is set for project scope, `task_key` for task scope,
/// neither for instance scope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EntryRecord {
    pub id: Uuid,
    pub project_key: Option<String>,
    pub task_key: Option<String>,
    /// The id and the project of the task of a task rule; not part of the audit details.
    #[serde(skip)]
    pub task_id: Option<Uuid>,
    #[serde(skip)]
    pub task_project_key: Option<String>,
    #[serde(flatten)]
    pub kind: EntryKind,
}

struct EntryRow {
    id: Uuid,
    project_key: Option<String>,
    task_key: Option<String>,
    task_id: Option<Uuid>,
    task_project_key: Option<String>,
    kind: String,
    host: Option<String>,
    port: Option<i32>,
    namespace: Option<String>,
    service: Option<String>,
    ports: Vec<i32>,
    allow_dns: bool,
}

impl TryFrom<EntryRow> for EntryRecord {
    type Error = DbError;

    fn try_from(row: EntryRow) -> Result<Self, DbError> {
        let corrupt = |what: &str| DbError::InvalidData(format!("egress entry {}: {what}", row.id));
        let kind = match row.kind.as_str() {
            "http-host" => EntryKind::HttpHost {
                host: row.host.clone().ok_or_else(|| corrupt("no host"))?,
                port: row.port.ok_or_else(|| corrupt("no port")).and_then(|p| {
                    port_from_db(p).map_err(|_out_of_range| corrupt("invalid port"))
                })?,
            },
            "cluster-service" => EntryKind::ClusterService {
                namespace: row
                    .namespace
                    .clone()
                    .ok_or_else(|| corrupt("no namespace"))?,
                service: row.service.clone().ok_or_else(|| corrupt("no service"))?,
                ports: row
                    .ports
                    .iter()
                    .map(|p| port_from_db(*p).map_err(|_out_of_range| corrupt("invalid port")))
                    .collect::<Result<_, _>>()?,
                allow_dns: row.allow_dns,
            },
            "http-deny" => EntryKind::HttpDeny {
                host: row.host.clone().ok_or_else(|| corrupt("no host"))?,
            },
            other => return Err(corrupt(&format!("unknown kind `{other}`"))),
        };
        Ok(Self {
            id: row.id,
            project_key: row.project_key,
            task_key: row.task_key,
            task_id: row.task_id,
            task_project_key: row.task_project_key,
            kind,
        })
    }
}

/// An active run with a sandbox address, as the policy snapshot needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveRun {
    pub run_id: Uuid,
    pub pod_ip: String,
    pub task_id: Uuid,
    pub task_key: String,
    pub run_number: i64,
    pub project_id: Uuid,
    pub project_key: String,
    pub persona_id: Uuid,
    pub repo_url: String,
    /// The task's effective base branch (`tasks.base_branch` before the project's).
    pub base_branch: String,
    /// The task's stored branch, without `refs/heads/`.
    pub task_branch: String,
    pub rewrite_policy: RewritePolicy,
    /// The persona identity the run commits with, frozen at the run's start.
    pub commit_identity: df_core::CommitIdentity,
    /// The persona's current public signing key (OpenSSH format), read live; `None` while it has
    /// no key.
    pub signing_public_key: Option<String>,
    /// The project's forge credential, if it has one.
    pub forge_credential: Option<CredentialRef>,
    /// The task's workspace is read-only (`tasks.read_only_workspace`): the Git route rejects
    /// pushes.
    pub read_only: bool,
}

/// The scope of an `http-host` entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostScope {
    Instance,
    Project(Uuid),
    Task(Uuid),
}

impl HostScope {
    /// The entry scope an approval with `scope` creates for task `task_id` of project
    /// `project_id`; `None` for [`Scope::Run`], which has no entry.
    pub const fn for_approval(scope: Scope, task_id: Uuid, project_id: Uuid) -> Option<Self> {
        match scope {
            Scope::Run => None,
            Scope::Task => Some(Self::Task(task_id)),
            Scope::Project => Some(Self::Project(project_id)),
            Scope::Instance => Some(Self::Instance),
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Instance => "instance",
            Self::Project(_) => "project",
            Self::Task(_) => "task",
        }
    }

    pub const fn project_id(self) -> Option<Uuid> {
        match self {
            Self::Project(id) => Some(id),
            Self::Instance | Self::Task(_) => None,
        }
    }

    pub const fn task_id(self) -> Option<Uuid> {
        match self {
            Self::Task(id) => Some(id),
            Self::Instance | Self::Project(_) => None,
        }
    }

    /// Whether an entry of this scope applies to the runs of task `task_id` of project
    /// `project_id`.
    pub fn applies_to(self, task_id: Uuid, project_id: Uuid) -> bool {
        match self {
            Self::Instance => true,
            Self::Project(id) => id == project_id,
            Self::Task(id) => id == task_id,
        }
    }
}

impl From<HostScope> for Scope {
    fn from(scope: HostScope) -> Self {
        match scope {
            HostScope::Instance => Self::Instance,
            HostScope::Project(_) => Self::Project,
            HostScope::Task(_) => Self::Task,
        }
    }
}

/// An `http-host` entry for the policy snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostEntry {
    pub id: Uuid,
    pub scope: HostScope,
    pub host: String,
    pub port: u16,
}

/// The next version of the egress policy, from a sequence shared by all control plane replicas.
pub async fn next_policy_version(pool: &PgPool) -> Result<u64, DbError> {
    let version =
        sqlx::query_scalar!(r#"SELECT nextval('egress_policy_version_seq') AS "version!""#)
            .fetch_one(pool)
            .await?;
    u64::try_from(version).map_err(|_negative| {
        DbError::InvalidData(format!("egress policy version {version} is negative"))
    })
}

/// Runs in a non-terminal state that have a pod address, oldest first.
pub async fn active_runs(pool: &PgPool) -> Result<Vec<ActiveRun>, DbError> {
    let rows = sqlx::query!(
        r#"SELECT r.id AS run_id, r.pod_ip AS "pod_ip!", t.id AS task_id, t.key AS task_key, r.number AS run_number, p.id AS project_id,
                  p.key AS project_key, t.persona_id, p.repo_url,
                  eb.branch AS "base_branch!", t.branch AS task_branch,
                  t.read_only_workspace,
                  p.branch_rewrite_policy, r.commit_name, r.commit_email,
                  pe.signing_public_key,
                  c.id AS "credential_id?", c.name AS "credential_name?",
                  c.kind AS "credential_kind?", c.secret_ref AS "secret_ref?",
                  c.github_app_id, c.github_installation_id, c.github_api_url,
                  oc.issuer AS "oauth_issuer?", oc.resource AS "oauth_resource?"
           FROM runs r
           JOIN tasks t ON t.id = r.task_id
           JOIN projects p ON p.id = t.project_id
           JOIN personas pe ON pe.id = t.persona_id
           -- The effective base branch, as `tasks::base_branch` resolves it.
           CROSS JOIN LATERAL (
               WITH RECURSIVE chain AS (
                   SELECT id, base_task_id, base_branch, read_only_workspace AS read_only,
                          0 AS depth
                   FROM tasks WHERE id = t.id
                   UNION ALL
                   SELECT b.id, b.base_task_id, b.base_branch, c.read_only, c.depth + 1
                   FROM chain c JOIN tasks b ON b.id = c.base_task_id
                   WHERE b.status = 'completed' AND (NOT c.read_only OR b.pr_merged_at IS NOT NULL)
               )
               SELECT COALESCE(open_base.branch, last.base_branch, p.base_branch) AS branch
               FROM (SELECT * FROM chain ORDER BY depth DESC LIMIT 1) last
               LEFT JOIN tasks open_base ON open_base.id = last.base_task_id
           ) eb
           LEFT JOIN credential_refs c ON c.id = p.forge_credential_id
           LEFT JOIN oauth_clients oc ON oc.credential_ref_id = c.id
           WHERE r.pod_ip IS NOT NULL
             AND r.state <> ALL($1)
           ORDER BY r.started_at, r.id"#,
        &state_list(RunState::TERMINAL)
    )
    .fetch_all(pool)
    .await?;
    rows.into_iter()
        .map(|row| {
            Ok(ActiveRun {
                forge_credential: CredentialRow::joined(
                    row.credential_id,
                    row.credential_name,
                    row.credential_kind,
                    row.secret_ref,
                    (
                        row.github_app_id,
                        row.github_installation_id,
                        row.github_api_url,
                    ),
                    (row.oauth_issuer, row.oauth_resource),
                )
                .map(credential_ref)
                .transpose()?,
                run_id: row.run_id,
                pod_ip: row.pod_ip,
                task_id: row.task_id,
                task_key: row.task_key,
                run_number: row.run_number,
                project_id: row.project_id,
                project_key: row.project_key,
                persona_id: row.persona_id,
                repo_url: row.repo_url,
                base_branch: row.base_branch,
                task_branch: row.task_branch,
                rewrite_policy: row.branch_rewrite_policy.parse()?,
                commit_identity: df_core::CommitIdentity {
                    name: row.commit_name,
                    email: row.commit_email,
                },
                signing_public_key: row.signing_public_key,
                read_only: row.read_only_workspace,
            })
        })
        .collect()
}

/// All `http-host` entries. An entry with a stored port outside `1..=65535` is skipped (and
/// logged), so a corrupt row narrows the policy instead of widening it.
pub async fn http_host_entries(pool: &PgPool) -> Result<Vec<HostEntry>, DbError> {
    let rows = sqlx::query!(
        r#"SELECT id, project_id, task_id, host AS "host!", port AS "port!" FROM egress_allowlist
           WHERE kind = 'http-host' AND host IS NOT NULL AND port IS NOT NULL
           ORDER BY created_at, id"#
    )
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(|row| match port_from_db(row.port) {
            Ok(port) => Some(HostEntry {
                id: row.id,
                scope: match (row.task_id, row.project_id) {
                    (Some(task), _) => HostScope::Task(task),
                    (None, Some(project)) => HostScope::Project(project),
                    (None, None) => HostScope::Instance,
                },
                host: row.host,
                port,
            }),
            Err(error) => {
                tracing::warn!(entry = %row.id, %error, "skipping egress entry with an invalid port");
                None
            }
        })
        .collect())
}

/// All entries: instance scope first, then project and task entries by key.
pub async fn list_entries(pool: &PgPool) -> Result<Vec<EntryRecord>, DbError> {
    let rows = sqlx::query_as!(
        EntryRow,
        r#"SELECT e.id, p.key AS "project_key?", t.key AS "task_key?", e.task_id,
                  tp.key AS "task_project_key?", e.kind, e.host, e.port,
                  e.namespace, e.service, e.ports, e.allow_dns
           FROM egress_allowlist e
           LEFT JOIN projects p ON p.id = e.project_id
           LEFT JOIN tasks t ON t.id = e.task_id
           LEFT JOIN projects tp ON tp.id = t.project_id
           ORDER BY (e.task_id IS NOT NULL), (e.project_id IS NOT NULL), p.key, t.key, e.kind,
                    e.host, e.namespace, e.service, e.id"#
    )
    .fetch_all(pool)
    .await?;
    rows.into_iter().map(TryInto::try_into).collect()
}

/// The entry `id`, or `None` if it does not exist.
pub async fn get_entry(pool: &PgPool, id: Uuid) -> Result<Option<EntryRecord>, DbError> {
    let row = sqlx::query_as!(
        EntryRow,
        r#"SELECT e.id, p.key AS "project_key?", t.key AS "task_key?", e.task_id,
                  tp.key AS "task_project_key?", e.kind, e.host, e.port,
                  e.namespace, e.service, e.ports, e.allow_dns
           FROM egress_allowlist e
           LEFT JOIN projects p ON p.id = e.project_id
           LEFT JOIN tasks t ON t.id = e.task_id
           LEFT JOIN projects tp ON tp.id = t.project_id
           WHERE e.id = $1"#,
        id
    )
    .fetch_optional(pool)
    .await?;
    row.map(TryInto::try_into).transpose()
}

/// Adds an entry at instance scope (`project_key` is `None`) or for a project. An identical
/// entry is a [`DbError::Conflict`], an unknown project [`DbError::NotFound`]. `http-host`
/// entries go through [`create_http_host_entry`].
pub async fn add_entry(
    pool: &PgPool,
    actor: Actor<'_>,
    project_key: Option<&str>,
    kind: &EntryKind,
) -> Result<EntryRecord, DbError> {
    let mut tx = pool.begin().await?;
    let project_id: Option<Uuid> = match project_key {
        Some(key) => Some(
            sqlx::query_scalar!("SELECT id FROM projects WHERE key = $1", key)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or_else(|| DbError::NotFound(format!("project `{key}`")))?,
        ),
        None => None,
    };
    let (namespace, service, ports, allow_dns) = match kind {
        EntryKind::HttpHost { host, port } => {
            let scope = project_id.map_or(HostScope::Instance, HostScope::Project);
            let record = create_http_host_entry(&mut tx, scope, host, *port, actor, None).await?;
            tx.commit().await?;
            return Ok(record);
        }
        EntryKind::ClusterService {
            namespace,
            service,
            ports,
            allow_dns,
        } => (namespace, service, ports, allow_dns),
        EntryKind::HttpDeny { .. } => {
            return Err(DbError::InvalidData(
                "deny rules are created with create_deny_rule".into(),
            ));
        }
    };
    lock_allowlist(&mut tx).await?;
    ensure_no_cluster_service_duplicate(&mut tx, namespace, service, project_id, None).await?;

    let id = Uuid::now_v7();
    let scope = if project_id.is_some() {
        "project"
    } else {
        "instance"
    };
    let db_ports: Vec<i32> = ports.iter().map(|p| i32::from(*p)).collect();
    sqlx::query!(
        "INSERT INTO egress_allowlist
             (id, scope, project_id, kind, namespace, service, ports, allow_dns)
         VALUES ($1, $2, $3, 'cluster-service', $4, $5, $6, $7)",
        id,
        scope,
        project_id,
        namespace,
        service,
        &db_ports,
        *allow_dns
    )
    .execute(&mut *tx)
    .await?;
    let record = EntryRecord {
        id,
        project_key: project_key.map(str::to_string),
        task_key: None,
        task_id: None,
        task_project_key: None,
        kind: kind.clone(),
    };
    record_entry_change(&mut tx, actor, "create", &record, &record).await?;
    tx.commit().await?;
    Ok(record)
}

/// Takes the allowlist lock (design D3) until the end of `tx`.
pub async fn lock_allowlist(tx: &mut Transaction<'_, Postgres>) -> Result<(), DbError> {
    sqlx::query!("SELECT pg_advisory_xact_lock($1)", ALLOWLIST_LOCK_KEY)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// Whether the effective allowlist of the runs of task `task_id` (instance, project and task
/// entries) has an `http-host` rule for `host` and exactly `port`, matched as the proxy matches.
pub async fn allowlist_covers(
    tx: &mut Transaction<'_, Postgres>,
    task_id: Uuid,
    host: &str,
    port: u16,
) -> Result<bool, DbError> {
    let patterns = sqlx::query_scalar!(
        r#"SELECT e.host AS "host!" FROM egress_allowlist e JOIN tasks t ON t.id = $1
         WHERE e.kind = 'http-host' AND e.host IS NOT NULL AND e.port = $2
           AND (e.task_id = t.id OR e.project_id = t.project_id
                OR (e.task_id IS NULL AND e.project_id IS NULL))"#,
        task_id,
        i32::from(port)
    )
    .fetch_all(&mut **tx)
    .await?;
    Ok(patterns
        .iter()
        .any(|pattern| df_core::host::pattern_matches(pattern, host)))
}

/// Creates an `http-host` entry (`host` as returned by
/// [`df_core::host::validate_allowlist_host`]) under the allowlist lock,
/// audits it, publishes `egress_policy` and approves the pending `network-access` requests the
/// entry covers, with `actor` as decider. `deciding` is the request whose approval creates the
/// entry; it is not settled again. An identical entry is a [`DbError::Conflict`], an unknown
/// project or task [`DbError::NotFound`], a deleted task [`DbError::TaskDeleted`].
pub async fn create_http_host_entry(
    tx: &mut Transaction<'_, Postgres>,
    scope: HostScope,
    host: &str,
    port: u16,
    actor: Actor<'_>,
    deciding: Option<RequestId>,
) -> Result<EntryRecord, DbError> {
    lock_allowlist(tx).await?;
    let (project_id, task_id) = (scope.project_id(), scope.task_id());
    let keys = scope_keys(tx, scope).await?;
    ensure_no_http_host_duplicate(tx, host, port, scope, None).await?;

    let id = Uuid::now_v7();
    sqlx::query!(
        "INSERT INTO egress_allowlist (id, scope, project_id, task_id, kind, host, port)
         VALUES ($1, $2, $3, $4, 'http-host', $5, $6)",
        id,
        scope.as_str(),
        project_id,
        task_id,
        host,
        i32::from(port)
    )
    .execute(&mut **tx)
    .await?;
    let record = EntryRecord {
        id,
        project_key: keys.project,
        task_key: keys.task,
        task_id,
        task_project_key: keys.task_project,
        kind: EntryKind::HttpHost {
            host: host.to_string(),
            port,
        },
    };
    record_entry_change(tx, actor, "create", &record, &record).await?;
    crate::network_access::settle(tx, scope, host, port, actor, deciding).await?;
    Ok(record)
}

/// Removes an entry; [`DbError::NotFound`] if it does not exist.
pub async fn delete_entry(
    pool: &PgPool,
    actor: Actor<'_>,
    id: Uuid,
) -> Result<EntryRecord, DbError> {
    let mut tx = pool.begin().await?;
    let record = delete_entry_in(&mut tx, actor, id).await?;
    tx.commit().await?;
    Ok(record)
}

/// [`delete_entry`] in the caller's transaction.
async fn delete_entry_in(
    tx: &mut Transaction<'_, Postgres>,
    actor: Actor<'_>,
    id: Uuid,
) -> Result<EntryRecord, DbError> {
    let record = EntryRecord::try_from(lock_entry(tx, id).await?)?;
    sqlx::query!("DELETE FROM egress_allowlist WHERE id = $1", id)
        .execute(&mut **tx)
        .await?;
    record_entry_change(tx, actor, "delete", &record, &record).await?;
    Ok(record)
}

/// Loads entry `id` and locks its row until the end of `tx`.
async fn lock_entry(tx: &mut Transaction<'_, Postgres>, id: Uuid) -> Result<EntryRow, DbError> {
    sqlx::query_as!(
        EntryRow,
        r#"SELECT e.id, p.key AS "project_key?", t.key AS "task_key?", e.task_id,
                  tp.key AS "task_project_key?", e.kind, e.host, e.port,
                  e.namespace, e.service, e.ports, e.allow_dns
           FROM egress_allowlist e
           LEFT JOIN projects p ON p.id = e.project_id
           LEFT JOIN tasks t ON t.id = e.task_id
           LEFT JOIN projects tp ON tp.id = t.project_id
           WHERE e.id = $1 FOR UPDATE OF e"#,
        id
    )
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| DbError::NotFound(format!("egress entry `{id}`")))
}

/// The keys that name a scope in an [`EntryRecord`].
struct ScopeKeys {
    project: Option<String>,
    task: Option<String>,
    task_project: Option<String>,
}

/// Resolves the keys of `scope`; an unknown project or task is [`DbError::NotFound`].
async fn scope_keys(
    tx: &mut Transaction<'_, Postgres>,
    scope: HostScope,
) -> Result<ScopeKeys, DbError> {
    let project = match scope.project_id() {
        Some(id) => Some(
            sqlx::query_scalar!("SELECT key FROM projects WHERE id = $1", id)
                .fetch_optional(&mut **tx)
                .await?
                .ok_or_else(|| DbError::NotFound(format!("project `{id}`")))?,
        ),
        None => None,
    };
    let (task, task_project) = match scope.task_id() {
        Some(id) => {
            // FOR SHARE serializes with the tombstone's FOR UPDATE: the delete either commits
            // first (and the rule is refused) or waits for this transaction.
            let row = sqlx::query!(
                "SELECT t.key, p.key AS project_key, t.deleted_at IS NOT NULL AS \"deleted!\" FROM tasks t
                 JOIN projects p ON p.id = t.project_id WHERE t.id = $1 FOR SHARE OF t",
                id
            )
            .fetch_optional(&mut **tx)
            .await?
            .ok_or_else(|| DbError::NotFound(format!("task `{id}`")))?;
            // A deleted task takes no new content (spec "No new content for deleted tasks").
            if row.deleted {
                return Err(DbError::TaskDeleted(row.key.parse()?));
            }
            (Some(row.key), Some(row.project_key))
        }
        None => (None, None),
    };
    Ok(ScopeKeys {
        project,
        task,
        task_project,
    })
}

/// [`DbError::Conflict`] if an `http-host` entry for `host`, `port` and `scope` exists, other than
/// `exclude`. Callers hold the allowlist lock.
async fn ensure_no_http_host_duplicate(
    tx: &mut Transaction<'_, Postgres>,
    host: &str,
    port: u16,
    scope: HostScope,
    exclude: Option<Uuid>,
) -> Result<(), DbError> {
    let duplicate = sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM egress_allowlist WHERE kind = 'http-host'
             AND host = $1 AND port = $2 AND project_id IS NOT DISTINCT FROM $3
             AND task_id IS NOT DISTINCT FROM $4 AND id IS DISTINCT FROM $5) AS "exists!""#,
        host,
        i32::from(port),
        scope.project_id(),
        scope.task_id(),
        exclude
    )
    .fetch_one(&mut **tx)
    .await?;
    if duplicate {
        return Err(DbError::Conflict("this entry already exists".into()));
    }
    Ok(())
}

/// [`DbError::Conflict`] if a `cluster-service` entry for `namespace`, `service` and
/// `project_id` exists, other than `exclude`. Callers hold the allowlist lock.
async fn ensure_no_cluster_service_duplicate(
    tx: &mut Transaction<'_, Postgres>,
    namespace: &str,
    service: &str,
    project_id: Option<Uuid>,
    exclude: Option<Uuid>,
) -> Result<(), DbError> {
    let duplicate = sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM egress_allowlist WHERE kind = 'cluster-service'
             AND namespace = $1 AND service = $2 AND project_id IS NOT DISTINCT FROM $3
             AND id IS DISTINCT FROM $4) AS "exists!""#,
        namespace,
        service,
        project_id,
        exclude
    )
    .fetch_one(&mut **tx)
    .await?;
    if duplicate {
        return Err(DbError::Conflict("this entry already exists".into()));
    }
    Ok(())
}

/// Audits the change of `record` (with `details`, usually the record) and publishes
/// `egress_policy`. Deny rules write `egress_deny_rule.<verb>`; they are published too, so
/// gateways learn of a deny change within a second (`egress-held-connections`).
async fn record_entry_change(
    tx: &mut Transaction<'_, Postgres>,
    actor: Actor<'_>,
    verb: &str,
    record: &EntryRecord,
    details: &impl Serialize,
) -> Result<(), DbError> {
    let is_deny = matches!(record.kind, EntryKind::HttpDeny { .. });
    let entry = NewAuditEntry::new(
        actor.principal.clone(),
        actor.roles.to_vec(),
        if is_deny {
            format!("egress_deny_rule.{verb}")
        } else {
            format!("egress_allowlist.{verb}")
        },
        "egress_allowlist",
        record.id.to_string(),
    )
    .with_details(details)?;
    write_audit_entry(&mut **tx, &entry).await?;
    publish(&mut **tx, &Notification::EgressPolicy).await
}

/// A configured cluster service egress rule from the database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClusterServiceRule {
    pub namespace: String,
    pub service: String,
    pub ports: Vec<u16>,
    pub allow_dns: bool,
}

/// Lists all `cluster-service` rules that apply to an instance and optional project key.
///
/// Instance-scoped rules always apply; project-scoped rules only for `project_key`. A stored port
/// outside `1..=65535` fails the whole call, so a corrupt row is not silently dropped from a
/// `NetworkPolicy`.
pub async fn list_cluster_services(
    pool: &PgPool,
    project_key: Option<&str>,
) -> Result<Vec<ClusterServiceRule>, DbError> {
    let rows = sqlx::query!(
        r#"SELECT e.namespace AS "namespace!", e.service AS "service!", e.ports, e.allow_dns
           FROM egress_allowlist e
           LEFT JOIN projects p ON e.project_id = p.id
           WHERE e.kind = 'cluster-service'
             AND (e.scope = 'instance' OR (e.scope = 'project' AND p.key = $1))
           ORDER BY e.namespace, e.service"#,
        project_key
    )
    .fetch_all(pool)
    .await?;

    rows.into_iter()
        .map(|row| {
            Ok(ClusterServiceRule {
                namespace: row.namespace,
                service: row.service,
                ports: row
                    .ports
                    .into_iter()
                    .map(port_from_db)
                    .collect::<Result<_, _>>()?,
                allow_dns: row.allow_dns,
            })
        })
        .collect::<Result<_, sqlx::Error>>()
        .map_err(Into::into)
}

fn port_from_db(port: i32) -> Result<u16, sqlx::Error> {
    u16::try_from(port).ok().filter(|p| *p != 0).ok_or_else(|| {
        sqlx::Error::Decode(format!("port {port} in egress allowlist is outside 1..=65535").into())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[test]
    fn approval_scopes_map_to_entry_scopes_and_back() {
        let (task, project) = (Uuid::now_v7(), Uuid::now_v7());
        assert_eq!(HostScope::for_approval(Scope::Run, task, project), None);
        for (scope, expected) in [
            (Scope::Task, HostScope::Task(task)),
            (Scope::Project, HostScope::Project(project)),
            (Scope::Instance, HostScope::Instance),
        ] {
            let host_scope = HostScope::for_approval(scope, task, project).unwrap();
            assert_eq!(host_scope, expected);
            assert_eq!(Scope::from(host_scope), scope);
            assert_eq!(host_scope.as_str(), scope.as_str());
            assert!(host_scope.applies_to(task, project));
            assert_eq!(
                host_scope.applies_to(Uuid::now_v7(), Uuid::now_v7()),
                scope == Scope::Instance
            );
        }
    }

    #[test]
    fn port_from_db_accepts_only_valid_ports() {
        assert_eq!(port_from_db(1).unwrap(), 1);
        assert_eq!(port_from_db(65535).unwrap(), 65535);
        for invalid in [0, -1, 65536, i32::MAX] {
            assert!(port_from_db(invalid).is_err(), "{invalid} accepted");
        }
    }

    async fn insert_project(pool: &PgPool, key: &str) -> Uuid {
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO projects (id, key, name, repo_url, image) \
             VALUES ($1, $2, $2, 'https://example.test/r.git', 'img:latest')",
        )
        .bind(id)
        .bind(key)
        .execute(pool)
        .await
        .unwrap();
        id
    }

    async fn insert_rule(
        pool: &PgPool,
        scope: &str,
        project_id: Option<Uuid>,
        kind: &str,
        service: &str,
        ports: &[i32],
    ) {
        let is_http = kind == "http-host";
        sqlx::query(
            "INSERT INTO egress_allowlist \
                 (id, scope, project_id, kind, host, port, namespace, service, ports, allow_dns) \
             VALUES ($1, $2, $3, $4, $5, $6, 'ns', $7, $8, $9)",
        )
        .bind(Uuid::now_v7())
        .bind(scope)
        .bind(project_id)
        .bind(kind)
        .bind(is_http.then_some("example.test"))
        .bind(is_http.then_some(443_i32))
        .bind(service)
        .bind(ports)
        .bind(scope == "instance")
        .execute(pool)
        .await
        .unwrap();
    }

    fn services(rules: &[ClusterServiceRule]) -> Vec<&str> {
        rules.iter().map(|r| r.service.as_str()).collect()
    }

    // Needs a PostgreSQL container (testcontainers); not runnable in a sandbox without a
    // container socket.
    #[tokio::test]
    async fn rules_are_filtered_by_scope_and_project() {
        let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
        let alpha = insert_project(&pool, "ALPHA").await;
        let beta = insert_project(&pool, "BETA").await;
        insert_rule(
            &pool,
            "instance",
            None,
            "cluster-service",
            "shared",
            &[50051],
        )
        .await;
        insert_rule(
            &pool,
            "project",
            Some(alpha),
            "cluster-service",
            "alpha-only",
            &[80, 443],
        )
        .await;
        insert_rule(
            &pool,
            "project",
            Some(beta),
            "cluster-service",
            "beta-only",
            &[],
        )
        .await;
        insert_rule(
            &pool,
            "project",
            Some(alpha),
            "http-host",
            "not-a-cluster-service",
            &[],
        )
        .await;

        let for_alpha = list_cluster_services(&pool, Some("ALPHA")).await.unwrap();
        assert_eq!(services(&for_alpha), ["alpha-only", "shared"]);
        assert_eq!(for_alpha[0].ports, [80, 443]);
        assert!(!for_alpha[0].allow_dns);
        assert_eq!(for_alpha[1].ports, [50051]);
        assert!(for_alpha[1].allow_dns);

        let for_beta = list_cluster_services(&pool, Some("BETA")).await.unwrap();
        assert_eq!(services(&for_beta), ["beta-only", "shared"]);
        assert!(for_beta[0].ports.is_empty());

        let instance_only = list_cluster_services(&pool, None).await.unwrap();
        assert_eq!(services(&instance_only), ["shared"]);
    }

    #[tokio::test]
    async fn out_of_range_stored_port_fails_the_listing() {
        let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
        insert_rule(&pool, "instance", None, "cluster-service", "bad", &[0]).await;

        assert!(list_cluster_services(&pool, None).await.is_err());
    }

    #[tokio::test]
    async fn task_scope_holds_only_http_host_entries_of_exactly_one_task() {
        let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
        let project = insert_project(&pool, "DF").await;
        let persona = Uuid::now_v7();
        crate::model_providers::tests::seed_provider(&pool).await;
        sqlx::query("INSERT INTO personas (id, display_name, handle, commit_email, system_prompt, model, model_provider_id) VALUES ($1, 'p', 'p', 'p@example.org', 'x', 'test-model', (SELECT id FROM model_providers LIMIT 1))")
            .bind(persona)
            .execute(&pool)
            .await
            .unwrap();
        let task = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO tasks (id, project_id, number, key, title, title_source, persona_id, created_by)
             VALUES ($1, $2, 7, 'DF-7', 't', 'user', $3, '{\"kind\":\"system\",\"reason\":\"test\"}')",
        )
        .bind(task)
        .bind(project)
        .bind(persona)
        .execute(&pool)
        .await
        .unwrap();
        let insert = |scope: &'static str,
                      project_id: Option<Uuid>,
                      task_id: Option<Uuid>,
                      kind: &'static str| {
            let pool = pool.clone();
            async move {
                sqlx::query(
                    "INSERT INTO egress_allowlist \
                         (id, scope, project_id, task_id, kind, host, port, namespace, service) \
                     VALUES ($1, $2, $3, $4, $5, 'pypi.org', 443, 'ns', 'svc')",
                )
                .bind(Uuid::now_v7())
                .bind(scope)
                .bind(project_id)
                .bind(task_id)
                .bind(kind)
                .execute(&pool)
                .await
            }
        };

        insert("task", None, Some(task), "http-host").await.unwrap();
        for (scope, project_id, task_id, kind) in [
            ("task", None, Some(task), "cluster-service"),
            ("task", Some(project), Some(task), "http-host"),
            ("task", None, None, "http-host"),
            ("project", Some(project), Some(task), "http-host"),
            ("instance", None, Some(task), "http-host"),
        ] {
            assert!(
                insert(scope, project_id, task_id, kind).await.is_err(),
                "{scope} {project_id:?} {task_id:?} {kind} accepted"
            );
        }

        let entries = http_host_entries(&pool).await.unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].scope, HostScope::Task(task));
    }

    fn actor_fixture() -> (df_core::Principal, Vec<String>) {
        (
            df_core::Principal::human(df_core::UserId::new(), "Peter"),
            vec!["board-member".to_string()],
        )
    }

    fn http_host(host: &str, port: u16) -> EntryKind {
        EntryKind::HttpHost {
            host: host.into(),
            port,
        }
    }

    #[tokio::test]
    async fn entries_are_added_listed_deleted_audited_and_announced() {
        let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
        insert_project(&pool, "DF").await;
        let notifier = crate::notify::Notifier::start(&pool).await.unwrap();
        let mut notifications = notifier.subscribe();
        let (principal, roles) = actor_fixture();
        let actor = Actor {
            principal: &principal,
            roles: &roles,
        };

        add_entry(&pool, actor, None, &http_host("api.anthropic.com", 443))
            .await
            .unwrap();
        let project = add_entry(&pool, actor, Some("DF"), &http_host("pypi.org", 443))
            .await
            .unwrap();
        let service = EntryKind::ClusterService {
            namespace: "nativelink".into(),
            service: "scheduler".into(),
            ports: vec![50051],
            allow_dns: false,
        };
        add_entry(&pool, actor, None, &service).await.unwrap();

        let announced =
            tokio::time::timeout(std::time::Duration::from_secs(5), notifications.recv())
                .await
                .unwrap()
                .unwrap();
        assert_eq!(announced, Notification::EgressPolicy);

        let listed = list_entries(&pool).await.unwrap();
        assert_eq!(listed.len(), 3);
        assert_eq!(listed[0].project_key, None);
        assert_eq!(listed[2], project);
        assert!(listed.iter().any(|e| e.kind == service));

        let duplicate = add_entry(&pool, actor, None, &http_host("api.anthropic.com", 443)).await;
        assert!(matches!(duplicate, Err(DbError::Conflict(_))));
        // The same host in another scope or on another port is a different entry.
        add_entry(&pool, actor, None, &http_host("api.anthropic.com", 80))
            .await
            .unwrap();
        let unknown_project = add_entry(&pool, actor, Some("NOPE"), &http_host("a.b", 443)).await;
        assert!(matches!(unknown_project, Err(DbError::NotFound(_))));

        // Drain what the adds announced, then expect the delete's notification.
        while notifications.try_recv().is_ok() {}
        delete_entry(&pool, actor, project.id).await.unwrap();
        let announced =
            tokio::time::timeout(std::time::Duration::from_secs(5), notifications.recv())
                .await
                .unwrap()
                .unwrap();
        assert_eq!(announced, Notification::EgressPolicy);
        assert!(matches!(
            delete_entry(&pool, actor, project.id).await,
            Err(DbError::NotFound(_))
        ));

        let actions: Vec<String> = sqlx::query_scalar(
            "SELECT action FROM audit_log WHERE resource_type = 'egress_allowlist' ORDER BY id",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(
            actions
                .iter()
                .filter(|a| *a == "egress_allowlist.create")
                .count(),
            4
        );
        assert_eq!(
            actions.last().map(String::as_str),
            Some("egress_allowlist.delete")
        );
        let details: serde_json::Value = sqlx::query_scalar(
            "SELECT details FROM audit_log WHERE action = 'egress_allowlist.delete'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(details["host"], "pypi.org");
        assert_eq!(details["project_key"], "DF");
    }

    #[tokio::test]
    async fn one_entry_is_loaded_by_id_and_a_missing_id_is_none() {
        let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
        insert_project(&pool, "DF").await;
        let (principal, roles) = actor_fixture();
        let actor = Actor {
            principal: &principal,
            roles: &roles,
        };
        let project = add_entry(&pool, actor, Some("DF"), &http_host("pypi.org", 443))
            .await
            .unwrap();
        add_entry(&pool, actor, None, &http_host("github.com", 443))
            .await
            .unwrap();

        let found = get_entry(&pool, project.id).await.unwrap();
        let missing = get_entry(&pool, Uuid::now_v7()).await.unwrap();

        assert_eq!(found, Some(project));
        assert_eq!(missing, None);
    }

    #[tokio::test]
    async fn task_entries_are_their_own_scope_when_listed_and_checked_for_duplicates() {
        let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
        let project = insert_project(&pool, "DF").await;
        let persona = Uuid::now_v7();
        crate::model_providers::tests::seed_provider(&pool).await;
        sqlx::query("INSERT INTO personas (id, display_name, handle, commit_email, system_prompt, model, model_provider_id) VALUES ($1, 'p', 'p', 'p@example.org', 'x', 'test-model', (SELECT id FROM model_providers LIMIT 1))")
            .bind(persona)
            .execute(&pool)
            .await
            .unwrap();
        let task = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO tasks (id, project_id, number, key, title, title_source, persona_id, created_by)
             VALUES ($1, $2, 7, 'DF-7', 't', 'user', $3, '{\"kind\":\"system\",\"reason\":\"test\"}')",
        )
        .bind(task)
        .bind(project)
        .bind(persona)
        .execute(&pool)
        .await
        .unwrap();
        let (principal, roles) = actor_fixture();
        let actor = Actor {
            principal: &principal,
            roles: &roles,
        };
        let create = |scope| {
            let pool = pool.clone();
            async move {
                let mut tx = pool.begin().await?;
                let record =
                    create_http_host_entry(&mut tx, scope, "pypi.org", 443, actor, None).await?;
                tx.commit().await?;
                Ok::<_, DbError>(record)
            }
        };

        let task_entry = create(HostScope::Task(task)).await.unwrap();
        assert_eq!(task_entry.task_key.as_deref(), Some("DF-7"));
        assert_eq!(task_entry.project_key, None);
        assert!(matches!(
            create(HostScope::Task(task)).await,
            Err(DbError::Conflict(_))
        ));
        add_entry(&pool, actor, None, &http_host("pypi.org", 443))
            .await
            .unwrap();
        add_entry(&pool, actor, Some("DF"), &http_host("pypi.org", 443))
            .await
            .unwrap();
        assert!(matches!(
            create(HostScope::Task(Uuid::now_v7())).await,
            Err(DbError::NotFound(_))
        ));

        let listed = list_entries(&pool).await.unwrap();
        let scopes: Vec<_> = listed
            .iter()
            .map(|e| (e.project_key.as_deref(), e.task_key.as_deref()))
            .collect();
        assert_eq!(
            scopes,
            [(None, None), (Some("DF"), None), (None, Some("DF-7"))]
        );
        let deleted = delete_entry(&pool, actor, task_entry.id).await.unwrap();
        assert_eq!(deleted, task_entry);
    }

    #[tokio::test]
    async fn an_active_run_carries_the_stored_branch_the_effective_base_and_the_policy() {
        let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
        let project = insert_project(&pool, "DF").await;
        sqlx::query("UPDATE projects SET branch_rewrite_policy = 'never'")
            .execute(&pool)
            .await
            .unwrap();
        let persona = Uuid::now_v7();
        crate::model_providers::tests::seed_provider(&pool).await;
        sqlx::query("INSERT INTO personas (id, display_name, handle, commit_email, system_prompt, model, model_provider_id) VALUES ($1, 'p', 'p', 'p@example.org', 'x', 'test-model', (SELECT id FROM model_providers LIMIT 1))")
            .bind(persona)
            .execute(&pool)
            .await
            .unwrap();
        let task = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO tasks (id, project_id, number, key, title, title_source, persona_id,
                 created_by, branch, base_branch)
             VALUES ($1, $2, 1, 'DF-1', 't', 'user', $3,
                     '{\"kind\":\"system\",\"reason\":\"test\"}', 'fix/cve', 'release/1.2')",
        )
        .bind(task)
        .bind(project)
        .bind(persona)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO runs (id, task_id, number, state, pod_ip)
             VALUES ($1, $2, 1, 'running', '10.1.0.7')",
        )
        .bind(Uuid::now_v7())
        .bind(task)
        .execute(&pool)
        .await
        .unwrap();

        let runs = active_runs(&pool).await.unwrap();

        assert_eq!(runs.len(), 1);
        assert_eq!(
            (runs[0].task_branch.as_str(), runs[0].base_branch.as_str()),
            ("fix/cve", "release/1.2")
        );
        assert_eq!(runs[0].rewrite_policy, RewritePolicy::Never);
    }

    #[tokio::test]
    async fn an_active_run_of_a_chat_has_a_read_only_workspace_and_one_of_a_task_has_not() {
        let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
        let key: df_core::ProjectKey = "DF".parse().unwrap();
        let (project_id, persona_id) =
            crate::tasks::tests::seed_project_and_persona(&pool, &key, "Grace")
                .await
                .unwrap();
        let (chat, _) = crate::chats::create_chat(
            &pool,
            crate::chats::NewChat {
                project_id,
                persona_id,
                author: df_core::Principal::human(df_core::UserId::new(), "Ada"),
                text: "Plan".into(),
            },
        )
        .await
        .unwrap();
        let (task, _) = crate::create_task(
            &pool,
            crate::tasks::tests::new_task(project_id, persona_id, Some("T")),
        )
        .await
        .unwrap();
        for (number, task_id) in [(1, chat.id), (1, task.id)] {
            sqlx::query(
                "INSERT INTO runs (id, task_id, number, state, pod_ip)
                 VALUES ($1, $2, $3, 'running', '10.1.0.7')",
            )
            .bind(Uuid::now_v7())
            .bind(task_id.as_uuid())
            .bind(number)
            .execute(&pool)
            .await
            .unwrap();
        }

        let runs = active_runs(&pool).await.unwrap();

        let read_only = |key: &str| runs.iter().find(|r| r.task_key == key).map(|r| r.read_only);
        assert_eq!(read_only(&chat.key.to_string()), Some(true));
        assert_eq!(read_only(&task.key.to_string()), Some(false));
    }

    #[tokio::test]
    async fn snapshot_inputs_are_active_runs_valid_entries_and_rising_versions() {
        let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
        let project = insert_project(&pool, "DF").await;
        let persona = Uuid::now_v7();
        crate::model_providers::tests::seed_provider(&pool).await;
        sqlx::query("INSERT INTO personas (id, display_name, handle, commit_email, system_prompt, model, model_provider_id) VALUES ($1, 'p', 'p', 'p@example.org', 'x', 'test-model', (SELECT id FROM model_providers LIMIT 1))")
            .bind(persona)
            .execute(&pool)
            .await
            .unwrap();
        for (number, state, pod_ip) in [
            (1_i64, "running", Some("10.1.0.7")),
            (2, "running", None),
            (3, "failed", Some("10.1.0.9")),
        ] {
            let task = Uuid::now_v7();
            sqlx::query(
                "INSERT INTO tasks (id, project_id, number, key, title, title_source, persona_id, created_by)
                 VALUES ($1, $2, $3, 'DF-' || $3::text, 't', 'user', $4,
                         '{\"kind\":\"system\",\"reason\":\"test\"}')",
            )
            .bind(task)
            .bind(project)
            .bind(number)
            .bind(persona)
            .execute(&pool)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO runs (id, task_id, number, state, pod_ip) VALUES ($1, $2, 1, $3, $4)",
            )
            .bind(Uuid::now_v7())
            .bind(task)
            .bind(state)
            .bind(pod_ip)
            .execute(&pool)
            .await
            .unwrap();
        }
        let runs = active_runs(&pool).await.unwrap();
        assert_eq!(runs.len(), 1);
        assert_eq!(
            (runs[0].pod_ip.as_str(), runs[0].task_key.as_str()),
            ("10.1.0.7", "DF-1")
        );
        assert_eq!(runs[0].run_number, 1);
        assert_eq!(runs[0].project_id, project);
        assert_eq!(
            (runs[0].repo_url.as_str(), runs[0].base_branch.as_str()),
            ("https://example.test/r.git", "main")
        );
        assert_eq!(runs[0].forge_credential, None);

        let credential = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO credential_refs (id, name, secret_ref)
             VALUES ($1, 'forge', 'k8s://df-forge/token')",
        )
        .bind(credential)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("UPDATE projects SET forge_credential_id = $1 WHERE id = $2")
            .bind(credential)
            .bind(project)
            .execute(&pool)
            .await
            .unwrap();
        let reference = active_runs(&pool).await.unwrap()[0]
            .forge_credential
            .clone()
            .unwrap();
        assert_eq!(
            reference.id,
            df_core::CredentialRefId::from_uuid(credential)
        );
        assert_eq!(
            reference.secret_ref().unwrap().as_str(),
            "k8s://df-forge/token"
        );

        insert_rule(&pool, "instance", None, "http-host", "x", &[]).await;
        // A corrupt port narrows the policy: the entry is left out.
        sqlx::query(
            "INSERT INTO egress_allowlist (id, scope, kind, host, port) VALUES ($1, 'instance', 'http-host', 'bad.example', 70000)",
        )
        .bind(Uuid::now_v7())
        .execute(&pool)
        .await
        .unwrap();
        let entries = http_host_entries(&pool).await.unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(
            (entries[0].host.as_str(), entries[0].port),
            ("example.test", 443)
        );

        let first = next_policy_version(&pool).await.unwrap();
        assert!(next_policy_version(&pool).await.unwrap() > first);
    }
}
