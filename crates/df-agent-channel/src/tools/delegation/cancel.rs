//! `cancel_subtask`: the parent's agent cancels a subtask it created (`task-delegation` "Parent
//! cancels its own subtask", design D3, D4).

use df_core::TaskKey;
use df_core::task_transition::child_ended_text;
use df_db::DbError;
use serde_json::{Value, json};

use super::{Outcome, agent, text_arg};
use crate::ChannelContext;
use crate::error::ChannelError;
use df_orchestrator::run_context::RunContext;

pub(in crate::tools) async fn cancel_subtask(
    ctx: &ChannelContext,
    rc: &RunContext,
    args: &Value,
) -> Result<Outcome, ChannelError> {
    let key = text_arg(args, "task").unwrap_or_default();
    let reason = text_arg(args, "reason").unwrap_or_default();
    let not_a_subtask = || {
        Outcome::error(format!(
            "`{key}` is not a subtask of this task; you can cancel only tasks you created"
        ))
    };
    let Ok(parsed) = key.parse::<TaskKey>() else {
        return Ok(not_a_subtask());
    };
    let cancelled = df_db::cancel_subtask(
        &ctx.pool,
        rc.project.id,
        rc.task.id,
        &parsed,
        &reason,
        agent(rc),
    )
    .await;
    match cancelled {
        Ok(ended) => {
            let mut outcome = Outcome::ok(child_ended_text(&ended));
            outcome.structured = Some(json!({ "task": key, "status": "cancelled" }));
            Ok(outcome)
        }
        Err(DbError::NotFound(_)) => Ok(not_a_subtask()),
        Err(DbError::Conflict(why)) => {
            Ok(Outcome::error(format!("`{key}` was not cancelled: {why}")))
        }
        Err(DbError::TaskDeleted(_)) => Ok(Outcome::error(format!(
            "`{key}` was not cancelled: it was deleted"
        ))),
        Err(e) => Err(e.into()),
    }
}
