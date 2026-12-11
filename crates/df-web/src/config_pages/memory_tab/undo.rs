//! The run filter of the Memory tab and the undo of a run's memory changes
//! (`specs/agent-memory/spec.md`, "Undo a run's memory changes", "Undo skips what it cannot
//! revert"): the run panel with "Undo memory changes of this run", its confirmation and the
//! result with the memories that were skipped.

use axum::Extension;
use axum::extract::{Form, Path, Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Redirect, Response};
use df_core::memory::clean_display_name;
use df_core::{RunId, TaskKey};
use df_db::DbError;
use df_db::catalog::Actor;
use df_db::memories::{
    ChangeLabel, MemoryRow, MemoryWriteError, RunInfo, RunMemoryChange, UndoOutcome, UndoReport,
    get, run_changes, run_info, undo_run,
};
use maud::{Markup, html};
use serde::Deserialize;
use sqlx::PgPool;
use uuid::Uuid;

use super::{Filters, change_row, load, path, project_of};
use crate::WebState;
use crate::auth::CurrentUser;
use crate::components::{
    ButtonKind, DialogStyle, Icon, action_class, change_label_text, dialog_with, icon,
};
use crate::config_pages::{open_modal, saved_into};
use crate::htmx::Region;
use crate::responses::{internal_error, invalid, not_found};

/// A run and what it changed in memory.
pub(super) struct RunView {
    id: RunId,
    info: RunInfo,
    /// Each change with its memory, `None` once the memory is deleted.
    rows: Vec<(RunMemoryChange, Option<MemoryRow>)>,
    pub(super) changes: Vec<RunMemoryChange>,
}

impl RunView {
    /// "DF-40 run 1".
    fn name(&self) -> String {
        format!("{} run {}", self.info.task_key, self.info.number)
    }

    fn count(&self, label: ChangeLabel) -> usize {
        self.changes.iter().filter(|c| c.label == label).count()
    }
}

/// The task, number and persona of run `id`; `None` for an unknown run and for a run of another
/// project than `project_key`.
async fn run_of_project(
    pool: &PgPool,
    project_key: &str,
    id: RunId,
) -> Result<Option<RunInfo>, DbError> {
    Ok(run_info(pool, id).await?.filter(|info| {
        info.task_key
            .parse::<TaskKey>()
            .is_ok_and(|key| key.project().as_str() == project_key)
    }))
}

/// The run `id` with its `info` and its memory changes.
async fn view_of(pool: &PgPool, id: RunId, info: RunInfo) -> Result<RunView, DbError> {
    let changes = run_changes(pool, id).await?;
    let mut rows = Vec::with_capacity(changes.len());
    for change in &changes {
        rows.push((change.clone(), get(pool, change.memory).await?));
    }
    Ok(RunView {
        id,
        info,
        rows,
        changes,
    })
}

/// The run with its memory changes, or the 404 "The run" for no id, an unknown run and a run of
/// another project than `project_key`.
pub(super) async fn run_view(
    pool: &PgPool,
    project_key: &str,
    id: Option<RunId>,
) -> Result<RunView, Box<Response>> {
    let Some(id) = id else {
        return Err(Box::new(not_found("The run")));
    };
    match run_of_project(pool, project_key, id).await {
        Ok(Some(info)) => view_of(pool, id, info)
            .await
            .map_err(|e| Box::new(internal_error(&e))),
        Ok(None) => Err(Box::new(not_found("The run"))),
        Err(e) => Err(Box::new(internal_error(&e))),
    }
}

/// The chip of the toolbar: the run of the filter, with a button that clears it.
pub(super) fn run_chip(key: &str, run: &RunView) -> Markup {
    html! {
        span class="inline-flex items-center gap-1 rounded-full bg-sunk py-0.5 pr-0.5 pl-3 text-sm text-text" {
            "Run: " (run.name())
            button type="button" aria-label="Clear the run filter" hx-get=(path(key)) hx-target=(Region::MemoryPanel.selector()) hx-swap="outerHTML"
                class="inline-flex size-7 items-center justify-center rounded-full text-muted hover:bg-border" { (icon(Icon::Close)) }
        }
    }
}

/// The panel under the toolbar: what the run did and the button to undo it.
pub(super) fn run_panel(key: &str, run: &RunView) -> Markup {
    let created = run.count(ChangeLabel::Created);
    let replaced = run.count(ChangeLabel::Replaced);
    let deleted = run.count(ChangeLabel::Deleted);
    html! {
        div class="flex flex-wrap items-center justify-between gap-3 rounded-xl bg-sunk px-4 py-3" {
            div class="min-w-0" {
                p class="text-sm font-medium" { "Memory changes of " (run.name()) ", persona " (clean_display_name(&run.info.persona_name)) }
                p class="text-meta text-muted" {
                    @if run.changes.is_empty() {
                        "This run did not change any memory."
                    } @else {
                        "Created " (created) ", replaced " (replaced) ", deleted " (deleted) "."
                    }
                }
            }
            @if !run.changes.is_empty() {
                (open_modal(
                    &format!("{}/undo?run={}", path(key), run.id),
                    "",
                    action_class(ButtonKind::Secondary),
                    html! { (icon(Icon::Undo)) "Undo memory changes of this run" },
                ))
            }
        }
    }
}

/// The rows of the memories the run changed, with the result of an undo.
pub(super) fn run_rows(key: &str, run: &RunView, undone: Option<&UndoReport>) -> Markup {
    html! {
        @if run.rows.is_empty() {
            p class="rounded-xl border border-dashed border-border-strong px-4 py-6 text-center text-sm text-muted" {
                "This run did not create, replace or delete a memory."
            }
        } @else {
            ul class="divide-y divide-border rounded-xl border border-border bg-panel" {
                @for (change, memory) in &run.rows {
                    @let outcome = undone.and_then(|report| {
                        report.entries.iter().find(|entry| entry.memory == change.memory).map(|entry| &entry.outcome)
                    });
                    (change_row(key, change, memory.as_ref(), outcome))
                }
            }
        }
    }
}

/// The notice above the run panel after an undo: how many changes were undone and why the others
/// were not.
pub(super) fn result_notice(report: &UndoReport) -> Markup {
    let skipped: Vec<_> = report
        .entries
        .iter()
        .filter_map(|entry| match &entry.outcome {
            UndoOutcome::Skipped(reason) => Some((entry, reason)),
            UndoOutcome::Undone => None,
        })
        .collect();
    let tone = if skipped.is_empty() {
        "bg-status-completed-bg text-status-completed-fg"
    } else {
        "bg-status-waiting-bg text-status-waiting-fg"
    };
    html! {
        div role="status" class={"space-y-1 rounded-lg px-4 py-3 text-sm " (tone)} {
            p class="font-medium" {
                (report.undone()) " of " (report.entries.len()) " memory changes undone, " (report.skipped()) " skipped"
            }
            @for (entry, reason) in skipped {
                p {
                    span class="font-mono" { (entry.memory) }
                    " " (entry.summary) " "
                    "Skipped: " (reason) "."
                }
            }
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct RunQuery {
    run: String,
}

fn parse_run(run: &str) -> Option<RunId> {
    Uuid::parse_str(run).ok().map(RunId::from_uuid)
}

/// `GET /projects/{key}/memory/undo?run=`: the confirmation, which names the memories.
pub(super) async fn confirm(
    State(state): State<WebState>,
    headers: HeaderMap,
    Path(key): Path<String>,
    Query(query): Query<RunQuery>,
) -> Response {
    let id = parse_run(&query.run);
    if !crate::htmx::is_htmx(&headers) {
        let run = id.map_or_else(String::new, |id| format!("&run={id}"));
        return Redirect::to(&format!("/projects/{key}?tab=memory{run}")).into_response();
    }
    let project = match project_of(&state, &key).await {
        Ok(project) => project,
        Err(response) => return *response,
    };
    let view = match run_view(&state.pool, &project.key, id).await {
        Ok(view) if !view.changes.is_empty() => view,
        Ok(_) => return not_found("The run"),
        Err(response) => return *response,
    };
    let count = view.changes.len();
    let url = format!("{}/undo", path(&key));
    dialog_with(
        "modal",
        &format!("Undo memory changes of {}?", view.name()),
        DialogStyle::Sheet,
        html! {
            div class="space-y-3 text-sm" {
                p {
                    "Sets " (count) " " @if count == 1 { "memory" } @else { "memories" }
                    " back to their state before the run's first change. A memory that someone else changed afterwards stays as it is."
                }
                ul class="space-y-1" {
                    @for change in &view.changes {
                        li class="flex items-baseline gap-2" {
                            span class="font-mono text-faint" { (change.memory) }
                            span class="min-w-0 flex-1 truncate" { (change.summary) }
                            span class="text-muted" { (change_label_text(change.label)) }
                        }
                    }
                }
            }
            div class="mt-5 flex flex-col-reverse gap-2 md:flex-row md:justify-end" {
                button type="button" "x-on:click"="$el.closest('dialog').close()" class=(action_class(ButtonKind::Secondary)) { "Keep changes" }
                button type="button" hx-post=(url) hx-vals=(format!("{{\"run\": \"{}\"}}", view.id))
                    hx-target=(Region::MemoryPanel.selector()) hx-swap="outerHTML" class=(action_class(ButtonKind::Danger)) {
                    (icon(Icon::Undo)) "Undo " (count) " " @if count == 1 { "change" } @else { "changes" }
                }
            }
        },
    )
    .into_response()
}

/// `POST /projects/{key}/memory/undo`: undoes the run's memory changes and shows the result.
pub(super) async fn run(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    Path(key): Path<String>,
    Form(query): Form<RunQuery>,
) -> Response {
    let project = match project_of(&state, &key).await {
        Ok(project) => project,
        Err(response) => return *response,
    };
    let Some(id) = parse_run(&query.run) else {
        return not_found("The run");
    };
    let info = match run_of_project(&state.pool, &project.key, id).await {
        Ok(Some(info)) => info,
        Ok(None) => return not_found("The run"),
        Err(e) => return internal_error(&e),
    };
    let principal = user.principal();
    let actor = Actor {
        principal: &principal,
        roles: &user.roles,
    };
    let report = match undo_run(&state.pool, actor, id).await {
        Ok(report) => report,
        Err(MemoryWriteError::Db(e)) => return internal_error(&e),
        Err(other) => {
            return invalid(html! { p class="text-sm text-failed" { (other.to_string()) } });
        }
    };
    let view = match view_of(&state.pool, id, info).await {
        Ok(view) => view,
        Err(e) => return internal_error(&e),
    };
    let filters = Filters {
        run: id.to_string(),
        ..Filters::default()
    };
    match load(&state, &project, &filters, Some(&view), Some(&report)).await {
        Ok(panel) => saved_into(Region::MemoryPanel.selector(), panel),
        Err(e) => internal_error(&e),
    }
}
