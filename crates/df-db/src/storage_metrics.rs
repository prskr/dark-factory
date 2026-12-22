//! Storage size metrics (change `task-retention`, section 8, design D12): the stored content
//! bytes per kind and project, summed from metadata columns, and the on-disk size of each content
//! table. The leader control plane refreshes them every 15 minutes and on leader start
//! (`df-orchestrator` `StorageMetrics`); a scrape reads the cached values and never queries the
//! database. Deleted tasks contribute nothing once the purge has removed their rows.

use sqlx::PgPool;

use crate::pool::DbError;

#[cfg(test)]
mod tests;

/// The kind of stored content a size sum covers (D12).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageKind {
    /// Transcript blobs reached through `blob_refs`: a blob shared by two tasks of one project
    /// counts once, shared by two projects it counts in both.
    TranscriptBlob,
    /// Artifact content (`task_artifacts.size`).
    Artifact,
    /// Session snapshots of read-only workspaces (`task_session_states.size_bytes`).
    SessionSnapshot,
}

impl StorageKind {
    /// The `kind` attribute value of `df.storage.size`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TranscriptBlob => "transcript_blob",
            Self::Artifact => "artifact",
            Self::SessionSnapshot => "session_snapshot",
        }
    }

    /// The kind a `kind` value from the sums query names.
    fn parse(value: &str) -> Option<Self> {
        match value {
            "transcript_blob" => Some(Self::TranscriptBlob),
            "artifact" => Some(Self::Artifact),
            "session_snapshot" => Some(Self::SessionSnapshot),
            _ => None,
        }
    }
}

/// The stored bytes of one kind in one project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectStorageSize {
    pub kind: StorageKind,
    /// The project key.
    pub project: String,
    pub bytes: i64,
}

/// The content tables whose on-disk size `df.storage.table_size` reports (D12).
pub const CONTENT_TABLES: &[&str] = &[
    "transcript_items",
    "blobs",
    "blob_refs",
    "task_artifacts",
    "task_session_states",
    "stored_blobs",
    "tool_calls",
    "model_usage",
    "audit_log",
    "image_build_logs",
];

/// The on-disk size of one content table (heap, TOAST and indexes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableStorageSize {
    pub table: String,
    pub bytes: i64,
}

/// The stored content bytes per kind and project (D12). The sums read only the metadata columns
/// (sizes, keys), never the content itself; a project without content of a kind has no row.
pub async fn storage_sizes(pool: &PgPool) -> Result<Vec<ProjectStorageSize>, DbError> {
    let rows = sqlx::query!(
        r#"
        SELECT kind AS "kind!", project AS "project!", SUM(size)::bigint AS "bytes!"
        FROM (
            SELECT 'transcript_blob' AS kind, p.key AS project, b.size AS size
            FROM (
                SELECT DISTINCT t.project_id, r.sha256
                FROM blob_refs r
                JOIN tasks t ON t.id = r.task_id
            ) r
            JOIN blobs b ON b.sha256 = r.sha256
            JOIN projects p ON p.id = r.project_id
            UNION ALL
            SELECT 'artifact', p.key, a.size
            FROM task_artifacts a
            JOIN tasks t ON t.id = a.task_id
            JOIN projects p ON p.id = t.project_id
            UNION ALL
            SELECT 'session_snapshot', p.key, s.size_bytes
            FROM task_session_states s
            JOIN tasks t ON t.id = s.task_id
            JOIN projects p ON p.id = t.project_id
        ) sizes
        GROUP BY kind, project
        ORDER BY kind, project
        "#
    )
    .fetch_all(pool)
    .await?;
    rows.into_iter()
        .map(|row| {
            Ok(ProjectStorageSize {
                kind: StorageKind::parse(&row.kind).ok_or_else(|| {
                    DbError::InvalidData(format!("unknown storage kind `{}`", row.kind))
                })?,
                project: row.project,
                bytes: row.bytes,
            })
        })
        .collect()
}

/// The on-disk size of each content table (D12), heap, TOAST and indexes together. Every table
/// of [`CONTENT_TABLES`] exists; a name that does not resolve fails the query, so a typo in the
/// list is found instead of silently reporting nothing.
pub async fn table_sizes(pool: &PgPool) -> Result<Vec<TableStorageSize>, DbError> {
    let tables: Vec<String> = CONTENT_TABLES
        .iter()
        .map(|table| (*table).to_owned())
        .collect();
    let rows = sqlx::query!(
        r#"
        SELECT name AS "name!", pg_total_relation_size(name::regclass)::bigint AS "bytes!"
        FROM unnest($1::text[]) AS t(name)
        "#,
        &tables,
    )
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| TableStorageSize {
            table: row.name,
            bytes: row.bytes,
        })
        .collect())
}
