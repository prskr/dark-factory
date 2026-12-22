//! Reads of memories and their history.

use df_core::memory::{MemoryId, MemoryScope};
use df_core::{PersonaId, ProjectId, RunId};
use jiff::Timestamp;
use sqlx::PgExecutor;
use sqlx::types::Json;
use uuid::Uuid;

use super::{MemoryRow, Provenance, Snapshot};
use crate::pool::DbError;

/// The scopes an agent sees: the project scope of its run's project and its own persona scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Visibility {
    pub project: ProjectId,
    pub persona: PersonaId,
}

/// The persona filter of the Memory tab.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ScopeFilter {
    #[default]
    All,
    Project,
    Persona(PersonaId),
}

/// The author filter of the Memory tab; the author is the last changer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AuthorFilter {
    #[default]
    All,
    Agents,
    Humans,
}

/// The filters of the Memory tab.
#[derive(Debug, Clone, Default)]
pub struct MemoryFilter {
    /// Full-text search over summary and content (web search syntax).
    pub text: Option<String>,
    pub scope: ScopeFilter,
    pub author: AuthorFilter,
    pub pinned_only: bool,
    /// Only memories this run created, replaced or deleted (deleted ones no longer exist).
    pub run: Option<RunId>,
}

/// What a history row did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeAction {
    Create,
    Update,
    Delete,
    Pin,
    Unpin,
}

impl ChangeAction {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Create => "create",
            Self::Update => "update",
            Self::Delete => "delete",
            Self::Pin => "pin",
            Self::Unpin => "unpin",
        }
    }
}

impl std::str::FromStr for ChangeAction {
    type Err = DbError;

    fn from_str(s: &str) -> Result<Self, DbError> {
        match s {
            "create" => Ok(Self::Create),
            "update" => Ok(Self::Update),
            "delete" => Ok(Self::Delete),
            "pin" => Ok(Self::Pin),
            "unpin" => Ok(Self::Unpin),
            other => Err(DbError::InvalidData(format!(
                "unknown memory action `{other}`"
            ))),
        }
    }
}

/// A row of the history of a memory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryChange {
    pub id: i64,
    pub action: ChangeAction,
    pub before: Option<Snapshot>,
    pub after: Option<Snapshot>,
    pub actor: Provenance,
    /// The run of an agent's change; also `None` once the run is deleted.
    pub run_id: Option<Uuid>,
    /// The reason of an agent's delete.
    pub reason: Option<String>,
    pub at: Timestamp,
}

struct MemoryRecord {
    id: i64,
    project_id: Uuid,
    project_key: String,
    persona_id: Option<Uuid>,
    persona_name: Option<String>,
    summary: String,
    content: String,
    pinned: bool,
    created_at: Timestamp,
    updated_at: Timestamp,
    created_by: Json<Provenance>,
    updated_by: Json<Provenance>,
}

impl From<MemoryRecord> for MemoryRow {
    fn from(record: MemoryRecord) -> Self {
        Self {
            id: MemoryId::new(record.id),
            project_id: ProjectId::from_uuid(record.project_id),
            project_key: record.project_key,
            scope: if record.persona_id.is_some() {
                MemoryScope::Persona
            } else {
                MemoryScope::Project
            },
            persona_id: record.persona_id.map(PersonaId::from_uuid),
            persona_name: record.persona_name,
            summary: record.summary,
            content: record.content,
            pinned: record.pinned,
            created_at: record.created_at,
            updated_at: record.updated_at,
            created_by: record.created_by.0,
            updated_by: record.updated_by.0,
        }
    }
}

/// The ids of the deleted tasks among `ids` (`task-retention` 7.3): for the UI to mark the
/// provenance links to deleted tasks.
pub async fn deleted_task_ids(
    executor: impl PgExecutor<'_>,
    ids: &[Uuid],
) -> Result<Vec<Uuid>, DbError> {
    Ok(sqlx::query_scalar!(
        r#"SELECT id AS "id!" FROM tasks WHERE id = ANY($1) AND deleted_at IS NOT NULL"#,
        ids
    )
    .fetch_all(executor)
    .await?)
}

/// Memory `id`, if it exists.
pub async fn get(
    executor: impl PgExecutor<'_>,
    id: MemoryId,
) -> Result<Option<MemoryRow>, DbError> {
    Ok(sqlx::query_as!(
        MemoryRecord,
        r#"
        SELECT id AS "id!", project_id AS "project_id!", project_key AS "project_key!",
               persona_id, persona_name, summary AS "summary!", content AS "content!",
               pinned AS "pinned!", created_at AS "created_at!", updated_at AS "updated_at!",
               created_by AS "created_by!: Json<Provenance>",
               updated_by AS "updated_by!: Json<Provenance>"
        FROM memory_rows
        WHERE id = $1
        "#,
        id.get()
    )
    .fetch_optional(executor)
    .await?
    .map(MemoryRow::from))
}

/// The memories of `project` that match `filter`: a search ranks by relevance, otherwise newest
/// change first.
pub async fn list(
    executor: impl PgExecutor<'_>,
    project: ProjectId,
    filter: &MemoryFilter,
) -> Result<Vec<MemoryRow>, DbError> {
    let (scope, persona) = match filter.scope {
        ScopeFilter::All => ("all", None),
        ScopeFilter::Project => ("project", None),
        ScopeFilter::Persona(persona) => ("persona", Some(persona.as_uuid())),
    };
    let author = match filter.author {
        AuthorFilter::All => "all",
        AuthorFilter::Agents => "agent",
        AuthorFilter::Humans => "human",
    };
    Ok(sqlx::query_as!(
        MemoryRecord,
        r#"
        SELECT id AS "id!", project_id AS "project_id!", project_key AS "project_key!",
               persona_id, persona_name, summary AS "summary!", content AS "content!",
               pinned AS "pinned!", created_at AS "created_at!", updated_at AS "updated_at!",
               created_by AS "created_by!: Json<Provenance>",
               updated_by AS "updated_by!: Json<Provenance>"
        FROM memory_rows
        WHERE project_id = $1
          AND ($2::text IS NULL OR search @@ websearch_to_tsquery('english', $2))
          AND ($3 = 'all' OR ($3 = 'project' AND persona_id IS NULL)
                          OR ($3 = 'persona' AND persona_id = $4))
          AND ($5 = 'all' OR updated_by ->> 'kind' = $5)
          AND (NOT $6 OR pinned)
          AND ($7::uuid IS NULL
               OR id IN (SELECT memory_id FROM memory_changes WHERE run_id = $7))
        ORDER BY CASE WHEN $2::text IS NULL THEN 0
                      ELSE ts_rank(search, websearch_to_tsquery('english', $2)) END DESC,
                 updated_at DESC, id DESC
        "#,
        project.as_uuid(),
        filter.text.as_deref(),
        scope,
        persona,
        author,
        filter.pinned_only,
        filter.run.map(|run| run.as_uuid())
    )
    .fetch_all(executor)
    .await?
    .into_iter()
    .map(MemoryRow::from)
    .collect())
}

/// Every memory an agent sees.
pub async fn visible(
    executor: impl PgExecutor<'_>,
    visibility: Visibility,
) -> Result<Vec<MemoryRow>, DbError> {
    Ok(sqlx::query_as!(
        MemoryRecord,
        r#"
        SELECT id AS "id!", project_id AS "project_id!", project_key AS "project_key!",
               persona_id, persona_name, summary AS "summary!", content AS "content!",
               pinned AS "pinned!", created_at AS "created_at!", updated_at AS "updated_at!",
               created_by AS "created_by!: Json<Provenance>",
               updated_by AS "updated_by!: Json<Provenance>"
        FROM memory_rows
        WHERE project_id = $1 AND (persona_id IS NULL OR persona_id = $2)
        ORDER BY updated_at DESC, id DESC
        "#,
        visibility.project.as_uuid(),
        visibility.persona.as_uuid()
    )
    .fetch_all(executor)
    .await?
    .into_iter()
    .map(MemoryRow::from)
    .collect())
}

/// The memories an agent sees that match `query` (web search syntax), ranked by relevance and then
/// newest first, at most `limit`; `scope` narrows to one scope.
pub async fn recall_search(
    executor: impl PgExecutor<'_>,
    visibility: Visibility,
    query: &str,
    scope: Option<MemoryScope>,
    limit: i64,
) -> Result<Vec<MemoryRow>, DbError> {
    Ok(sqlx::query_as!(
        MemoryRecord,
        r#"
        SELECT id AS "id!", project_id AS "project_id!", project_key AS "project_key!",
               persona_id, persona_name, summary AS "summary!", content AS "content!",
               pinned AS "pinned!", created_at AS "created_at!", updated_at AS "updated_at!",
               created_by AS "created_by!: Json<Provenance>",
               updated_by AS "updated_by!: Json<Provenance>"
        FROM memory_rows
        WHERE project_id = $1 AND (persona_id IS NULL OR persona_id = $2)
          AND search @@ websearch_to_tsquery('english', $3)
          AND ($4::text IS NULL OR ($4 = 'project' AND persona_id IS NULL)
                                OR ($4 = 'persona' AND persona_id IS NOT NULL))
        ORDER BY ts_rank(search, websearch_to_tsquery('english', $3)) DESC, updated_at DESC, id DESC
        LIMIT $5
        "#,
        visibility.project.as_uuid(),
        visibility.persona.as_uuid(),
        query,
        scope.map(MemoryScope::as_str),
        limit
    )
    .fetch_all(executor)
    .await?
    .into_iter()
    .map(MemoryRow::from)
    .collect())
}

/// The memories of `ids` an agent sees; ids outside its scopes or unknown are not in the result.
pub async fn recall_ids(
    executor: impl PgExecutor<'_>,
    visibility: Visibility,
    ids: &[MemoryId],
) -> Result<Vec<MemoryRow>, DbError> {
    let ids: Vec<i64> = ids.iter().map(|id| id.get()).collect();
    Ok(sqlx::query_as!(
        MemoryRecord,
        r#"
        SELECT id AS "id!", project_id AS "project_id!", project_key AS "project_key!",
               persona_id, persona_name, summary AS "summary!", content AS "content!",
               pinned AS "pinned!", created_at AS "created_at!", updated_at AS "updated_at!",
               created_by AS "created_by!: Json<Provenance>",
               updated_by AS "updated_by!: Json<Provenance>"
        FROM memory_rows
        WHERE project_id = $1 AND (persona_id IS NULL OR persona_id = $2) AND id = ANY($3)
        ORDER BY id
        "#,
        visibility.project.as_uuid(),
        visibility.persona.as_uuid(),
        &ids
    )
    .fetch_all(executor)
    .await?
    .into_iter()
    .map(MemoryRow::from)
    .collect())
}

struct ChangeRecord {
    id: i64,
    action: String,
    before: Option<Json<Snapshot>>,
    after: Option<Json<Snapshot>>,
    reason: Option<String>,
    at: Timestamp,
    run_id: Option<Uuid>,
    actor: Json<Provenance>,
}

/// The history of memory `id`, newest first. It outlives the memory.
pub async fn history(
    executor: impl PgExecutor<'_>,
    id: MemoryId,
) -> Result<Vec<MemoryChange>, DbError> {
    sqlx::query_as!(
        ChangeRecord,
        r#"
        SELECT id AS "id!", action AS "action!",
               before AS "before: Json<Snapshot>", after AS "after: Json<Snapshot>",
               reason, at AS "at!", run_id,
               actor AS "actor!: Json<Provenance>"
        FROM memory_change_rows
        WHERE memory_id = $1
        ORDER BY id DESC
        "#,
        id.get()
    )
    .fetch_all(executor)
    .await?
    .into_iter()
    .map(|record| {
        Ok(MemoryChange {
            id: record.id,
            action: record.action.parse()?,
            before: record.before.map(|json| json.0),
            after: record.after.map(|json| json.0),
            actor: record.actor.0,
            run_id: record.run_id,
            reason: record.reason,
            at: record.at,
        })
    })
    .collect()
}
