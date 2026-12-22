//! The tab "Memory" of the project settings page (`specs/agent-memory/spec.md`, "Memory tab",
//! "Editing memories in the UI", "Undo a run's memory changes", "Memory off per project"): the
//! project's memories of all scopes, the switch "Memory on", the modal of a memory
//! ([`form`]) and the undo of a run's memory changes ([`undo`]).
//!
//! The tab loads and saves through its own routes, never through the project form (its controls
//! belong to the panel `#memory-panel`, which every answer replaces). A memory is shown as plain
//! text everywhere: summary and content are escaped, never rendered as Markdown.

use axum::extract::{Form, Path, Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Extension, Router};
use df_core::memory::{Author, MemoryId, clean_display_name};
use df_core::{PersonaId, ProjectId, RunId};
use df_db::catalog::{Actor, PersonaRecord, ProjectRecord};
use df_db::memories::{
    AuthorFilter, MemoryFilter, MemoryRow, Provenance, RunMemoryChange, ScopeFilter, UndoOutcome,
    UndoReport, list, set_memory_enabled,
};
use maud::{Markup, html};
use serde::Deserialize;
use uuid::Uuid;

use super::{open_modal, saved_into};
use crate::WebState;
use crate::auth::CurrentUser;
use crate::components::forms::{SELECT_CLASS, select_chevron};
use crate::components::persona_avatar::color_class;
use crate::components::{
    ButtonKind, Icon, Tone, action_class, change_label_badge, empty_panel, filter_toggle, icon,
    short_time, task_link, task_link_class, tone_badge,
};
use crate::htmx::Region;
use crate::responses::{internal_error, not_found};

mod form;
mod undo;

#[cfg(test)]
mod tests;

/// The notice under the switch while memory is off.
pub(crate) const OFF_NOTICE: &str = "Memory is off. New runs get no memory block and no remember, recall or forget. Runs that started before keep their block; their memory calls fail. Board members can still edit and delete memories.";

/// The description of the switch "Memory on".
const SWITCH_DESCRIPTION: &str = "Runs get the memory block and the tools remember, recall and forget. Off: new runs get neither; memories stay.";

pub(super) fn routes() -> Router<WebState> {
    Router::new()
        .route("/projects/{key}/memory", get(region).post(form::create))
        .route("/projects/{key}/memory/enabled", post(set_enabled))
        .route("/projects/{key}/memory/new", get(form::new_modal))
        .route(
            "/projects/{key}/memory/undo",
            get(undo::confirm).post(undo::run),
        )
        .route(
            "/projects/{key}/memory/{id}",
            get(form::edit_modal).post(form::save),
        )
        .route("/projects/{key}/memory/{id}/delete", post(form::delete))
}

fn path(key: &str) -> String {
    format!("/projects/{key}/memory")
}

/// The tab "Memory" of the project page: after "Skills", without a save button of its own.
/// `filters` are the filters of the page's URL.
pub(super) fn tab(key: &str, filters: Option<&Filters>) -> super::Tab {
    super::Tab {
        id: "memory",
        label: "Memory",
        saves: false,
        panel: panel(key, filters),
    }
}

/// The panel of the tab: it loads its content when it scrolls into view. The filters of the
/// page's URL reach the panel's URL only as valid values.
fn panel(key: &str, filters: Option<&Filters>) -> Markup {
    let query = filters.map_or_default(Filters::query);
    let url = if query.is_empty() {
        path(key)
    } else {
        format!("{}?{query}", path(key))
    };
    html! {
        div id=(Region::MemoryPanel.id()) hx-get=(url) hx-trigger="intersect once" hx-swap="outerHTML" class="text-sm text-muted" {
            "Loading memories…"
        }
    }
}

/// The filters of the tab, as the toolbar form sends them.
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
pub(super) struct Filters {
    q: String,
    scope: String,
    author: String,
    pinned: Option<String>,
    run: String,
}

impl Filters {
    fn run_id(&self) -> Option<RunId> {
        Uuid::parse_str(&self.run).ok().map(RunId::from_uuid)
    }

    fn to_db(&self) -> MemoryFilter {
        MemoryFilter {
            text: Some(self.q.trim().to_owned()).filter(|q| !q.is_empty()),
            scope: match self.scope.as_str() {
                "" | "all" => ScopeFilter::All,
                "project" => ScopeFilter::Project,
                persona => Uuid::parse_str(persona).map_or(ScopeFilter::All, |id| {
                    ScopeFilter::Persona(PersonaId::from_uuid(id))
                }),
            },
            author: match self.author.as_str() {
                "agents" => AuthorFilter::Agents,
                "humans" => AuthorFilter::Humans,
                _ => AuthorFilter::All,
            },
            pinned_only: self.pinned.is_some(),
            run: None,
        }
    }

    /// The scope as the select shows it: `all`, `project` or a persona id; a value that is none
    /// of them is `all`.
    fn scope_value(&self) -> String {
        match self.to_db().scope {
            ScopeFilter::All => "all".to_owned(),
            ScopeFilter::Project => "project".to_owned(),
            ScopeFilter::Persona(id) => id.as_uuid().to_string(),
        }
    }

    /// The author as the select shows it: `all`, `agents` or `humans`.
    fn author_value(&self) -> &'static str {
        match self.to_db().author {
            AuthorFilter::All => "all",
            AuthorFilter::Agents => "agents",
            AuthorFilter::Humans => "humans",
        }
    }

    /// The filters of the "Filter" area in use: scope, author and pin. The search and the run
    /// are not in the area.
    fn advanced_count(&self) -> usize {
        usize::from(self.scope_value() != "all")
            + usize::from(self.author_value() != "all")
            + usize::from(self.pinned.is_some())
    }

    /// The query string of the filters in use, with only valid values: the search, the scope,
    /// the author, the pin and a run id.
    pub(super) fn query(&self) -> String {
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        if !self.q.trim().is_empty() {
            query.append_pair("q", &self.q);
        }
        if self.scope_value() != "all" {
            query.append_pair("scope", &self.scope_value());
        }
        if self.author_value() != "all" {
            query.append_pair("author", self.author_value());
        }
        if self.pinned.is_some() {
            query.append_pair("pinned", "on");
        }
        if let Some(run) = self.run_id() {
            query.append_pair("run", &run.to_string());
        }
        query.finish()
    }

    fn is_default(&self) -> bool {
        self.q.trim().is_empty() && self.advanced_count() == 0
    }
}

pub(super) fn project_id(project: &ProjectRecord) -> ProjectId {
    ProjectId::from_uuid(project.id)
}

pub(super) async fn project_of(
    state: &WebState,
    key: &str,
) -> Result<ProjectRecord, Box<Response>> {
    match df_db::catalog::get_project_by_key(&state.pool, key).await {
        Ok(Some(project)) => Ok(project),
        Ok(None) => Err(Box::new(not_found("The project"))),
        Err(e) => Err(Box::new(internal_error(&e))),
    }
}

/// `GET /projects/{key}/memory`: the content of the tab; a plain browser request opens the tab.
async fn region(
    State(state): State<WebState>,
    headers: HeaderMap,
    Path(key): Path<String>,
    Query(filters): Query<Filters>,
) -> Response {
    if !crate::htmx::is_htmx(&headers) {
        let run = filters
            .run_id()
            .map_or_else(String::new, |run| format!("&run={run}"));
        return Redirect::to(&format!("/projects/{key}?tab=memory{run}")).into_response();
    }
    let project = match project_of(&state, &key).await {
        Ok(project) => project,
        Err(response) => return *response,
    };
    let run = if filters.run.is_empty() {
        None
    } else {
        match undo::run_view(&state.pool, &project.key, filters.run_id()).await {
            Ok(view) => Some(view),
            Err(response) => return *response,
        }
    };
    match load(&state, &project, &filters, run.as_ref(), None).await {
        Ok(panel) => panel.into_response(),
        Err(e) => internal_error(&e),
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct EnabledForm {
    enabled: Option<String>,
}

/// `POST /projects/{key}/memory/enabled`: the switch "Memory on"; a missing `enabled` is off.
async fn set_enabled(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    Path(key): Path<String>,
    Form(form): Form<EnabledForm>,
) -> Response {
    let project = match project_of(&state, &key).await {
        Ok(project) => project,
        Err(response) => return *response,
    };
    let principal = user.principal();
    let actor = Actor {
        principal: &principal,
        roles: &user.roles,
    };
    if let Err(e) = set_memory_enabled(
        &state.pool,
        actor,
        project_id(&project),
        form.enabled.is_some(),
    )
    .await
    {
        return internal_error(&e);
    }
    match load(&state, &project, &Filters::default(), None, None).await {
        Ok(panel) => saved_into(Region::MemoryPanel.selector(), panel),
        Err(e) => internal_error(&e),
    }
}

/// The panel with the memories of `project` that match `filters`, or with what `run` (the run
/// of the filter) changed; `undone` is the result of an undo to show.
async fn load(
    state: &WebState,
    project: &ProjectRecord,
    filters: &Filters,
    run: Option<&undo::RunView>,
    undone: Option<&UndoReport>,
) -> Result<Markup, df_db::DbError> {
    let enabled = df_db::memories::memory_enabled(&state.pool, project_id(project)).await?;
    let personas = df_db::catalog::list_personas(&state.pool).await?;
    let mut memories = if run.is_some() {
        Vec::new()
    } else {
        list(&state.pool, project_id(project), &filters.to_db()).await?
    };
    mark_deleted_tasks(state, &mut memories).await?;
    let total = if memories.is_empty() && !filters.is_default() {
        list(&state.pool, project_id(project), &MemoryFilter::default())
            .await?
            .len()
    } else {
        memories.len()
    };
    Ok(content(&Panel {
        key: &project.key,
        enabled,
        filters,
        personas: &personas,
        memories: &memories,
        total,
        run,
        undone,
    }))
}

/// Fills `task_deleted` of the provenances of `memories`: the links to deleted tasks carry the
/// "deleted" marker (`task-retention` 7.3).
async fn mark_deleted_tasks(
    state: &WebState,
    memories: &mut [MemoryRow],
) -> Result<(), df_db::DbError> {
    let ids: Vec<Uuid> = memories
        .iter()
        .flat_map(|row| [row.created_by.task_id, row.updated_by.task_id])
        .flatten()
        .collect();
    if ids.is_empty() {
        return Ok(());
    }
    let deleted = df_db::memories::deleted_task_ids(&state.pool, &ids).await?;
    for row in memories.iter_mut() {
        for by in [&mut row.created_by, &mut row.updated_by] {
            if by.task_id.is_some_and(|id| deleted.contains(&id)) {
                by.task_deleted = true;
            }
        }
    }
    Ok(())
}

struct Panel<'a> {
    key: &'a str,
    enabled: bool,
    filters: &'a Filters,
    personas: &'a [PersonaRecord],
    memories: &'a [MemoryRow],
    /// Memories of the project without filters; tells an empty project from an empty result.
    total: usize,
    run: Option<&'a undo::RunView>,
    undone: Option<&'a UndoReport>,
}

fn content(panel: &Panel<'_>) -> Markup {
    let shown = panel
        .run
        .map_or(panel.memories.len(), |run| run.changes.len());
    // A project without memories has the empty state and no toolbar.
    let toolbar_shown = panel.run.is_some() || panel.total > 0;
    html! {
        div id=(Region::MemoryPanel.id()) class="space-y-4" {
            (enabled_row(panel.key, panel.enabled))
            @if !panel.enabled {
                div role="status" class="rounded-lg bg-status-waiting-bg px-4 py-3 text-sm text-status-waiting-fg" { (OFF_NOTICE) }
            }
            @if let Some(report) = panel.undone { (undo::result_notice(report)) }
            @if toolbar_shown {
                div class="flex justify-end" {
                    (open_modal(
                        &format!("{}/new", path(panel.key)),
                        "",
                        &format!("{} max-md:min-h-12", action_class(ButtonKind::Primary)),
                        html! { (icon(Icon::Plus)) "New" },
                    ))
                }
                (toolbar(panel))
            }
            @if let Some(run) = panel.run { (undo::run_panel(panel.key, run)) }
            @if let Some(run) = panel.run {
                (undo::run_rows(panel.key, run, panel.undone))
            } @else if panel.memories.is_empty() {
                (empty(panel))
            } @else {
                ul class="divide-y divide-border rounded-xl border border-border bg-panel" {
                    @for memory in panel.memories { (row(panel.key, memory, None)) }
                }
            }
            @if shown > 0 {
                p class="mt-4 text-sm text-muted" { (shown) " " @if shown == 1 { "memory" } @else { "memories" } }
            }
        }
    }
}

/// The switch "Memory on": it saves on change.
fn enabled_row(key: &str, on: bool) -> Markup {
    html! {
        div class="flex items-center gap-4 rounded-xl border border-border bg-panel px-4 py-3" {
            div class="min-w-0 flex-1 space-y-0.5" {
                p id="memory-on-title" class="text-sm font-medium text-text" { "Memory on" }
                p id="memory-on-desc" class="text-xs text-faint" { (SWITCH_DESCRIPTION) }
            }
            label class="inline-flex min-h-11 shrink-0 cursor-pointer items-center lg:min-h-10" {
                span class="relative h-5 w-9" {
                    input id="memory-on" name="enabled" type="checkbox" role="switch" value="on" checked[on]
                        hx-post={(path(key)) "/enabled"} hx-trigger="change" hx-target=(Region::MemoryPanel.selector()) hx-swap="outerHTML"
                        aria-labelledby="memory-on-title" aria-describedby="memory-on-desc" class="peer sr-only";
                    span aria-hidden="true" class="absolute inset-0 rounded-full bg-border-strong transition-colors peer-checked:bg-accent-strong peer-focus-visible:outline-2 peer-focus-visible:outline-offset-2 peer-focus-visible:outline-accent-strong" {}
                    span aria-hidden="true" class="absolute top-0.5 left-0.5 size-4 rounded-full bg-panel transition-transform peer-checked:translate-x-4" {}
                }
            }
        }
    }
}

/// The look of a filter select; [`SELECT_CLASS`] adds the chevron's room.
const SELECT_LOOK: &str = "min-h-11 rounded-lg border border-border-strong bg-panel py-1.5 pl-3 text-sm text-text lg:min-h-10";

/// The search and the collapsed "Filter" area (scope, author, pin), in one form that refreshes the
/// panel on a change, on a pause in typing and on Enter. The toolbar row has the run chip on the
/// left and the toggle and the search on the right; on a phone it is the search, then the toggle.
fn toolbar(panel: &Panel<'_>) -> Markup {
    let filters = panel.filters;
    let advanced = filters.advanced_count();
    let open = advanced > 0;
    let scope = filters.scope_value();
    let author = filters.author_value();
    let option = |value: &str, current: &str, label: &str| {
        html! { option value=(value) selected[value == current] { (label) } }
    };
    html! {
        form id="memory-filters" hx-get=(path(panel.key)) hx-target=(Region::MemoryPanel.selector()) hx-swap="outerHTML"
            hx-trigger="change, input delay:300ms from:#memory-q, submit" x-data=(format!("{{ open: {open} }}")) class="space-y-3" {
            @if !filters.run.is_empty() { input type="hidden" name="run" value=(filters.run); }
            div class="flex flex-wrap items-center justify-end gap-3 max-md:flex-col-reverse max-md:items-stretch" {
                @if let Some(run) = panel.run {
                    div class="mr-auto max-md:mr-0" { (undo::run_chip(panel.key, run)) }
                }
                (filter_toggle("Filter", "memory-filter-area", open, "open", advanced, None))
                label class="block md:w-[300px]" {
                    span class="sr-only" { "Search summary and content" }
                    input id="memory-q" name="q" type="search" value=(filters.q) placeholder="Search summary and content" autocomplete="off"
                        class="min-h-11 w-full rounded-lg border border-border-strong bg-panel px-3 py-1.5 text-base text-text placeholder:text-faint lg:min-h-10";
                }
            }
            div id="memory-filter-area" class="flex flex-wrap items-center justify-end gap-3" "x-show"="open" x-cloak[!open] {
                label for="memory-scope" class="text-sm text-muted" { "Scope" }
                span class="relative inline-flex" {
                    select id="memory-scope" name="scope" class={(SELECT_LOOK) " " (SELECT_CLASS)} {
                        (option("all", &scope, "All"))
                        (option("project", &scope, "Project"))
                        @for persona in panel.personas {
                            (option(&persona.id.to_string(), &scope, &clean_display_name(&persona.display_name)))
                        }
                    }
                    (select_chevron())
                }
                label for="memory-author" class="ml-2 text-sm text-muted" { "Author" }
                span class="relative inline-flex" {
                    select id="memory-author" name="author" class={(SELECT_LOOK) " " (SELECT_CLASS)} {
                        (option("all", author, "All"))
                        (option("agents", author, "Agents"))
                        (option("humans", author, "Board members"))
                    }
                    (select_chevron())
                }
                label class="ml-2 inline-flex min-h-11 cursor-pointer items-center gap-2 text-sm lg:min-h-10" {
                    input type="checkbox" name="pinned" value="on" checked[filters.pinned.is_some()] class="size-4 accent-accent-strong";
                    "Pinned only"
                }
            }
        }
    }
}

fn empty(panel: &Panel<'_>) -> Markup {
    let new = open_modal(
        &format!("{}/new", path(panel.key)),
        "",
        action_class(ButtonKind::Primary),
        html! { (icon(Icon::Plus)) "New memory" },
    );
    if panel.total == 0 {
        empty_panel(
            "No memories yet",
            "Agents save what later runs need with remember, and board members add memories here. A memory is a short text, for example \"Test foo is flaky under RBE\".",
            new,
        )
    } else {
        empty_panel(
            "No memories match",
            "Change the search or the filters to see more.",
            html! {},
        )
    }
}

/// The link to the page of a task or chat.
fn task_href(provenance: &Provenance) -> Option<String> {
    let key = provenance.task_key.as_deref()?;
    let folder = if provenance.task_kind == Some(df_core::TaskKind::Chat) {
        "chats"
    } else {
        "tasks"
    };
    Some(format!("/{folder}/{key}"))
}

/// A name of the author line: an agent with its task and run as links, a board member as text.
/// A link to a deleted task keeps the "deleted" marker and a muted colour (`task-retention` 7.3).
fn actor_markup(by: &Provenance) -> Markup {
    match by.author() {
        Author::Agent { persona, .. } => {
            let name = persona
                .as_deref()
                .map_or_else(|| "(persona deleted)".to_owned(), clean_display_name);
            html! {
                "agent " (name)
                @if let (Some(href), Some(key)) = (task_href(by), by.task_key.as_deref()) {
                    " ("
                    (task_link(&href, html! { (clean_display_name(key)) }, by.task_deleted, "relative z-10"))
                    @if let (Some(run), Some(number)) = (by.run_id, by.run_number) {
                        " "
                        a href={(href) "#run-card-" (run)}
                            class=(format!("relative z-10 {}", task_link_class(by.task_deleted))) {
                            "run " (number)
                        }
                    }
                    ")"
                }
            }
        }
        human @ Author::Human { .. } => html! { (human.to_string()) },
    }
}

/// The author line of a memory: the last changer, and the creator when someone else created it.
pub(crate) fn author_markup(row: &MemoryRow) -> Markup {
    author_line(&row.updated_by, &row.created_by)
}

pub(crate) fn author_line(last: &Provenance, creator: &Provenance) -> Markup {
    html! {
        (actor_markup(last))
        @if last.author() != creator.author() { ", created by " (actor_markup(creator)) }
    }
}

/// The scope badge: "Project" in neutral colours, or the persona's name in the persona's avatar
/// colours.
fn scope_badge(row: &MemoryRow) -> Markup {
    let label = row
        .persona_name
        .as_deref()
        .map_or_else(|| "Project".to_owned(), clean_display_name);
    let colours = row.persona_id.map_or_else(
        || "bg-sunk text-muted".to_owned(),
        |persona| color_class(persona.as_uuid()),
    );
    html! {
        span class={"inline-flex shrink-0 items-center rounded-md px-1.5 py-0.5 text-xs font-medium " (colours)} { (label) }
    }
}

/// A two-line row: the summary, then the scope badge, the author line with links, the date, the
/// id and the pin marker; `lead` is a badge before the scope badge (the action of a run filter).
/// The whole row opens the memory; the links sit above the row's click area.
fn row(key: &str, memory: &MemoryRow, lead: Option<Markup>) -> Markup {
    html! {
        li class="relative flex items-center gap-3 px-4 py-3 hover:bg-sunk" {
            div class="min-w-0 flex-1" {
                button type="button" hx-get={(path(key)) "/" (memory.id)} hx-target=(Region::ComposerSlot.selector()) hx-swap="innerHTML"
                    class="block w-full truncate text-left text-sm font-medium after:absolute after:inset-0" { (memory.summary) }
                (meta_line(memory, lead))
            }
            span class="text-faint" aria-hidden="true" { (icon(Icon::ChevronRight)) }
        }
    }
}

fn meta_line(memory: &MemoryRow, lead: Option<Markup>) -> Markup {
    html! {
        div class="mt-1 flex flex-wrap items-center gap-x-2 gap-y-1 text-meta text-muted" {
            @if let Some(lead) = lead { (lead) }
            (scope_badge(memory))
            span { (author_markup(memory)) }
            span { "· " (short_time(memory.updated_at)) }
            span class="font-mono text-faint" { (memory.id) }
            @if memory.pinned {
                span class="inline-flex items-center gap-1 font-medium text-accent-strong" { (icon(Icon::Pin)) "Pinned" }
            }
        }
    }
}

/// The trailing badge of a row after an undo.
fn outcome_badge(outcome: &UndoOutcome) -> Markup {
    match outcome {
        UndoOutcome::Undone => tone_badge(Tone::Completed, "Undone"),
        UndoOutcome::Skipped(_) => tone_badge(Tone::Waiting, "Skipped"),
    }
}

/// The text of a memory id typed in a URL, if it is one.
pub(super) fn parse_id(id: &str) -> Option<MemoryId> {
    id.parse().ok()
}

/// A change of a run for a row: the memory if it still exists.
pub(super) fn change_row(
    key: &str,
    change: &RunMemoryChange,
    memory: Option<&MemoryRow>,
    outcome: Option<&UndoOutcome>,
) -> Markup {
    let lead = change_label_badge(change.label);
    let trailing = outcome.map(outcome_badge);
    html! {
        @if let Some(memory) = memory {
            li class="relative flex items-center gap-3 px-4 py-3 hover:bg-sunk" {
                div class="min-w-0 flex-1" {
                    button type="button" hx-get={(path(key)) "/" (memory.id)} hx-target=(Region::ComposerSlot.selector()) hx-swap="innerHTML"
                        class="block w-full truncate text-left text-sm font-medium after:absolute after:inset-0" { (memory.summary) }
                    (meta_line(memory, Some(lead)))
                }
                @if let Some(trailing) = trailing { (trailing) }
                span class="text-faint" aria-hidden="true" { (icon(Icon::ChevronRight)) }
            }
        } @else {
            li class="flex items-center gap-3 px-4 py-3" {
                div class="min-w-0 flex-1" {
                    p class="truncate text-sm font-medium text-muted" { (change.summary) }
                    div class="mt-1 flex flex-wrap items-center gap-x-2 gap-y-1 text-meta text-muted" {
                        (lead)
                        span class="font-mono text-faint" { (change.memory) }
                    }
                }
                @if let Some(trailing) = trailing { (trailing) }
            }
        }
    }
}
