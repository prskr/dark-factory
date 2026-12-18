//! The instance setting of the factory minion (factory-minion design D11): which model of which
//! model provider it calls, and the optional reasoning effort. One row that always exists; no
//! provider and model means the minion is off.

use df_core::ContinuationSummary;
use serde::Serialize;
use sqlx::{PgConnection, PgExecutor, PgPool};
use uuid::Uuid;

use crate::audit::{NewAuditEntry, write_audit_entry};
use crate::catalog::Actor;
use crate::notify::{Notification, publish};
use crate::pool::DbError;

/// Outbox kind of the job that makes the title of a task or chat; payload `{task_id}`.
pub const TASK_TITLE_KIND: &str = "minion.task_title";
/// Outbox kind of the job that fills an empty persona description; payload `{persona_id}`.
pub const PERSONA_DESCRIPTION_KIND: &str = "minion.persona_description";

/// Outbox kind of the job that updates the stored summary of a task; payload `{task_id}`.
pub const CONTINUATION_SUMMARY_KIND: &str = "minion.continuation_summary";
/// How old a `minion.continuation_summary` job may get before the dispatcher gives it up.
pub const CONTINUATION_SUMMARY_GIVE_UP_AFTER: std::time::Duration =
    std::time::Duration::from_hours(1);

/// Enqueues a `minion.persona_description` job for `persona_id` in the transaction of `conn`.
pub(crate) async fn enqueue_persona_description(
    conn: &mut PgConnection,
    persona_id: Uuid,
) -> Result<(), DbError> {
    crate::outbox::enqueue(
        conn,
        PERSONA_DESCRIPTION_KIND,
        &serde_json::json!({ "persona_id": persona_id }),
    )
    .await
}

/// Enqueues a `minion.continuation_summary` job for `task_id` unless the task has one that waits:
/// not done, not given up and not leased. That job reads its range when it runs, so it covers what
/// the caller changed. A leased job may have read its range already and does not count (design D6).
pub async fn enqueue_continuation_summary_unless_waiting(
    conn: &mut PgConnection,
    task_id: df_core::TaskId,
) -> Result<(), DbError> {
    let waiting = crate::outbox::has_waiting_job(
        &mut *conn,
        CONTINUATION_SUMMARY_KIND,
        task_id,
        CONTINUATION_SUMMARY_GIVE_UP_AFTER,
    )
    .await?;
    if waiting {
        return Ok(());
    }
    crate::outbox::enqueue(
        conn,
        CONTINUATION_SUMMARY_KIND,
        &serde_json::json!({ "task_id": task_id }),
    )
    .await
}

/// Enqueues the summary job of a task whose run just ended, when its project's strategy is
/// `minion` and the minion is on. The setting is read with `FOR SHARE`, like a persona save does:
/// a switch of the minion waits for this transaction or sees its job (design D6).
pub(crate) async fn after_run_end(
    conn: &mut PgConnection,
    task_id: df_core::TaskId,
) -> Result<(), DbError> {
    let minion_on = get_minion_for_share(conn).await?.is_some();
    let chosen = crate::catalog::continuation_summary_of_task(&mut *conn, task_id).await?;
    if chosen.map(|chosen| chosen.effective(minion_on)) == Some(ContinuationSummary::Minion) {
        enqueue_continuation_summary_unless_waiting(conn, task_id).await?;
    }
    Ok(())
}

/// Enqueues the title job of a new task or chat and returns `true` if the minion makes its title:
/// the task has no title from a person, a description to make one from, and the minion is on. The
/// setting is read once, without a lock: in a race with a switch the task gets the title request
/// instead of a job, which is still one of the two (design D8, D14). The caller then leaves the
/// request to the agent out.
pub(crate) async fn enqueue_title_job(
    conn: &mut PgConnection,
    task_id: df_core::TaskId,
    has_title: bool,
    description: &str,
) -> Result<bool, DbError> {
    if has_title || description.trim().is_empty() || get_minion(&mut *conn).await?.is_none() {
        return Ok(false);
    }
    crate::outbox::enqueue(
        conn,
        TASK_TITLE_KIND,
        &serde_json::json!({ "task_id": task_id }),
    )
    .await?;
    Ok(true)
}

/// Enqueues the description job of a saved persona that has a system prompt and no description,
/// while the minion is on. The setting is read with `FOR SHARE`: a switch of the minion waits for
/// this save or sees its persona (design D11).
pub(crate) async fn after_persona_save(
    conn: &mut PgConnection,
    persona: &crate::catalog::PersonaRecord,
) -> Result<(), DbError> {
    if get_minion_for_share(conn).await?.is_some()
        && persona.description.is_empty()
        && !persona.system_prompt.is_empty()
    {
        enqueue_persona_description(conn, persona.id).await?;
    }
    Ok(())
}

/// Longest reasoning effort the database accepts.
pub const REASONING_EFFORT_MAX_CHARS: usize = 32;

/// The model the minion calls while it is on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MinionSetting {
    pub provider_id: Uuid,
    pub model_id: String,
    /// Sent to the model as given; the accepted values depend on the model.
    pub reasoning_effort: Option<String>,
}

/// Whether `effort` is a lowercase word of at most [`REASONING_EFFORT_MAX_CHARS`] characters
/// (letters, digits, `_` and `-`, starting with a letter), as the database requires.
pub fn is_valid_reasoning_effort(effort: &str) -> bool {
    let mut chars = effort.chars();
    chars.next().is_some_and(|first| first.is_ascii_lowercase())
        && effort.len() <= REASONING_EFFORT_MAX_CHARS
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-'))
}

struct SettingRow {
    provider_id: Option<Uuid>,
    model_id: Option<String>,
    reasoning_effort: Option<String>,
}

impl SettingRow {
    fn into_setting(self) -> Option<MinionSetting> {
        Some(MinionSetting {
            provider_id: self.provider_id?,
            model_id: self.model_id?,
            reasoning_effort: self.reasoning_effort,
        })
    }
}

/// The setting, or `None` while the minion is off.
pub async fn get_minion(executor: impl PgExecutor<'_>) -> Result<Option<MinionSetting>, DbError> {
    let row = sqlx::query_as!(
        SettingRow,
        "SELECT provider_id, model_id, reasoning_effort FROM minion_settings"
    )
    .fetch_one(executor)
    .await?;
    Ok(row.into_setting())
}

/// Like [`get_minion`], with a `FOR SHARE` lock on the row until the transaction ends: a
/// concurrent [`set_minion`] waits for it, so the caller and a switch cannot both miss each
/// other's change (design D11).
pub async fn get_minion_for_share(
    conn: &mut PgConnection,
) -> Result<Option<MinionSetting>, DbError> {
    let row = sqlx::query_as!(
        SettingRow,
        "SELECT provider_id, model_id, reasoning_effort FROM minion_settings FOR SHARE"
    )
    .fetch_one(&mut *conn)
    .await?;
    Ok(row.into_setting())
}

/// Turns the minion on with `setting` or, with `None`, off, and audits the change as
/// `minion.update`. Notifies the policy watchers, which carry the minion route to the gateways.
/// An unknown model is a [`DbError::NotFound`], an invalid reasoning effort a
/// [`DbError::Conflict`].
pub async fn set_minion(
    pool: &PgPool,
    actor: Actor<'_>,
    setting: Option<&MinionSetting>,
) -> Result<(), DbError> {
    if let Some(effort) = setting.and_then(|s| s.reasoning_effort.as_deref())
        && !is_valid_reasoning_effort(effort)
    {
        return Err(DbError::Conflict(
            "the reasoning effort must be a lowercase word of at most 32 characters".into(),
        ));
    }
    let mut tx = pool.begin().await?;
    if let Some(setting) = setting {
        let exists = sqlx::query_scalar!(
            r#"SELECT EXISTS (SELECT 1 FROM model_provider_models
                              WHERE provider_id = $1 AND model_id = $2) AS "exists!""#,
            setting.provider_id,
            setting.model_id
        )
        .fetch_one(&mut *tx)
        .await?;
        if !exists {
            return Err(DbError::NotFound(format!(
                "model `{}` of provider `{}`",
                setting.model_id, setting.provider_id
            )));
        }
    }
    // Locks the row exclusively, before anything else of this transaction reads personas.
    let before = sqlx::query_as!(
        SettingRow,
        "SELECT provider_id, model_id, reasoning_effort FROM minion_settings FOR UPDATE"
    )
    .fetch_one(&mut *tx)
    .await?
    .into_setting();
    sqlx::query!(
        "UPDATE minion_settings SET provider_id = $1, model_id = $2, reasoning_effort = $3, \
         updated_at = now()",
        setting.map(|s| s.provider_id),
        setting.map(|s| s.model_id.as_str()),
        setting.and_then(|s| s.reasoning_effort.as_deref()),
    )
    .execute(&mut *tx)
    .await?;
    if before.is_none() && setting.is_some() {
        for persona_id in crate::catalog::personas_awaiting_description(&mut tx).await? {
            enqueue_persona_description(&mut tx, persona_id).await?;
        }
    }
    let entry = NewAuditEntry::new(
        actor.principal.clone(),
        actor.roles.to_vec(),
        "minion.update",
        "minion",
        "factory minion",
    )
    .with_details(&serde_json::json!({ "before": before, "after": setting }))?;
    write_audit_entry(&mut *tx, &entry).await?;
    publish(&mut *tx, &Notification::EgressPolicy).await?;
    tx.commit().await?;
    Ok(())
}

/// Whether the minion uses provider `provider_id`.
pub(crate) async fn uses_provider(
    conn: &mut PgConnection,
    provider_id: Uuid,
) -> Result<bool, DbError> {
    Ok(sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM minion_settings WHERE provider_id = $1) AS "used!""#,
        provider_id
    )
    .fetch_one(&mut *conn)
    .await?)
}

/// Whether the minion uses `model_id` of provider `provider_id`.
pub(crate) async fn uses_model(
    conn: &mut PgConnection,
    provider_id: Uuid,
    model_id: &str,
) -> Result<bool, DbError> {
    Ok(sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM minion_settings
                          WHERE provider_id = $1 AND model_id = $2) AS "used!""#,
        provider_id,
        model_id
    )
    .fetch_one(&mut *conn)
    .await?)
}

#[cfg(test)]
pub(crate) mod tests;
