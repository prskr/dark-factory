//! The memory tools `remember`, `recall` and `forget` (`specs/factory-tools/spec.md`,
//! `specs/agent-memory/spec.md`, design D3, D4). Validation, limits, protection and the secret
//! scan are the rules of `df_core::memory` and `df_db::memories`; a refused call stores nothing.

use df_core::Principal;
use df_core::memory::{MemoryId, MemoryReason, MemoryScope, MemoryText};
use df_db::catalog::Actor;
use df_db::memories::{self, MemoryRow, MemoryWriteError, NewMemory, Visibility};
use serde_json::{Value, json};

use super::{Outcome, stored_text_outcome, text_arg};
use crate::ChannelContext;
use crate::error::ChannelError;
use df_orchestrator::run_context::RunContext;

/// Most memories `recall` returns for a query when the agent gives no `limit`.
const DEFAULT_RECALL_LIMIT: i64 = 10;

/// The agent of the run as the actor of a memory write.
fn agent(rc: &RunContext) -> Principal {
    Principal::agent(
        rc.persona.id,
        rc.persona.display_name.clone(),
        Some(rc.run.id),
        rc.task.id,
    )
}

fn visibility(rc: &RunContext) -> Visibility {
    Visibility {
        project: rc.project.id,
        persona: rc.persona.id,
    }
}

/// A refused write is a tool error the agent can act on; a database failure is an internal one.
fn refused(error: MemoryWriteError) -> Result<Outcome, ChannelError> {
    match error {
        MemoryWriteError::Db(db) => Err(db.into()),
        other => Ok(Outcome::error(other.to_string())),
    }
}

fn parse_id(id: &str) -> Result<MemoryId, String> {
    id.parse()
        .map_err(|_invalid| format!("`{id}` is not a memory id; ids look like m42"))
}

/// Creates a memory, or replaces summary and content of one with `id`.
pub(super) async fn remember(
    ctx: &ChannelContext,
    rc: &RunContext,
    args: &Value,
) -> Result<Outcome, ChannelError> {
    let text = match MemoryText::parse(
        &text_arg(args, "summary").unwrap_or_default(),
        &text_arg(args, "content").unwrap_or_default(),
    ) {
        Ok(text) => text,
        Err(problem) => return Ok(Outcome::error(problem.to_string())),
    };
    let principal = agent(rc);
    let actor = Actor {
        principal: &principal,
        roles: &[],
    };
    let (row, outcome) = if let Some(id) = text_arg(args, "id") {
        let id = match parse_id(&id) {
            Ok(id) => id,
            Err(problem) => return Ok(Outcome::error(problem)),
        };
        match memories::replace(&ctx.pool, actor, id, &text).await {
            Ok(row) => (row, "replaced"),
            Err(error) => return refused(error),
        }
    } else {
        let scope = match text_arg(args, "scope").as_deref() {
            Some("persona") => MemoryScope::Persona,
            _ => MemoryScope::Project,
        };
        let new = NewMemory {
            project: rc.project.id,
            persona: (scope == MemoryScope::Persona).then_some(rc.persona.id),
            text: &text,
            pinned: false,
        };
        match memories::create(&ctx.pool, actor, &new).await {
            Ok(row) => (row, "created"),
            Err(error) => return refused(error),
        }
    };
    Ok(Outcome {
        structured: Some(
            json!({"id": row.id.to_string(), "scope": row.scope.as_str(), "result": outcome}),
        ),
        ..Outcome::ok(format!(
            "Memory {} {outcome} (scope {}).",
            row.id, row.scope
        ))
    })
}

/// Searches the memories the run sees, or fetches some by id.
pub(super) async fn recall(
    ctx: &ChannelContext,
    rc: &RunContext,
    args: &Value,
) -> Result<Outcome, ChannelError> {
    if !memories::memory_enabled(&ctx.pool, rc.project.id).await? {
        return refused(MemoryWriteError::MemoryOff);
    }
    let query = text_arg(args, "query");
    let ids = args.get("ids").and_then(Value::as_array);
    let (found, not_found) = match (query, ids) {
        (Some(query), None) => {
            let scope = text_arg(args, "scope").and_then(|s| s.parse().ok());
            let limit = args
                .get("limit")
                .and_then(Value::as_i64)
                .unwrap_or(DEFAULT_RECALL_LIMIT);
            let found =
                memories::recall_search(&ctx.pool, visibility(rc), &query, scope, limit).await?;
            (found, Vec::new())
        }
        (None, Some(ids)) => {
            let mut wanted = Vec::with_capacity(ids.len());
            for id in ids.iter().filter_map(Value::as_str) {
                match parse_id(id) {
                    Ok(id) => wanted.push(id),
                    Err(problem) => return Ok(Outcome::error(problem)),
                }
            }
            let found = memories::recall_ids(&ctx.pool, visibility(rc), &wanted).await?;
            let not_found: Vec<String> = wanted
                .iter()
                .filter(|id| found.iter().all(|row| row.id != **id))
                .map(ToString::to_string)
                .collect();
            (found, not_found)
        }
        _ => {
            return Ok(Outcome::error("give exactly one of `query` and `ids`"));
        }
    };
    let memories: Vec<Value> = found.iter().map(memory_json).collect();
    Ok(stored_text_outcome(
        json!({"memories": memories, "not_found": not_found}),
    ))
}

fn memory_json(row: &MemoryRow) -> Value {
    json!({
        "id": row.id.to_string(),
        "scope": row.scope.as_str(),
        "summary": row.summary,
        "content": row.content,
        "pinned": row.pinned,
        "author": row.author_line(),
        "created_at": row.created_at.to_string(),
        "updated_at": row.updated_at.to_string(),
    })
}

/// Deletes an unprotected memory of the run's scopes.
pub(super) async fn forget(
    ctx: &ChannelContext,
    rc: &RunContext,
    args: &Value,
) -> Result<Outcome, ChannelError> {
    let id = match parse_id(&text_arg(args, "id").unwrap_or_default()) {
        Ok(id) => id,
        Err(problem) => return Ok(Outcome::error(problem)),
    };
    let reason = match MemoryReason::parse(&text_arg(args, "reason").unwrap_or_default()) {
        Ok(reason) => reason,
        Err(problem) => return Ok(Outcome::error(problem.to_string())),
    };
    let principal = agent(rc);
    let actor = Actor {
        principal: &principal,
        roles: &[],
    };
    match memories::delete(&ctx.pool, actor, id, Some(&reason)).await {
        Ok(()) => Ok(Outcome::ok(format!("Memory {id} deleted."))),
        Err(error) => refused(error),
    }
}

#[cfg(test)]
mod tests;
