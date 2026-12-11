//! The memories of the seed (`iter6-agent-memory`): a pinned memory of a board member and two
//! memories of an agent, one in the project scope and one in the persona scope. They are written
//! with plain queries because the `df_db` writers need the run of an agent, which a seed has not.
//! A memory is identified by its project and summary and left as it is when it exists.

#![expect(
    clippy::disallowed_methods,
    reason = "SQL: runtime queries write memories of an agent without a run (AGENTS.md, \"Database access\"); no Locator in this module"
)]

use anyhow::{Context, Result};
use df_db::PgPool;
use uuid::Uuid;

/// Who wrote a seeded memory.
#[derive(Debug, Clone, Copy)]
pub enum Writer {
    /// A board member of that display name.
    Human(&'static str),
    /// The agent of the persona.
    Agent,
}

/// A memory to seed.
#[derive(Debug, Clone, Copy)]
pub struct SeedMemory {
    pub summary: &'static str,
    pub content: &'static str,
    /// In the scope of the persona, or of the whole project.
    pub persona_scope: bool,
    pub writer: Writer,
    pub pinned: bool,
}

/// Writes the memories that do not exist in `project` yet; `persona` is the persona of the agent
/// and of the persona scope.
pub async fn ensure_memories(
    pool: &PgPool,
    project: Uuid,
    persona: Uuid,
    memories: &[SeedMemory],
) -> Result<()> {
    for memory in memories {
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM memories WHERE project_id = $1 AND summary = $2)",
        )
        .bind(project)
        .bind(memory.summary)
        .fetch_one(pool)
        .await?;
        if !exists {
            insert(pool, project, persona, memory)
                .await
                .with_context(|| format!("seed the memory `{}`", memory.summary))?;
        }
    }
    Ok(())
}

async fn insert(pool: &PgPool, project: Uuid, persona: Uuid, memory: &SeedMemory) -> Result<()> {
    let (kind, agent, user) = match memory.writer {
        Writer::Agent => ("agent", Some(persona), None),
        Writer::Human(name) => (
            "human",
            None,
            Some(
                df_db::users::upsert_user(pool, "e2e seed", name, name)
                    .await?
                    .as_uuid(),
            ),
        ),
    };
    let mut tx = pool.begin().await?;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO memories
             (project_id, persona_id, summary, content, pinned,
              created_by_kind, created_by_persona_id, created_by_user_id,
              updated_by_kind, updated_by_persona_id, updated_by_user_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $6, $7, $8)
         RETURNING id",
    )
    .bind(project)
    .bind(memory.persona_scope.then_some(persona))
    .bind(memory.summary)
    .bind(memory.content)
    .bind(memory.pinned)
    .bind(kind)
    .bind(agent)
    .bind(user)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO memory_changes (project_id, memory_id, action, actor_kind, persona_id, user_id)
         VALUES ($1, $2, 'create', $3, $4, $5)",
    )
    .bind(project)
    .bind(id)
    .bind(kind)
    .bind(agent)
    .bind(user)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}
