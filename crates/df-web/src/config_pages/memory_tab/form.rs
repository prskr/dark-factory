//! The modal of a memory: "New memory", "Edit memory <id>" with its history, and the delete
//! confirmation (`specs/agent-memory/spec.md`, "Editing memories in the UI", "Memory history").
//!
//! The content is a source-only Markdown field ([`Preview::SourceOnly`]): highlighted, never
//! rendered. A board member's save runs the same validation and secret scan as an agent's write.

use axum::Extension;
use axum::extract::{Form, Path, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Redirect, Response};
use df_core::PersonaId;
use df_core::memory::{MemoryError, MemoryText, clean_display_name};
use df_db::catalog::{Actor, PersonaRecord, ProjectRecord};
use df_db::memories::{
    self, ChangeAction, MemoryChange, MemoryRow, MemoryWriteError, NewMemory, ProvenanceKind,
};
use maud::{Markup, html};
use serde::Deserialize;
use uuid::Uuid;

use super::{Filters, actor_markup, author_markup, load, parse_id, path, project_id, project_of};
use crate::WebState;
use crate::auth::CurrentUser;
use crate::components::forms::form_error;
use crate::components::{
    ButtonKind, Confirm, DIALOG_TEXT_CLASS, DialogFrame, DialogStyle, FormErrors, Icon,
    MarkdownField, Preview, action_class, confirm_dialog, dialog_with, icon, markdown_field,
    select_field, short_time, submit_button, text_field,
};
use crate::config_pages::saved_into;
use crate::htmx::Region;
use crate::responses::{internal_error, invalid, not_found};

const CONTENT_HINT: &str = "Plain text, at most 4 KiB. Markdown is highlighted, never rendered.";

/// What the modal posts.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct MemoryForm {
    summary: String,
    content: String,
    scope: String,
    pinned: Option<String>,
}

/// The form of a memory that exists: the row and its history.
struct Existing<'a> {
    row: &'a MemoryRow,
    history: &'a [MemoryChange],
}

/// `GET /projects/{key}/memory/new`.
pub(super) async fn new_modal(
    State(state): State<WebState>,
    headers: HeaderMap,
    Path(key): Path<String>,
) -> Response {
    if !crate::htmx::is_htmx(&headers) {
        return Redirect::to(&format!("/projects/{key}?tab=memory")).into_response();
    }
    let personas = match df_db::catalog::list_personas(&state.pool).await {
        Ok(personas) => personas,
        Err(e) => return internal_error(&e),
    };
    dialog_with(
        "modal",
        "New memory",
        DialogStyle::Wider,
        body(
            &key,
            None,
            &MemoryForm::default(),
            &FormErrors::default(),
            &personas,
        ),
    )
    .into_response()
}

/// `GET /projects/{key}/memory/{id}`.
pub(super) async fn edit_modal(
    State(state): State<WebState>,
    headers: HeaderMap,
    Path((key, id)): Path<(String, String)>,
) -> Response {
    if !crate::htmx::is_htmx(&headers) {
        return Redirect::to(&format!("/projects/{key}?tab=memory")).into_response();
    }
    let Some(id) = parse_id(&id) else {
        return not_found("The memory");
    };
    let (row, history) = match tokio::try_join!(
        memories::get(&state.pool, id),
        memories::history(&state.pool, id)
    ) {
        Ok((Some(row), history)) if row.project_key == key => (row, history),
        Ok(_) => return not_found("The memory"),
        Err(e) => return internal_error(&e),
    };
    let values = MemoryForm {
        summary: row.summary.clone(),
        content: row.content.clone(),
        scope: String::new(),
        pinned: row.pinned.then(|| "on".to_owned()),
    };
    dialog_with(
        "modal",
        &format!("Edit memory {id}"),
        DialogStyle::Wider,
        body(
            &key,
            Some(&Existing {
                row: &row,
                history: &history,
            }),
            &values,
            &FormErrors::default(),
            &[],
        ),
    )
    .into_response()
}

/// `POST /projects/{key}/memory`: a new memory of a board member.
pub(super) async fn create(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    Path(key): Path<String>,
    Form(form): Form<MemoryForm>,
) -> Response {
    let project = match project_of(&state, &key).await {
        Ok(project) => project,
        Err(response) => return *response,
    };
    let personas = match df_db::catalog::list_personas(&state.pool).await {
        Ok(personas) => personas,
        Err(e) => return internal_error(&e),
    };
    let mut errors = FormErrors::default();
    let text = parse_text(&form, &mut errors);
    let persona = parse_scope(&form.scope, &personas)
        .map_err(|problem| errors.add("scope", problem))
        .ok();
    let (Some(text), Some(persona)) = (text, persona) else {
        return invalid(form_markup(&key, None, &form, &errors, &personas));
    };
    let principal = user.principal();
    let actor = Actor {
        principal: &principal,
        roles: &user.roles,
    };
    let new = NewMemory {
        project: project_id(&project),
        persona,
        text: &text,
        pinned: form.pinned.is_some(),
    };
    match memories::create(&state.pool, actor, &new).await {
        Ok(_) => saved_panel(&state, &project).await,
        Err(error) => write_failed(&key, None, &form, &personas, error),
    }
}

/// `POST /projects/{key}/memory/{id}`: the save of the edit modal.
pub(super) async fn save(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    Path((key, id)): Path<(String, String)>,
    Form(form): Form<MemoryForm>,
) -> Response {
    let project = match project_of(&state, &key).await {
        Ok(project) => project,
        Err(response) => return *response,
    };
    let Some(id) = parse_id(&id) else {
        return not_found("The memory");
    };
    let (row, history) = match tokio::try_join!(
        memories::get(&state.pool, id),
        memories::history(&state.pool, id)
    ) {
        Ok((Some(row), history)) if row.project_id == project_id(&project) => (row, history),
        Ok(_) => return not_found("The memory"),
        Err(e) => return internal_error(&e),
    };
    let existing = Existing {
        row: &row,
        history: &history,
    };
    let mut errors = FormErrors::default();
    let Some(text) = parse_text(&form, &mut errors) else {
        return invalid(form_markup(&key, Some(&existing), &form, &errors, &[]));
    };
    let principal = user.principal();
    let actor = Actor {
        principal: &principal,
        roles: &user.roles,
    };
    match memories::edit(&state.pool, actor, id, &text, form.pinned.is_some()).await {
        Ok(_) => saved_panel(&state, &project).await,
        Err(error) => write_failed(&key, Some(&existing), &form, &[], error),
    }
}

/// `POST /projects/{key}/memory/{id}/delete`.
pub(super) async fn delete(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    Path((key, id)): Path<(String, String)>,
) -> Response {
    let project = match project_of(&state, &key).await {
        Ok(project) => project,
        Err(response) => return *response,
    };
    let Some(id) = parse_id(&id) else {
        return not_found("The memory");
    };
    match memories::get(&state.pool, id).await {
        Ok(Some(row)) if row.project_id == project_id(&project) => {}
        Ok(_) => return not_found("The memory"),
        Err(e) => return internal_error(&e),
    }
    let principal = user.principal();
    let actor = Actor {
        principal: &principal,
        roles: &user.roles,
    };
    match memories::delete(&state.pool, actor, id, None).await {
        Ok(()) | Err(MemoryWriteError::NotFound(_)) => saved_panel(&state, &project).await,
        Err(MemoryWriteError::Db(e)) => internal_error(&e),
        Err(other) => internal_error(&other),
    }
}

/// The panel after a change: it replaces the old one and the modal closes.
async fn saved_panel(state: &WebState, project: &ProjectRecord) -> Response {
    match load(state, project, &Filters::default(), None, None).await {
        Ok(panel) => saved_into(Region::MemoryPanel.selector(), panel),
        Err(e) => internal_error(&e),
    }
}

/// The form again with the reason a write was refused.
fn write_failed(
    key: &str,
    existing: Option<&Existing<'_>>,
    form: &MemoryForm,
    personas: &[PersonaRecord],
    error: MemoryWriteError,
) -> Response {
    let mut errors = FormErrors::default();
    match error {
        MemoryWriteError::Db(e) => return internal_error(&e),
        MemoryWriteError::NotFound(_) => return not_found("The memory"),
        other => errors.add("", other.to_string()),
    }
    invalid(form_markup(key, existing, form, &errors, personas))
}

/// Checks summary and content like an agent's write; the errors go to their fields.
fn parse_text(form: &MemoryForm, errors: &mut FormErrors) -> Option<MemoryText> {
    // Browsers send line breaks of a textarea as CRLF.
    let content = form.content.replace("\r\n", "\n").replace('\r', "\n");
    match MemoryText::parse(form.summary.trim(), &content) {
        Ok(text) => Some(text),
        Err(error) => {
            add_error(errors, &error);
            None
        }
    }
}

/// The error as a sentence at its field: the message of a [`MemoryError`] starts in lower case.
fn add_error(errors: &mut FormErrors, error: &MemoryError) {
    let message = error.to_string();
    let mut letters = message.chars();
    let sentence: String = letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    });
    errors.add(error.field().map_or("", |field| field.as_str()), sentence);
}

/// The persona of a persona scope, `None` for the project scope; a scope that names no persona is
/// an error.
fn parse_scope(scope: &str, personas: &[PersonaRecord]) -> Result<Option<PersonaId>, &'static str> {
    if scope.is_empty() || scope == "project" {
        return Ok(None);
    }
    Uuid::parse_str(scope)
        .ok()
        .filter(|id| personas.iter().any(|p| p.id == *id))
        .map(|id| Some(PersonaId::from_uuid(id)))
        .ok_or("Choose a scope from the list.")
}

fn form_markup(
    key: &str,
    existing: Option<&Existing<'_>>,
    values: &MemoryForm,
    errors: &FormErrors,
    personas: &[PersonaRecord],
) -> Markup {
    let action = existing.map_or_else(
        || path(key),
        |existing| format!("{}/{}", path(key), existing.row.id),
    );
    let scopes: Vec<(String, String)> =
        std::iter::once(("project".to_owned(), "Project".to_owned()))
            .chain(personas.iter().map(|persona| {
                (
                    persona.id.to_string(),
                    format!("Persona: {}", clean_display_name(&persona.display_name)),
                )
            }))
            .collect();
    html! {
        form id=(Region::Form.id()) hx-post=(action) hx-target=(Region::Form.selector()) hx-swap="outerHTML" class="min-w-0 space-y-4 p-4 md:p-6" {
            (form_error(errors))
            (text_field("Summary", "summary", &values.summary, errors, Some("One line, at most 200 characters.")))
            @if let Some(existing) = existing {
                div class="grid grid-cols-1 gap-4 md:grid-cols-2" {
                    (static_value("Scope", &scope_text(existing.row)))
                    (static_value_markup("Last change", html! {
                        (author_markup(existing.row)) " · " (short_time(existing.row.updated_at))
                    }))
                }
            } @else {
                (select_field("Scope", "scope", &scopes, &values.scope, None, errors))
            }
            (markdown_field(&MarkdownField {
                label: "Content",
                name: "content",
                submit_name: None,
                value: &values.content,
                hint: Some(CONTENT_HINT),
                rows: 8,
                preview: Preview::SourceOnly,
                label_hidden: false,
            }, errors))
            label class="flex min-h-11 cursor-pointer items-start gap-3 lg:min-h-10" {
                input type="checkbox" name="pinned" value="on" checked[values.pinned.is_some()] class="mt-1 size-4 accent-accent-strong";
                span {
                    span class="block text-sm font-medium" { "Pinned" }
                    span class="block text-xs text-faint" { "Shown in full at the start of every run. Agents cannot change a pinned memory." }
                }
            }
            div class="flex flex-wrap items-center justify-end gap-2 border-t border-border pt-3" {
                @if existing.is_some() {
                    button type="button" "x-on:click"="$refs.deleteDialog.showModal()" class={(action_class(ButtonKind::Danger)) " mr-auto"} {
                        (icon(Icon::Trash)) "Delete"
                    }
                }
                button type="button" "x-on:click"="$el.closest('dialog').close()" class=(action_class(ButtonKind::Secondary)) { "Cancel" }
                (submit_button(ButtonKind::Primary, if existing.is_some() { "Save" } else { "Create" }))
            }
        }
    }
}

fn scope_text(row: &MemoryRow) -> String {
    row.persona_name.as_deref().map_or_else(
        || "Project".to_owned(),
        |name| format!("Persona: {}", clean_display_name(name)),
    )
}

fn static_value(label: &str, value: &str) -> Markup {
    static_value_markup(label, html! { (value) })
}

fn static_value_markup(label: &str, value: Markup) -> Markup {
    html! {
        div class="space-y-1" {
            p class="text-sm font-medium text-muted" { (label) }
            p class="min-h-10 rounded-lg bg-sunk px-3 py-2 text-sm text-text" { (value) }
        }
    }
}

/// The body of the dialog: the form, the history of an existing memory and its delete
/// confirmation.
fn body(
    key: &str,
    existing: Option<&Existing<'_>>,
    values: &MemoryForm,
    errors: &FormErrors,
    personas: &[PersonaRecord],
) -> Markup {
    html! {
        div class={"grid grid-cols-1 " @if existing.is_some() { "md:grid-cols-[minmax(0,1fr)_320px]" }} {
            (form_markup(key, existing, values, errors, personas))
            @if let Some(existing) = existing { (history_column(existing.history)) }
        }
        @if let Some(existing) = existing { (delete_dialog(key, existing.row)) }
    }
}

/// The history of the memory, newest first, read-only.
fn history_column(history: &[MemoryChange]) -> Markup {
    html! {
        aside aria-labelledby="memory-history-title" class="space-y-3 border-t border-border bg-sunk p-4 md:rounded-br-2xl md:border-l md:border-t-0 md:p-5" {
            h3 id="memory-history-title" class="text-sm font-semibold" { "History" }
            ol class="space-y-3" {
                @for change in history { (history_entry(change)) }
            }
        }
    }
}

fn action_text(change: &MemoryChange) -> &'static str {
    match (change.action, change.actor.kind) {
        (ChangeAction::Create, _) => "Created",
        (ChangeAction::Update, ProvenanceKind::Agent) => "Replaced",
        (ChangeAction::Update, ProvenanceKind::Human) => "Edited",
        (ChangeAction::Delete, _) => "Deleted",
        (ChangeAction::Pin, _) => "Pinned",
        (ChangeAction::Unpin, _) => "Unpinned",
    }
}

fn history_entry(change: &MemoryChange) -> Markup {
    html! {
        li class="space-y-1 text-meta text-muted" {
            p {
                span class="font-medium text-text" { (action_text(change)) }
                " by " (actor_markup(&change.actor))
                " · " (short_time(change.at))
            }
            @if matches!(change.action, ChangeAction::Update | ChangeAction::Delete) {
                @if let Some(before) = &change.before {
                    p class="font-medium" { "Before:" }
                    p class="break-words" { (before.summary) }
                    pre class="max-h-40 overflow-auto whitespace-pre-wrap break-words rounded-md bg-panel p-2 font-mono text-xs text-text" { (before.content) }
                }
            }
            @if let Some(reason) = &change.reason { p { "Reason: " (reason) } }
        }
    }
}

/// "Delete memory <id>?": nothing is deleted until "Delete" is confirmed.
fn delete_dialog(key: &str, row: &MemoryRow) -> Markup {
    let url = format!("{}/{}/delete", path(key), row.id);
    confirm_dialog(&Confirm {
        frame: DialogFrame {
            x_ref: "deleteDialog",
            title_id: "memory-delete-title",
            title: html! { "Delete memory " (row.id) "?" },
            open_on_load: false,
        },
        body: html! {
            p class=(DIALOG_TEXT_CLASS) { "The memory is removed for all later runs. Its history stays." }
        },
        keep_label: "Keep memory",
        confirm: html! {
            button type="button" hx-post=(url) hx-target=(Region::MemoryPanel.selector()) hx-swap="outerHTML"
                class=(action_class(ButtonKind::Danger)) { "Delete" }
        },
    })
}
