//! The sidecars of a task's current run for humans (`specs/sidecar-services`, "Sidecar logs for
//! humans", design D13): the section "Sidecars" of the task's Overview and the log modal. Both
//! read the pod through the sandbox provider; nothing of a log is stored. Desktop only.

use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Redirect, Response};
use df_core::seams::{ProviderError, SidecarState};
use df_core::{RunId, TaskId};
use futures::StreamExt as _;
use maud::{Markup, html};
use uuid::Uuid;

use super::{Section, task_by_key};
use crate::WebState;
use crate::components::lists::SMALL_HEADING_CLASS;
use crate::components::log::{clean_line, log_line};
use crate::components::{ButtonKind, Icon, Tone, action_class, icon, wide_dialog_with_action};
use crate::htmx::Region;
use crate::layout::item_path;
use crate::responses::{internal_error, not_found};

const GONE: &str = "Logs are gone with the sandbox.";

/// The place of the section in the Overview: it loads when it shows, so never on a phone.
/// `ws-details-full` hides it in the collapsed details strip; the phone rule is a `max-*`
/// variant, so no display utility beats the strip rule from 1280 px (utilities win over the
/// components layer of the stylesheet).
pub(super) fn placeholder(task_key: &str) -> Markup {
    region(task_key, "intersect once", html! {})
}

fn region(task_key: &str, trigger: &str, content: Markup) -> Markup {
    html! {
        div id=(Region::TaskSidecars.id()) class="ws-details-full min-h-px max-md:hidden"
            hx-get={(item_path(task_key)) "/sidecars"} hx-trigger=(trigger) hx-swap="outerHTML" {
            (content)
        }
    }
}

/// The section as a disclosure that starts closed, like "Runs": the header with the chevrons and
/// the number of listed sidecars (`None` when a note stands alone), the rows or the note inside.
/// `open` is in `morphIgnore`, so a live update keeps the reader's choice. The root carries
/// `ws-details-full` for the collapsed details strip and the same phone rule as the placeholder.
fn framed(content: Markup, count: Option<usize>) -> Markup {
    html! {
        details id=(Region::TaskSidecars.id()) class="group ws-details-full max-md:hidden space-y-2.5 border-b border-border px-5 py-4" {
            summary class={"flex min-h-11 cursor-pointer list-none items-center gap-1 " (SMALL_HEADING_CLASS) " lg:min-h-8 [&::-webkit-details-marker]:hidden"} {
                span class="group-open:hidden" { (icon(Icon::ChevronRight)) }
                span class="hidden group-open:inline" { (icon(Icon::ChevronDown)) }
                "Sidecars"
                @if let Some(count) = count {
                    span class="ml-1 font-mono normal-case" { (count) }
                }
            }
            (content)
        }
    }
}

fn log_path(task_key: &str, run: Uuid, name: &str) -> String {
    format!("{}/runs/{run}/sidecars/{name}/log", item_path(task_key))
}

fn state_text(state: &SidecarState) -> &str {
    match state {
        SidecarState::Running => "running",
        SidecarState::Waiting(reason) if reason.is_empty() => "waiting",
        SidecarState::Terminated(reason) if reason.is_empty() => "terminated",
        SidecarState::Waiting(reason) | SidecarState::Terminated(reason) => reason,
    }
}

fn restarts_text(count: u32) -> String {
    match count {
        0 => "no restarts".to_owned(),
        1 => "1 restart".to_owned(),
        count => format!("{count} restarts"),
    }
}

fn row(task_key: &str, run: Uuid, name: &str, state: &SidecarState, restarts: u32) -> Markup {
    let tone = if *state == SidecarState::Running {
        Tone::Completed
    } else {
        Tone::Limited
    };
    html! {
        li class="flex items-center gap-2" {
            span aria-hidden="true" class={"size-2 shrink-0 rounded-full " (tone.dot_class())} {}
            div class="min-w-0 flex-1" {
                p class="truncate text-meta font-medium" { (name) }
                p class="truncate text-xs text-muted" { (state_text(state)) " · " (restarts_text(restarts)) }
            }
            button type="button" class="inline-flex h-7 shrink-0 items-center gap-1 rounded-lg border border-border-strong px-2 text-xs font-medium hover:bg-sunk"
                aria-label={"Log of sidecar " (name)} hx-get=(log_path(task_key, run, name))
                hx-target=(Region::ComposerSlot.selector()) hx-swap="innerHTML" { (icon(Icon::FileText)) "Log" }
        }
    }
}

/// `GET /tasks/{key}/sidecars`: the section of the current run, the latest one.
pub(super) async fn section(
    State(state): State<WebState>,
    section: Section,
    headers: HeaderMap,
    Path(key): Path<String>,
) -> Response {
    if !crate::htmx::is_htmx(&headers) {
        return Redirect::to(&item_path(&key)).into_response();
    }
    let task = match task_by_key(&state, section, &key).await {
        Ok(task) => task,
        Err(response) => return *response,
    };
    let runs = match df_db::task_views::list_runs(&state.pool, TaskId::from_uuid(task.id)).await {
        Ok(runs) => runs,
        Err(e) => return internal_error(&e),
    };
    let Some(run) = runs.first() else {
        return html! {}.into_response();
    };
    let run_id = RunId::from_uuid(run.id);
    let sidecars = match df_db::runs::run_sidecars(&state.pool, run_id).await {
        Ok(snapshot) => snapshot.sidecars,
        Err(e) => return internal_error(&e),
    };
    if sidecars.is_empty() {
        return html! {}.into_response();
    }
    let logs = futures::future::join_all(
        sidecars
            .iter()
            .map(|sidecar| state.provider.sidecar_logs(run_id, &sidecar.name)),
    )
    .await;
    let mut rows = Vec::new();
    let mut unreadable = false;
    for (sidecar, log) in sidecars.iter().zip(logs) {
        match log {
            Ok(log) => rows.push(row(
                &key,
                run.id,
                &sidecar.name,
                &log.state,
                log.restart_count,
            )),
            Err(ProviderError::NotFound(_)) => {}
            Err(error) => {
                tracing::warn!(%error, %run_id, sidecar = sidecar.name, "cannot read a sidecar");
                unreadable = true;
            }
        }
    }
    let note = |text| html! { p class="text-sm text-faint" { (text) } };
    if !rows.is_empty() {
        framed(
            html! { ul class="space-y-3" { @for row in &rows { (row) } } },
            Some(rows.len()),
        )
        .into_response()
    } else if unreadable {
        framed(note("The sidecars can't be read right now."), None).into_response()
    } else if run.state.is_terminal() {
        framed(note(GONE), None).into_response()
    } else {
        // The pod of the run doesn't exist yet.
        region(&key, "load delay:10s", html! {}).into_response()
    }
}

/// `GET /tasks/{key}/runs/{run}/sidecars/{name}/log`: the modal with the last lines; "Refresh"
/// loads it again.
pub(super) async fn log_modal(
    State(state): State<WebState>,
    section: Section,
    headers: HeaderMap,
    Path((key, run, name)): Path<(String, String, String)>,
) -> Response {
    if !crate::htmx::is_htmx(&headers) {
        return Redirect::to(&item_path(&key)).into_response();
    }
    let task = match task_by_key(&state, section, &key).await {
        Ok(task) => task,
        Err(response) => return *response,
    };
    let runs = match df_db::task_views::list_runs(&state.pool, TaskId::from_uuid(task.id)).await {
        Ok(runs) => runs,
        Err(e) => return internal_error(&e),
    };
    let Some(found) = runs
        .iter()
        .find(|candidate| candidate.id.to_string() == run)
    else {
        return not_found("The run");
    };
    let run_id = RunId::from_uuid(found.id);
    match df_db::runs::run_sidecars(&state.pool, run_id).await {
        Ok(snapshot) if snapshot.sidecars.iter().any(|s| s.name == name) => {}
        Ok(_) => return not_found("The sidecar"),
        Err(e) => return internal_error(&e),
    }
    let (subtitle, body) = match state.provider.sidecar_logs(run_id, &name).await {
        Ok(log) => {
            let lines: Result<Vec<String>, _> =
                log.lines.collect::<Vec<_>>().await.into_iter().collect();
            let lines = match lines {
                Ok(lines) => lines,
                Err(e) => return internal_error(&e),
            };
            let subtitle = format!(
                "{key} run {} · {} · {} · last 500 lines",
                found.number,
                state_text(&log.state),
                restarts_text(log.restart_count)
            );
            (subtitle, log_box(&lines))
        }
        Err(ProviderError::NotFound(_)) => (
            format!("{key} run {}", found.number),
            html! { p class="text-sm text-faint" { (GONE) } },
        ),
        Err(e) => return internal_error(&e),
    };
    let refresh = html! {
        button type="button" class={(action_class(ButtonKind::Secondary)) " inline-flex shrink-0 items-center gap-1.5"}
            hx-get=(log_path(&key, found.id, &name)) hx-target=(Region::ComposerSlot.selector()) hx-swap="innerHTML" {
            (icon(Icon::Refresh)) "Refresh"
        }
    };
    wide_dialog_with_action(
        "modal",
        &format!("Log of sidecar {name}"),
        refresh,
        html! {
            div class="space-y-3 p-4 md:p-6" {
                p class="text-sm text-muted" { (subtitle) }
                (body)
            }
        },
    )
    .into_response()
}

/// The lines of the log, numbered, as the build log shows them.
fn log_box(lines: &[String]) -> Markup {
    html! {
        div class="max-h-[60dvh] overflow-auto rounded-lg bg-sunk p-3 font-mono text-xs leading-5" tabindex="0" {
            @for (number, line) in (1..).zip(lines) {
                (log_line(number, "font-normal", &clean_line(line.trim_end_matches(['\r', '\n']))))
            }
        }
    }
}
