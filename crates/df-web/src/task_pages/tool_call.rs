//! The content of one tool call, loaded when its row is opened (design D1 of
//! `lazy-tool-call-content`): `GET /tasks/{key}/tool-calls/{item}` and
//! `GET /chats/{key}/tool-calls/{item}`, one handler for both sections. `{item}` is the id of
//! the stored item, the number in the row's DOM id `item-<id>`. The answer is the HTML fragment
//! that replaces the row's load button: the locations, the blocks and the note "Truncated", from
//! the same functions that fill a changed row. A deleted task or chat answers `410 Gone`, also
//! before its data is purged; an unknown item, an item of another task or chat and an item that
//! is not a tool call answer `404`.

use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Redirect, Response};
use df_core::TaskId;

use super::{Section, content_task_by_key};
use crate::WebState;
use crate::layout::item_path;
use crate::responses::{internal_error, not_found};

/// `GET .../tool-calls/{item}`.
pub(crate) async fn tool_call_content(
    State(state): State<WebState>,
    section: Section,
    headers: HeaderMap,
    Path((key, item)): Path<(String, String)>,
) -> Response {
    // A request that does not come from htmx gets the page of the task or chat, as for the
    // memory block.
    if !crate::htmx::is_htmx(&headers) {
        return Redirect::to(&item_path(&key)).into_response();
    }
    let task = match content_task_by_key(&state, section, &key).await {
        Ok(task) => task,
        Err(response) => return *response,
    };
    let Ok(item_id) = item.parse::<i64>() else {
        return not_found("The tool call");
    };
    let stored =
        match df_db::task_views::transcript_item(&state.pool, TaskId::from_uuid(task.id), item_id)
            .await
        {
            Ok(stored) => stored,
            Err(e) => return internal_error(&e),
        };
    let Some(stored) = stored else {
        return not_found("The tool call");
    };
    match crate::transcript::tool_call_content(&stored) {
        Some(content) => content.into_response(),
        None => not_found("The tool call"),
    }
}
