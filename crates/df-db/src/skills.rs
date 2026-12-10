//! Instance skills with versions, their assignment to personas and projects, and the snapshot of
//! the skills a run got (`iter4-skills` design D2, D4). Built-in skills are not rows: they ship in
//! the binary (`df_core::skill`). Every change is audited in the transaction that makes it.

use df_core::RunId;
use df_core::skill::{Skill, SkillFile};
use jiff::Timestamp;
use sqlx::types::Json;
use sqlx::{PgConnection, PgExecutor, PgPool, Postgres, Transaction};
use uuid::Uuid;

use crate::audit::{NewAuditEntry, write_audit_entry};
use crate::catalog::{Actor, audit, conflict_or};
use crate::pool::DbError;

/// The current version of an instance skill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillRecord {
    pub id: Uuid,
    pub version: i32,
    pub skill: Skill,
    /// Display name of the author of this version.
    pub created_by: String,
    pub created_at: Timestamp,
}

/// A row of the version list of a skill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillVersion {
    pub version: i32,
    pub created_by: String,
    pub created_at: Timestamp,
}

/// The personas and projects that use a skill, by handle and key.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SkillUsers {
    pub personas: Vec<String>,
    pub projects: Vec<String>,
}

/// A skill of a run as `Assign` carries it: the rendered files of the skill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunSkill {
    pub name: String,
    /// The version number of an instance skill, the Dark Factory version of a built-in.
    pub version: String,
    pub files: Vec<SkillFile>,
}

impl RunSkill {
    /// The skill as a run gets it at `version`: its rendered files.
    pub fn of(skill: &Skill, version: impl Into<String>) -> Self {
        Self {
            name: skill.name.clone(),
            version: version.into(),
            files: skill.rendered_files(),
        }
    }

    /// What the skill adds to `Assign`, in bytes (`df_core::skill::encoded_size`).
    pub fn encoded_size(&self) -> usize {
        df_core::skill::encoded_size(&self.name, &self.version, &self.files)
    }
}

/// The skills of a run, or that they are too large for one `Assign`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunSkills {
    /// Ordered by name.
    Snapshot(Vec<RunSkill>),
    /// The skills need `bytes`, more than the limit; nothing was stored.
    OverLimit { bytes: usize },
}

struct VersionRow {
    id: Uuid,
    name: String,
    version: i32,
    description: String,
    body: String,
    files: Json<Vec<SkillFile>>,
    created_by: String,
    created_at: Timestamp,
}

impl From<VersionRow> for SkillRecord {
    fn from(row: VersionRow) -> Self {
        Self {
            id: row.id,
            version: row.version,
            skill: Skill {
                name: row.name,
                description: row.description,
                body: row.body,
                files: row.files.0,
            },
            created_by: row.created_by,
            created_at: row.created_at,
        }
    }
}

/// Creates a skill at version 1 and audits it (`skill.create`). A name that exists is a
/// [`DbError::Conflict`]; an invalid skill is a [`DbError::InvalidData`].
pub async fn create_skill(
    pool: &PgPool,
    actor: Actor<'_>,
    skill: &Skill,
) -> Result<SkillRecord, DbError> {
    validate(skill)?;
    let mut tx = pool.begin().await?;
    let id = Uuid::now_v7();
    sqlx::query!(
        "INSERT INTO skills (id, name, version) VALUES ($1, $2, 1)",
        id,
        skill.name
    )
    .execute(&mut *tx)
    .await
    .map_err(|e| conflict_or(e, "a skill with this name already exists"))?;
    insert_version(&mut tx, id, 1, skill, actor).await?;
    audit(
        &mut tx,
        actor,
        "skill",
        &skill.name,
        id,
        None::<&Skill>,
        skill,
    )
    .await?;
    let record = current_of(&mut tx, id).await?;
    tx.commit().await?;
    Ok(record)
}

/// Saves `skill` as the next version of skill `id` and audits old and new content
/// (`skill.update`). The name cannot change ([`DbError::Conflict`]).
pub async fn save_skill(
    pool: &PgPool,
    actor: Actor<'_>,
    id: Uuid,
    skill: &Skill,
) -> Result<SkillRecord, DbError> {
    validate(skill)?;
    let mut tx = pool.begin().await?;
    let before = lock_current(&mut tx, id).await?;
    if before.skill.name != skill.name {
        return Err(DbError::Conflict(
            "the name of a skill cannot change".into(),
        ));
    }
    let version = before.version + 1;
    sqlx::query!(
        "UPDATE skills SET version = $2, updated_at = now() WHERE id = $1",
        id,
        version
    )
    .execute(&mut *tx)
    .await?;
    insert_version(&mut tx, id, version, skill, actor).await?;
    audit(
        &mut tx,
        actor,
        "skill",
        &skill.name,
        id,
        Some(&before.skill),
        skill,
    )
    .await?;
    let record = current_of(&mut tx, id).await?;
    tx.commit().await?;
    Ok(record)
}

/// Deletes the skill with its versions and assignments and audits its last content
/// (`skill.delete`). Snapshots of running runs stay.
pub async fn delete_skill(pool: &PgPool, actor: Actor<'_>, id: Uuid) -> Result<(), DbError> {
    let mut tx = pool.begin().await?;
    let last = lock_current(&mut tx, id).await?;
    sqlx::query!("DELETE FROM skills WHERE id = $1", id)
        .execute(&mut *tx)
        .await?;
    let entry = NewAuditEntry::new(
        actor.principal.clone(),
        actor.roles.to_vec(),
        "skill.delete",
        "skill",
        &last.skill.name,
    )
    .with_details(&serde_json::json!({ "id": id, "before": last.skill }))?;
    write_audit_entry(&mut *tx, &entry).await?;
    tx.commit().await?;
    Ok(())
}

/// The current version of skill `id`.
pub async fn get_skill(
    executor: impl PgExecutor<'_>,
    id: Uuid,
) -> Result<Option<SkillRecord>, DbError> {
    Ok(sqlx::query_as!(
        VersionRow,
        r#"SELECT s.id, s.name, s.version, v.description, v.body,
                  v.files AS "files: Json<Vec<SkillFile>>", v.created_by, v.created_at
           FROM skills s JOIN skill_versions v ON v.skill_id = s.id AND v.version = s.version
           WHERE s.id = $1"#,
        id
    )
    .fetch_optional(executor)
    .await?
    .map(SkillRecord::from))
}

/// The current version of the skill called `name`.
pub async fn get_skill_by_name(
    executor: impl PgExecutor<'_>,
    name: &str,
) -> Result<Option<SkillRecord>, DbError> {
    Ok(sqlx::query_as!(
        VersionRow,
        r#"SELECT s.id, s.name, s.version, v.description, v.body,
                  v.files AS "files: Json<Vec<SkillFile>>", v.created_by, v.created_at
           FROM skills s JOIN skill_versions v ON v.skill_id = s.id AND v.version = s.version
           WHERE s.name = $1"#,
        name
    )
    .fetch_optional(executor)
    .await?
    .map(SkillRecord::from))
}

/// Every instance skill at its current version, ordered by name.
pub async fn list_skills(executor: impl PgExecutor<'_>) -> Result<Vec<SkillRecord>, DbError> {
    Ok(sqlx::query_as!(
        VersionRow,
        r#"SELECT s.id, s.name, s.version, v.description, v.body,
                  v.files AS "files: Json<Vec<SkillFile>>", v.created_by, v.created_at
           FROM skills s JOIN skill_versions v ON v.skill_id = s.id AND v.version = s.version
           ORDER BY s.name"#
    )
    .fetch_all(executor)
    .await?
    .into_iter()
    .map(SkillRecord::from)
    .collect())
}

/// The versions of skill `id`, newest first.
pub async fn list_versions(
    executor: impl PgExecutor<'_>,
    id: Uuid,
) -> Result<Vec<SkillVersion>, DbError> {
    Ok(sqlx::query!(
        "SELECT version, created_by, created_at FROM skill_versions
         WHERE skill_id = $1 ORDER BY version DESC",
        id
    )
    .fetch_all(executor)
    .await?
    .into_iter()
    .map(|row| SkillVersion {
        version: row.version,
        created_by: row.created_by,
        created_at: row.created_at.into(),
    })
    .collect())
}

/// The personas (by handle) and projects (by key) that have skill `id`.
pub async fn skill_users(
    executor: impl PgExecutor<'_> + Copy,
    id: Uuid,
) -> Result<SkillUsers, DbError> {
    let personas = sqlx::query_scalar!(
        "SELECT p.handle FROM persona_skills ps JOIN personas p ON p.id = ps.persona_id
         WHERE ps.skill_id = $1 ORDER BY p.handle",
        id
    )
    .fetch_all(executor)
    .await?;
    let projects = sqlx::query_scalar!(
        "SELECT p.key FROM project_skills ps JOIN projects p ON p.id = ps.project_id
         WHERE ps.skill_id = $1 ORDER BY p.key",
        id
    )
    .fetch_all(executor)
    .await?;
    Ok(SkillUsers { personas, projects })
}

/// The ids of the skills of `persona_id`.
pub async fn persona_skill_ids(
    executor: impl PgExecutor<'_>,
    persona_id: Uuid,
) -> Result<Vec<Uuid>, DbError> {
    Ok(sqlx::query_scalar!(
        "SELECT ps.skill_id FROM persona_skills ps JOIN skills s ON s.id = ps.skill_id
         WHERE ps.persona_id = $1 ORDER BY s.name",
        persona_id
    )
    .fetch_all(executor)
    .await?)
}

/// The ids of the skills of `project_id`.
pub async fn project_skill_ids(
    executor: impl PgExecutor<'_>,
    project_id: Uuid,
) -> Result<Vec<Uuid>, DbError> {
    Ok(sqlx::query_scalar!(
        "SELECT ps.skill_id FROM project_skills ps JOIN skills s ON s.id = ps.skill_id
         WHERE ps.project_id = $1 ORDER BY s.name",
        project_id
    )
    .fetch_all(executor)
    .await?)
}

/// The instance skills of a run for `persona_id` and `project_id`: the union of both, by name.
pub async fn skills_of(
    executor: impl PgExecutor<'_>,
    persona_id: Uuid,
    project_id: Uuid,
) -> Result<Vec<SkillRecord>, DbError> {
    Ok(sqlx::query_as!(
        VersionRow,
        r#"SELECT s.id, s.name, s.version, v.description, v.body,
                  v.files AS "files: Json<Vec<SkillFile>>", v.created_by, v.created_at
           FROM skills s JOIN skill_versions v ON v.skill_id = s.id AND v.version = s.version
           WHERE s.id IN (SELECT skill_id FROM persona_skills WHERE persona_id = $1)
              OR s.id IN (SELECT skill_id FROM project_skills WHERE project_id = $2)
           ORDER BY s.name"#,
        persona_id,
        project_id
    )
    .fetch_all(executor)
    .await?
    .into_iter()
    .map(SkillRecord::from)
    .collect())
}

/// The skills of run `run_id`. The first call selects them (`builtins` plus the instance skills
/// of the persona and the project), stores the snapshot and returns it; every later call returns
/// the stored snapshot, so a reconnect gets the same content after an edit, a delete or a release
/// upgrade. It locks the run row, so two first calls at once deliver the same set. A set larger
/// than `max_bytes` is reported and not stored.
pub async fn snapshot_run_skills(
    pool: &PgPool,
    run_id: RunId,
    persona_id: Uuid,
    project_id: Uuid,
    builtins: Vec<RunSkill>,
    max_bytes: usize,
) -> Result<RunSkills, DbError> {
    let mut tx = pool.begin().await?;
    sqlx::query_scalar!(
        "SELECT id FROM runs WHERE id = $1 FOR UPDATE",
        run_id.as_uuid()
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| DbError::NotFound(format!("run `{run_id}`")))?;
    let stored = stored_snapshot(&mut tx, run_id).await?;
    if !stored.is_empty() {
        return Ok(RunSkills::Snapshot(stored));
    }
    let mut skills = builtins;
    skills.extend(
        skills_of(&mut *tx, persona_id, project_id)
            .await?
            .into_iter()
            .map(|record| RunSkill::of(&record.skill, record.version.to_string())),
    );
    skills.sort_by(|a, b| a.name.cmp(&b.name));
    let bytes: usize = skills.iter().map(RunSkill::encoded_size).sum();
    if bytes > max_bytes {
        return Ok(RunSkills::OverLimit { bytes });
    }
    for skill in &skills {
        sqlx::query!(
            "INSERT INTO run_skills (run_id, name, version, files) VALUES ($1, $2, $3, $4)",
            run_id.as_uuid(),
            skill.name,
            skill.version,
            Json(&skill.files) as _
        )
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(RunSkills::Snapshot(skills))
}

/// Deletes the snapshot of a run; called when the run ends.
pub(crate) async fn delete_run_snapshot(
    conn: &mut PgConnection,
    run_id: RunId,
) -> Result<(), DbError> {
    sqlx::query!("DELETE FROM run_skills WHERE run_id = $1", run_id.as_uuid())
        .execute(conn)
        .await?;
    Ok(())
}

/// The skill names of an owner before and after a change of its assignment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SkillsChange {
    pub(crate) before: Vec<String>,
    pub(crate) after: Vec<String>,
}

/// Makes `skill_ids` the skills of the persona in `tx`; the caller locks the persona and audits.
pub(crate) async fn replace_persona_skills(
    tx: &mut Transaction<'_, Postgres>,
    persona_id: Uuid,
    skill_ids: &[Uuid],
) -> Result<SkillsChange, DbError> {
    check_known(tx, skill_ids).await?;
    let before = persona_skill_names(tx, persona_id).await?;
    sqlx::query!(
        "DELETE FROM persona_skills WHERE persona_id = $1 AND skill_id <> ALL($2)",
        persona_id,
        skill_ids
    )
    .execute(&mut **tx)
    .await?;
    sqlx::query!(
        "INSERT INTO persona_skills (persona_id, skill_id)
         SELECT $1, id FROM skills WHERE id = ANY($2) ON CONFLICT DO NOTHING",
        persona_id,
        skill_ids
    )
    .execute(&mut **tx)
    .await?;
    let after = persona_skill_names(tx, persona_id).await?;
    Ok(SkillsChange { before, after })
}

/// Like [`replace_persona_skills`] for a project.
pub(crate) async fn replace_project_skills(
    tx: &mut Transaction<'_, Postgres>,
    project_id: Uuid,
    skill_ids: &[Uuid],
) -> Result<SkillsChange, DbError> {
    check_known(tx, skill_ids).await?;
    let before = project_skill_names(tx, project_id).await?;
    sqlx::query!(
        "DELETE FROM project_skills WHERE project_id = $1 AND skill_id <> ALL($2)",
        project_id,
        skill_ids
    )
    .execute(&mut **tx)
    .await?;
    sqlx::query!(
        "INSERT INTO project_skills (project_id, skill_id)
         SELECT $1, id FROM skills WHERE id = ANY($2) ON CONFLICT DO NOTHING",
        project_id,
        skill_ids
    )
    .execute(&mut **tx)
    .await?;
    let after = project_skill_names(tx, project_id).await?;
    Ok(SkillsChange { before, after })
}

fn validate(skill: &Skill) -> Result<(), DbError> {
    skill
        .validate_instance()
        .map_err(|error| DbError::InvalidData(error.to_string()))
}

async fn insert_version(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    version: i32,
    skill: &Skill,
    actor: Actor<'_>,
) -> Result<(), DbError> {
    sqlx::query!(
        "INSERT INTO skill_versions (skill_id, version, description, body, files, created_by)
         VALUES ($1, $2, $3, $4, $5, $6)",
        id,
        version,
        skill.description,
        skill.body,
        Json(&skill.files) as _,
        actor.principal.display_name()
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn current_of(tx: &mut Transaction<'_, Postgres>, id: Uuid) -> Result<SkillRecord, DbError> {
    get_skill(&mut **tx, id)
        .await?
        .ok_or_else(|| DbError::NotFound(format!("skill `{id}`")))
}

async fn lock_current(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
) -> Result<SkillRecord, DbError> {
    sqlx::query_scalar!("SELECT id FROM skills WHERE id = $1 FOR UPDATE", id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| DbError::NotFound(format!("skill `{id}`")))?;
    current_of(tx, id).await
}

async fn check_known(
    tx: &mut Transaction<'_, Postgres>,
    skill_ids: &[Uuid],
) -> Result<(), DbError> {
    let known = sqlx::query_scalar!(
        r#"SELECT count(*) AS "count!" FROM skills WHERE id = ANY($1)"#,
        skill_ids
    )
    .fetch_one(&mut **tx)
    .await?;
    let distinct: std::collections::HashSet<&Uuid> = skill_ids.iter().collect();
    if usize::try_from(known).ok() != Some(distinct.len()) {
        return Err(DbError::NotFound("skill".into()));
    }
    Ok(())
}

async fn persona_skill_names(
    tx: &mut Transaction<'_, Postgres>,
    persona_id: Uuid,
) -> Result<Vec<String>, DbError> {
    Ok(sqlx::query_scalar!(
        "SELECT s.name FROM persona_skills ps JOIN skills s ON s.id = ps.skill_id
         WHERE ps.persona_id = $1 ORDER BY s.name",
        persona_id
    )
    .fetch_all(&mut **tx)
    .await?)
}

async fn project_skill_names(
    tx: &mut Transaction<'_, Postgres>,
    project_id: Uuid,
) -> Result<Vec<String>, DbError> {
    Ok(sqlx::query_scalar!(
        "SELECT s.name FROM project_skills ps JOIN skills s ON s.id = ps.skill_id
         WHERE ps.project_id = $1 ORDER BY s.name",
        project_id
    )
    .fetch_all(&mut **tx)
    .await?)
}

async fn stored_snapshot(
    tx: &mut Transaction<'_, Postgres>,
    run_id: RunId,
) -> Result<Vec<RunSkill>, DbError> {
    Ok(sqlx::query!(
        r#"SELECT name, version, files AS "files: Json<Vec<SkillFile>>"
           FROM run_skills WHERE run_id = $1 ORDER BY name"#,
        run_id.as_uuid()
    )
    .fetch_all(&mut **tx)
    .await?
    .into_iter()
    .map(|row| RunSkill {
        name: row.name,
        version: row.version,
        files: row.files.0,
    })
    .collect())
}

#[cfg(test)]
mod tests;
