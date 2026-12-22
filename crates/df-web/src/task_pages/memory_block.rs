//! The modal that shows the memory block a run got at its start (`specs/agent-memory/spec.md`,
//! "Memory on the run view"): the stored text as plain text, never rendered as Markdown. Served
//! under `/tasks/{key}/runs/{run}/memory-block` and `/chats/{key}/runs/{run}/memory-block`; a
//! deleted task answers `410 Gone` (design D9), also before the purge removed the block.

use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Redirect, Response};
use df_core::RunId;
use df_db::memories::run_memory_context;
use maud::html;
use uuid::Uuid;

use super::{Section, content_task_by_key};
use crate::WebState;
use crate::components::{DialogStyle, dialog_with};
use crate::layout::item_path;
use crate::responses::{internal_error, not_found};

/// `GET .../runs/{run}/memory-block`.
pub(crate) async fn memory_block(
    State(state): State<WebState>,
    section: Section,
    headers: HeaderMap,
    Path((key, run)): Path<(String, String)>,
) -> Response {
    if !crate::htmx::is_htmx(&headers) {
        return Redirect::to(&item_path(&key)).into_response();
    }
    let task = match content_task_by_key(&state, section, &key).await {
        Ok(task) => task,
        Err(response) => return *response,
    };
    let Ok(run_id) = Uuid::parse_str(&run).map(RunId::from_uuid) else {
        return not_found("The run");
    };
    let runs = match df_db::task_views::list_runs(&state.pool, df_core::TaskId::from_uuid(task.id))
        .await
    {
        Ok(runs) => runs,
        Err(e) => return internal_error(&e),
    };
    let Some(number) = runs
        .iter()
        .find(|candidate| candidate.id == run_id.as_uuid())
        .map(|candidate| candidate.number)
    else {
        return not_found("The run");
    };
    let context = match run_memory_context(&state.pool, run_id).await {
        Ok(Some(context)) if !context.block.is_empty() => context,
        Ok(_) => return not_found("The memory block"),
        Err(e) => return internal_error(&e),
    };
    dialog_with(
        "modal",
        &format!("Memory block of {key} run {number}"),
        DialogStyle::Wide,
        html! {
            div class="space-y-3 p-4 md:p-6" {
                p class="text-sm text-muted" {
                    "Stored when the run started: " (context.pinned) " pinned, " (context.indexed) " in index"
                    @if context.left_out > 0 { ", " (context.left_out) " left out" }
                    ". Later changes are not in it."
                }
                pre class="max-h-[60dvh] overflow-auto whitespace-pre-wrap break-words rounded-lg bg-sunk p-3 font-mono text-xs text-text" { (context.block) }
            }
        },
    )
    .into_response()
}
