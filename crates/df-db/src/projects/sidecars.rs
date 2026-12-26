//! The sidecars of a project (`project_sidecars`). Every change locks the project row, checks
//! the resulting list and writes its audit entry in one transaction.

use df_core::ProjectId;
use df_core::sidecar::{SidecarSpec, validate_in_project};
use serde_json::json;
use sqlx::{PgExecutor, PgPool, Postgres, Transaction};

use crate::audit::{NewAuditEntry, write_audit_entry};
use crate::catalog::Actor;
use crate::pool::DbError;

const RESOURCE: &str = "sidecar";

/// The sidecars of `project` in start order.
pub async fn list(
    executor: impl PgExecutor<'_>,
    project: ProjectId,
) -> Result<Vec<SidecarSpec>, DbError> {
    sqlx::query_scalar!(
        "SELECT definition FROM project_sidecars WHERE project_id = $1 ORDER BY position, name",
        project.as_uuid()
    )
    .fetch_all(executor)
    .await?
    .into_iter()
    .map(|definition| Ok(serde_json::from_value(definition)?))
    .collect()
}

/// Adds `spec` as the last sidecar of `project`.
pub async fn insert(
    pool: &PgPool,
    actor: Actor<'_>,
    project: ProjectId,
    spec: &SidecarSpec,
) -> Result<(), DbError> {
    let mut change = Change::begin(pool, project).await?;
    check(change.sidecars.clone(), spec)?;
    sqlx::query!(
        "INSERT INTO project_sidecars (project_id, name, position, definition)
         VALUES ($1, $2,
                 (SELECT COALESCE(MAX(position), 0) + 1 FROM project_sidecars
                  WHERE project_id = $1),
                 $3)",
        project.as_uuid(),
        spec.name,
        serde_json::to_value(spec)?
    )
    .execute(&mut *change.tx)
    .await?;
    let details = json!({ "before": null, "after": spec });
    change.commit(actor, "create", &spec.name, &details).await
}

/// Replaces sidecar `name` of `project` with `spec`, which may rename it. Its place stays.
pub async fn update(
    pool: &PgPool,
    actor: Actor<'_>,
    project: ProjectId,
    name: &str,
    spec: &SidecarSpec,
) -> Result<(), DbError> {
    let mut change = Change::begin(pool, project).await?;
    let at = change.position_of(name)?;
    let mut others = change.sidecars.clone();
    let before = others.remove(at);
    check(others, spec)?;
    if before == *spec {
        return Ok(());
    }
    sqlx::query!(
        "UPDATE project_sidecars SET name = $3, definition = $4
         WHERE project_id = $1 AND name = $2",
        project.as_uuid(),
        name,
        spec.name,
        serde_json::to_value(spec)?
    )
    .execute(&mut *change.tx)
    .await?;
    let details = json!({ "before": before, "after": spec });
    change.commit(actor, "update", &spec.name, &details).await
}

/// Removes sidecar `name` of `project`. Runs keep their snapshot.
pub async fn delete(
    pool: &PgPool,
    actor: Actor<'_>,
    project: ProjectId,
    name: &str,
) -> Result<(), DbError> {
    let mut change = Change::begin(pool, project).await?;
    let at = change.position_of(name)?;
    let before = change.sidecars.remove(at);
    sqlx::query!(
        "DELETE FROM project_sidecars WHERE project_id = $1 AND name = $2",
        project.as_uuid(),
        name
    )
    .execute(&mut *change.tx)
    .await?;
    let details = json!({ "before": before, "after": null });
    change.commit(actor, "delete", name, &details).await
}

/// Moves sidecar `name` one place up (earlier) or down. At the end of the list nothing happens.
pub async fn move_by_one(
    pool: &PgPool,
    actor: Actor<'_>,
    project: ProjectId,
    name: &str,
    up: bool,
) -> Result<(), DbError> {
    let mut change = Change::begin(pool, project).await?;
    let at = change.position_of(name)?;
    let to = if up {
        at.checked_sub(1)
    } else {
        Some(at + 1).filter(|to| *to < change.sidecars.len())
    };
    let Some(to) = to else { return Ok(()) };
    let mut names: Vec<String> = change.sidecars.iter().map(|s| s.name.clone()).collect();
    let before = names.clone();
    names.swap(at, to);
    sqlx::query!(
        "UPDATE project_sidecars s SET position = o.position::int
         FROM unnest($2::text[]) WITH ORDINALITY AS o(name, position)
         WHERE s.project_id = $1 AND s.name = o.name",
        project.as_uuid(),
        &names
    )
    .execute(&mut *change.tx)
    .await?;
    let details = json!({ "before": before, "after": names });
    change.commit(actor, "reorder", name, &details).await
}

/// The backstop behind the check of the form, under the project's lock: `spec` next to the
/// `others` of its project.
fn check(others: Vec<SidecarSpec>, spec: &SidecarSpec) -> Result<(), DbError> {
    match validate_in_project(spec, others).into_iter().next() {
        Some(error) => Err(DbError::Conflict(error.message)),
        None => Ok(()),
    }
}

/// A change of a project's sidecars in progress.
struct Change {
    tx: Transaction<'static, Postgres>,
    project: ProjectId,
    key: String,
    /// The sidecars before the change.
    sidecars: Vec<SidecarSpec>,
}

impl Change {
    async fn begin(pool: &PgPool, project: ProjectId) -> Result<Self, DbError> {
        let mut tx = pool.begin().await?;
        // Serializes changes of one project, without blocking rows that reference it.
        let key = sqlx::query_scalar!(
            "SELECT key FROM projects WHERE id = $1 FOR NO KEY UPDATE",
            project.as_uuid()
        )
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| DbError::NotFound(format!("project {project}")))?;
        let sidecars = list(&mut *tx, project).await?;
        Ok(Self {
            tx,
            project,
            key,
            sidecars,
        })
    }

    fn position_of(&self, name: &str) -> Result<usize, DbError> {
        self.sidecars
            .iter()
            .position(|sidecar| sidecar.name == name)
            .ok_or_else(|| DbError::NotFound(format!("sidecar {name}")))
    }

    /// Writes the audit entry `sidecar.<verb>` and commits.
    async fn commit(
        mut self,
        actor: Actor<'_>,
        verb: &str,
        name: &str,
        details: &serde_json::Value,
    ) -> Result<(), DbError> {
        let entry = NewAuditEntry::new(
            actor.principal.clone(),
            actor.roles.to_vec(),
            format!("{RESOURCE}.{verb}"),
            RESOURCE,
            format!("{}/{name}", self.key),
        )
        .with_details(&json!({
            "project_id": self.project.as_uuid(),
            "before": details["before"],
            "after": details["after"],
        }))?;
        write_audit_entry(&mut *self.tx, &entry).await?;
        self.tx.commit().await?;
        Ok(())
    }
}

#[cfg(test)]
mod migration_tests;
#[cfg(test)]
mod tests;
