//! The live updates of a build page: new log lines, and the state when it changes. A build that is
//! over ends the stream (`specs/image-builds`, "Build logs").
//!
//! Like the task stream, each message is a bundle of `<hx-partial>` elements. A message carries
//! the id of the last log chunk it holds, so a reconnect continues there (`Last-Event-ID`), and
//! the line numbers are recomputed from the stored log.

use std::convert::Infallible;
use std::time::Duration;

use axum::Extension;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use df_core::ImageBuildState;
use df_db::Notification;
use df_db::image_builds::{ImageBuild, get_build, get_build_by_number, list_log, log_position};
use futures::StreamExt;
use jiff::Timestamp;
use maud::{Markup, html};
use serde::Deserialize;
use tokio::sync::broadcast;

use super::log::LogRenderer;
use super::page::details;
use crate::WebState;
use crate::auth::CurrentUser;
use crate::htmx::Region;
use crate::htmx::partial;
use crate::responses::{internal_error, not_found};

/// Safety net against lost notifications.
const POLL: Duration = Duration::from_secs(5);
/// Chunks of one message.
const BATCH: i64 = 100;

#[derive(Debug, Default, Deserialize)]
pub(super) struct AfterQuery {
    after: Option<i64>,
}

/// `GET /projects/{key}/builds/{number}/events`.
pub(super) async fn events(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    Path((key, number)): Path<(String, i64)>,
    headers: HeaderMap,
    Query(query): Query<AfterQuery>,
) -> Response {
    let build = match get_build_by_number(&state.pool, &key, number).await {
        Ok(Some(build)) => build,
        Ok(None) => return not_found("The build"),
        Err(e) => return internal_error(&e),
    };
    let cursor = headers
        .get("last-event-id")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse().ok())
        .or(query.after)
        .unwrap_or(0)
        .max(0);
    let position = match log_position(&state.pool, build.id, cursor).await {
        Ok(position) => position,
        Err(e) => return internal_error(&e),
    };
    let stream = BuildStream {
        rx: state.notifier.subscribe(),
        state,
        build,
        cursor,
        renderer: LogRenderer::after(position),
        sent_state: None,
        finished: false,
        check: true,
    };
    let events = futures::stream::unfold(stream, |mut s| async move {
        let event = s.next_event().await?;
        Some((Ok::<_, Infallible>(event), s))
    });
    Sse::new(events.take_until(tokio::time::sleep(user.until_refresh())))
        .keep_alive(KeepAlive::default())
        .into_response()
}

struct BuildStream {
    state: WebState,
    rx: broadcast::Receiver<Notification>,
    build: ImageBuild,
    /// Id of the last chunk sent.
    cursor: i64,
    renderer: LogRenderer,
    /// The state the page shows; `None` until the first check (the page rendered it already).
    sent_state: Option<ImageBuildState>,
    /// The final message went out: the stream ends.
    finished: bool,
    check: bool,
}

impl BuildStream {
    async fn next_event(&mut self) -> Option<Event> {
        loop {
            if self.finished {
                return None;
            }
            match self.step().await {
                Ok(Some(event)) => return Some(event),
                Ok(None) => {
                    if self.finished || !self.wait_for_change().await {
                        return None;
                    }
                }
                Err(error) => {
                    tracing::warn!(%error, build = %self.build.id, "build event stream failed");
                    return None;
                }
            }
        }
    }

    async fn step(&mut self) -> Result<Option<Event>, df_db::DbError> {
        let chunks = list_log(&self.state.pool, self.build.id, self.cursor, BATCH).await?;
        let mut partials: Vec<Markup> = Vec::new();
        if !chunks.is_empty() {
            let lines = html! { @for chunk in &chunks { (self.renderer.render(chunk)) } };
            self.cursor = chunks.last().map_or(self.cursor, |chunk| chunk.id);
            partials.push(partial(
                Region::BuildLogEmpty.selector(),
                "delete",
                html! {},
            ));
            partials.push(partial(Region::BuildLog.selector(), "beforeend", lines));
        }
        let full = i64::try_from(chunks.len()).is_ok_and(|n| n >= BATCH);
        if self.check && !full {
            self.check = false;
            if let Some(state) = self.state_partials().await? {
                partials.extend(state);
            } else {
                // Output arrived with the end of the build: send it before the end.
                self.check = true;
                if partials.is_empty() {
                    return Box::pin(self.step()).await;
                }
            }
        }
        if partials.is_empty() {
            return Ok(None);
        }
        let mut event = Event::default().data(html! { @for p in &partials { (p) } }.into_string());
        if !chunks.is_empty() {
            event = event.id(self.cursor.to_string());
        }
        Ok(Some(event))
    }

    /// The details when the state changed; with the end of the build the "Live" badge, the
    /// "Follow" switch and the stream element go away, which closes the connection. `None` while log chunks of a
    /// build that is over have not been sent.
    async fn state_partials(&mut self) -> Result<Option<Vec<Markup>>, df_db::DbError> {
        let Some(build) = get_build(&self.state.pool, self.build.id).await? else {
            self.finished = true;
            return Ok(Some(Vec::new()));
        };
        let over = build.state.is_terminal();
        if over
            && !list_log(&self.state.pool, build.id, self.cursor, 1)
                .await?
                .is_empty()
        {
            return Ok(None);
        }
        // The page showed `self.build` when it was rendered; compare with what was sent last.
        let shown = self.sent_state.unwrap_or(self.build.state);
        self.sent_state = Some(build.state);
        let mut partials = Vec::new();
        if shown != build.state {
            partials.push(partial(
                Region::BuildDetails.selector(),
                "outerHTML",
                details(&build, Timestamp::now()),
            ));
        }
        if over {
            partials.push(partial(Region::BuildLive.selector(), "delete", html! {}));
            partials.push(partial(Region::BuildFollow.selector(), "delete", html! {}));
            partials.push(partial(Region::BuildStream.selector(), "delete", html! {}));
            self.finished = true;
        }
        self.build = build;
        Ok(Some(partials))
    }

    /// Waits for a notification about this build or the poll interval; `false` once the notifier
    /// is gone.
    async fn wait_for_change(&mut self) -> bool {
        loop {
            match tokio::time::timeout(POLL, self.rx.recv()).await {
                Err(_elapsed) => {
                    self.check = true;
                    return true;
                }
                Ok(Ok(Notification::ImageBuildLog { build_id, .. }))
                    if build_id == self.build.id =>
                {
                    return true;
                }
                Ok(Ok(Notification::ImageBuildChanged { build_id }))
                    if build_id == self.build.id =>
                {
                    self.check = true;
                    return true;
                }
                Ok(Ok(Notification::Reconnected) | Err(broadcast::error::RecvError::Lagged(_))) => {
                    self.check = true;
                    return true;
                }
                Ok(Ok(_)) => {}
                Ok(Err(broadcast::error::RecvError::Closed)) => return false,
            }
        }
    }
}
