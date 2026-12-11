//! `search_history`: full-text search over the tasks and transcripts of the run's project
//! (`specs/factory-tools/spec.md`, `specs/history-search/spec.md`, design D3, D9).

use df_core::secrets::builtin_rules;
use df_db::history_search::{HistoryHit, HitSource, excerpt, search};
use serde_json::{Value, json};

use super::{Outcome, stored_text_outcome, text_arg};
use crate::ChannelContext;
use crate::error::ChannelError;
use df_orchestrator::run_context::RunContext;

/// Most hits of one call when the agent gives no `limit`.
const DEFAULT_LIMIT: i64 = 10;

/// Searches the project's history. The full title and text of every hit are masked first
/// (`df_core::secrets`); only then the text is cut around the match and the matched words marked.
pub(super) async fn search_history(
    ctx: &ChannelContext,
    rc: &RunContext,
    args: &Value,
) -> Result<Outcome, ChannelError> {
    let query = text_arg(args, "query").unwrap_or_default();
    let limit = args
        .get("limit")
        .and_then(Value::as_i64)
        .unwrap_or(DEFAULT_LIMIT);
    let found = search(&ctx.pool, rc.project.id, &query, limit).await?;
    let rules = builtin_rules();
    let mut hits = Vec::with_capacity(found.len());
    for hit in &found {
        let text = rules.mask_text(&hit.text);
        let marked = excerpt(&ctx.pool, &query, &text).await?;
        hits.push(hit_json(hit, &rules.mask_text(&hit.title), &marked));
    }
    let mut task_keys: Vec<&str> = found.iter().map(|hit| hit.task_key.as_str()).collect();
    task_keys.sort_unstable();
    task_keys.dedup();
    let mut outcome = stored_text_outcome(json!({ "hits": hits }));
    outcome.audit.insert("hit_tasks".into(), json!(task_keys));
    Ok(outcome)
}

fn hit_json(hit: &HistoryHit, title: &str, text: &str) -> Value {
    let mut json = json!({
        "source": match hit.source {
            HitSource::Message => "message",
            HitSource::Task => "task",
        },
        "task": hit.task_key,
        "task_kind": hit.task_kind.as_str(),
        "title": title,
        "time": hit.at.to_string(),
        "author": hit.author,
        "text": text,
    });
    if let (Some(run), Some(object)) = (hit.run_number, json.as_object_mut()) {
        object.insert("run".into(), json!(run));
    }
    json
}

#[cfg(test)]
mod tests;
