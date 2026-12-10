//! The skill page, `/skills/{name}` (`skills`, "Skill page"): a back link, the name as heading, the
//! tabs General, Content, Files and Versions, "Delete" and one "Save", which stores all tabs as one
//! new version. A built-in skill opens the same page read-only.
//!
//! Like the persona page, a save swaps only the form and, out of band, the heading and the status
//! line of the header.

use std::collections::HashMap;

use axum::Extension;
use axum::extract::{Form, Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use df_core::skill::{
    BuiltinSkill, DARK_FACTORY_VERSION, DESCRIPTION_MAX_CHARS, MAX_SKILL_BYTES, Skill, SkillError,
    SkillFile, builtin_skill,
};
use df_db::catalog::Actor;
use df_db::skills::{
    SkillRecord, SkillUsers, SkillVersion, delete_skill, get_skill_by_name, list_versions,
    save_skill, skill_users,
};
use jiff::Timestamp;
use maud::{Markup, html};
use serde::Deserialize;

use super::skill_files::{files_tab, parse_files, path_field, size_label};
use super::{HIDE_SAVE, SettingsBack, Tab, saved_response, tabbed_page_form};
use crate::WebState;
use crate::auth::CurrentUser;
use crate::components::forms::{INPUT_CLASS, field, form_group};
use crate::components::{
    ButtonKind, Confirm, DialogFrame, FormErrors, Icon, MarkdownField, Preview, TabItem, TabsStyle,
    action_class, confirm_dialog, icon, markdown_field, tabs,
};
use crate::layout::{Nav, Shell, layout};
use crate::minion_pages::Suggest;
use crate::responses::{htmx_redirect, internal_error, invalid, not_found};

/// The tabs of the page, named in the URL (`?tab=files`) and posted as `tab`. An unknown name is
/// General.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(from = "String")]
pub(super) enum SkillTab {
    #[default]
    General,
    Content,
    Files,
    Versions,
}

impl From<String> for SkillTab {
    fn from(id: String) -> Self {
        Self::ALL
            .into_iter()
            .find(|tab| tab.id() == id)
            .unwrap_or_default()
    }
}

impl SkillTab {
    const ALL: [Self; 4] = [Self::General, Self::Content, Self::Files, Self::Versions];

    fn id(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Content => "content",
            Self::Files => "files",
            Self::Versions => "versions",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Content => "Content",
            Self::Files => "Files",
            Self::Versions => "Versions",
        }
    }

    /// The tab that holds the form field `field`.
    fn of_field(field: &str) -> Self {
        match field {
            "body" => Self::Content,
            _ if field.starts_with("file") => Self::Files,
            _ => Self::General,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct PageQuery {
    tab: SkillTab,
}

/// What the form holds: the description, the body and the supporting files.
#[derive(Debug, Clone, Default)]
struct Values {
    description: String,
    body: String,
    files: Vec<SkillFile>,
}

impl Values {
    fn of(skill: &Skill) -> Self {
        Self {
            description: skill.description.clone(),
            body: skill.body.clone(),
            files: skill.files.clone(),
        }
    }

    /// The skill `name` with the typed values.
    fn skill_named(&self, name: &str) -> Skill {
        Skill {
            name: name.to_string(),
            description: self.description.clone(),
            body: self.body.clone(),
            files: self.files.clone(),
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct SkillForm {
    description: String,
    body: String,
    /// The tab the page showed when it was saved; it stays open afterwards.
    tab: SkillTab,
    /// `file_path_<n>`, `file_content_<n>` and `file_executable_<n>`.
    #[serde(flatten)]
    files: HashMap<String, String>,
}

impl SkillForm {
    fn values(&self) -> Values {
        Values {
            description: self.description.replace("\r\n", "\n").trim().to_string(),
            body: self.body.replace("\r\n", "\n"),
            files: parse_files(&self.files),
        }
    }
}

/// A skill of the page: an instance skill with its version data or a built-in one.
enum Shown {
    Instance(Box<SkillRecord>),
    Builtin(&'static BuiltinSkill),
}

async fn load(state: &WebState, name: &str) -> Result<Shown, Box<Response>> {
    if let Some(builtin) = builtin_skill(name) {
        return Ok(Shown::Builtin(builtin));
    }
    match get_skill_by_name(&state.pool, name).await {
        Ok(Some(record)) => Ok(Shown::Instance(Box::new(record))),
        Ok(None) => Err(Box::new(not_found("The skill"))),
        Err(e) => Err(Box::new(internal_error(&e))),
    }
}

/// `GET /skills/{name}?tab=`: the page. An unknown `tab` opens General.
pub(super) async fn page(
    State(state): State<WebState>,
    shell: Shell,
    Path(name): Path<String>,
    Query(query): Query<PageQuery>,
) -> Response {
    let shown = match load(&state, &name).await {
        Ok(shown) => shown,
        Err(response) => return *response,
    };
    let body = match &shown {
        Shown::Builtin(builtin) => builtin_page(builtin, query.tab),
        Shown::Instance(record) => {
            let form = match instance_form(
                &state,
                record,
                &Values::of(&record.skill),
                &FormErrors::default(),
                query.tab,
            )
            .await
            {
                Ok(form) => form,
                Err(response) => return *response,
            };
            let users = match skill_users(&state.pool, record.id).await {
                Ok(users) => users,
                Err(e) => return internal_error(&e),
            };
            frame(&heading(record), &record.skill.name, &users, form)
        }
    };
    layout(&name, Nav::SkillSettings, &shell, body).into_response()
}

/// `POST /skills/{name}`: stores the form as the next version.
pub(super) async fn save(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    Path(name): Path<String>,
    Form(form): Form<SkillForm>,
) -> Response {
    let record = match load(&state, &name).await {
        Ok(Shown::Instance(record)) => record,
        Ok(Shown::Builtin(_)) => return built_in_refused(),
        Err(response) => return *response,
    };
    let values = form.values();
    let skill = values.skill_named(&record.skill.name);
    let mut errors = FormErrors::default();
    if let Err(error) = skill.validate_instance() {
        errors.add(error_key(&error, &values.files), error.to_string());
    } else {
        let principal = user.principal();
        let actor = Actor {
            principal: &principal,
            roles: &user.roles,
        };
        match save_skill(&state.pool, actor, record.id, &skill).await {
            Ok(saved) => return saved_page(&state, &saved, form.tab).await,
            Err(e) => return internal_error(&e),
        }
    }
    match instance_form(&state, &record, &values, &errors, form.tab).await {
        Ok(form) => invalid(form),
        Err(response) => *response,
    }
}

/// `POST /skills/{name}/delete`: deletes the skill and goes back to the list.
pub(super) async fn delete(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    Path(name): Path<String>,
) -> Response {
    let record = match load(&state, &name).await {
        Ok(Shown::Instance(record)) => record,
        Ok(Shown::Builtin(_)) => return built_in_refused(),
        Err(response) => return *response,
    };
    let principal = user.principal();
    let actor = Actor {
        principal: &principal,
        roles: &user.roles,
    };
    match delete_skill(&state.pool, actor, record.id).await {
        Ok(()) | Err(df_db::DbError::NotFound(_)) => htmx_redirect("/skills"),
        Err(e) => internal_error(&e),
    }
}

fn built_in_refused() -> Response {
    crate::auth::error_page(
        StatusCode::FORBIDDEN,
        "Read-only",
        "Built-in skills ship with Dark Factory and cannot be changed.",
    )
}

/// The field of the form a [`SkillError`] belongs to.
fn error_key(error: &SkillError, files: &[SkillFile]) -> String {
    match error {
        SkillError::FilePath(path) => files
            .iter()
            .position(|file| &file.path == path)
            .map_or_else(|| "files".to_string(), path_field),
        SkillError::FileConflict { second, .. } => files
            .iter()
            .rposition(|file| &file.path == second)
            .map_or_else(|| "files".to_string(), path_field),
        other => super::skills::error_field(other).to_string(),
    }
}

async fn saved_page(state: &WebState, saved: &SkillRecord, tab: SkillTab) -> Response {
    let form = match instance_form(
        state,
        saved,
        &Values::of(&saved.skill),
        &FormErrors::default(),
        tab,
    )
    .await
    {
        Ok(form) => form,
        Err(response) => return *response,
    };
    saved_response(form, "skill-heading", heading(saved), "Skill saved")
}

/// The editable form, opened on the tab of its first error, else on `requested`.
async fn instance_form(
    state: &WebState,
    record: &SkillRecord,
    values: &Values,
    errors: &FormErrors,
    requested: SkillTab,
) -> Result<Markup, Box<Response>> {
    let versions = list_versions(&state.pool, record.id)
        .await
        .map_err(|e| Box::new(internal_error(&e)))?;
    let minion_on = crate::minion_pages::is_on(state).await;
    let open = errors.fields().next().map_or(requested, SkillTab::of_field);
    let selected = errors
        .fields()
        .find_map(|field| field.strip_prefix("file_path_")?.parse().ok())
        .or_else(|| (!values.files.is_empty()).then_some(0));
    let suggest = Suggest {
        url: "/minion/skill-description-suggestion",
        field: "description",
        send: &["body"],
        error: crate::minion_pages::DESCRIPTION_ERROR,
        reason: if minion_on {
            ""
        } else {
            crate::minion_pages::OFF_TOOLTIP
        },
        empty_field: "body",
        empty_reason: crate::minion_pages::NO_SKILL_CONTENT_TOOLTIP,
        extra: &[],
    };
    let skill = values.skill_named(&record.skill.name);
    let tabs = [
        Tab {
            id: SkillTab::General.id(),
            label: SkillTab::General.label(),
            saves: true,
            panel: general_panel(&skill, errors, Some(&suggest)),
        },
        Tab {
            id: SkillTab::Content.id(),
            label: SkillTab::Content.label(),
            saves: true,
            panel: markdown_field(
                &MarkdownField {
                    label: "Content",
                    name: "body",
                    submit_name: None,
                    value: &values.body,
                    hint: None,
                    rows: 20,
                    preview: Preview::Split,
                    label_hidden: true,
                },
                errors,
            ),
        },
        Tab {
            id: SkillTab::Files.id(),
            label: SkillTab::Files.label(),
            saves: true,
            panel: html! {
                @if let Some(error) = errors.get("files") {
                    p class="text-sm text-failed" role="alert" { (error) }
                }
                (files_tab(&values.files, errors, selected, false))
            },
        },
        Tab {
            id: SkillTab::Versions.id(),
            label: SkillTab::Versions.label(),
            saves: false,
            panel: versions_panel(&versions),
        },
    ];
    Ok(tabbed_page_form(
        &format!("/skills/{}", record.skill.name),
        errors,
        &tabs,
        open.id(),
        phone_footer(),
    ))
}

/// Below 768 px "Delete" and "Save" end the form side by side at half width each.
fn phone_footer() -> Markup {
    html! {
        div class="grid grid-cols-2 gap-2 pt-2 pb-5 md:hidden" {
            (delete_button("w-full"))
            button type="submit" class={(action_class(ButtonKind::Primary)) " w-full " (HIDE_SAVE)} {
                (icon(Icon::Save)) "Save"
            }
        }
    }
}

/// The tab General: the name (fixed), the description and the size.
fn general_panel(skill: &Skill, errors: &FormErrors, suggest: Option<&Suggest<'_>>) -> Markup {
    let count = skill.description.chars().count();
    html! {
        div class="space-y-6" {
            (form_group("Skill", html! {
                (name_field(&skill.name, "The name cannot change: agents and other skills refer to it."))
                (field("Description", "description", errors,
                    Some("What the skill is for and when to load it. The harness shows it to the model."),
                    html! {
                        div x-data={"{ n: " (count) " }"} {
                            div x-data=[suggest.map(Suggest::x_data)] {
                                div class="relative" {
                                    textarea id="description" name="description" rows="4"
                                        class={(INPUT_CLASS) @if suggest.is_some() { " pr-12 md:pr-10 read-only:border-strong read-only:bg-sunk" }}
                                        "x-on:input"="n = $event.target.value.length"
                                        aria-invalid=[errors.get("description").map(|_| "true")] { (skill.description) }
                                    @if let Some(suggest) = suggest {
                                        (suggest.button("Generate description from the skill content", "absolute bottom-1 right-1"))
                                    }
                                }
                                div class="mt-1 flex items-start justify-between gap-3" {
                                    @if suggest.is_some() { (Suggest::error_text()) }
                                    p class="ml-auto text-xs text-faint" { span x-text="n" { (count) } " / " (DESCRIPTION_MAX_CHARS) }
                                }
                            }
                        }
                    }))
            }))
            (form_group("Size", size_group(skill, errors)))
        }
    }
}

fn size_group(skill: &Skill, errors: &FormErrors) -> Markup {
    let size = skill.encoded_size("");
    html! {
        p class="text-sm" {
            (size_label(size)) " of " (MAX_SKILL_BYTES / 1024) " KiB: SKILL.md and "
            (skill.files.len()) " supporting " @if skill.files.len() == 1 { "file" } @else { "files" } "."
        }
        @if let Some(error) = errors.get("size") { p class="text-sm text-failed" role="alert" { (error) } }
    }
}

fn versions_panel(versions: &[SkillVersion]) -> Markup {
    html! {
        ul class="divide-y divide-border" {
            @for (index, version) in versions.iter().enumerate() {
                li class="flex flex-wrap items-baseline gap-x-3 gap-y-1 py-3" {
                    span class="text-sm font-medium" { "Version " (version.version) }
                    @if index == 0 { span class=(super::skills::BUILTIN_CHIP) { "Current" } }
                    span class="text-meta text-muted" { (version.created_by) " · " (date_time(version.created_at)) }
                }
            }
        }
    }
}

fn date_time(time: Timestamp) -> String {
    time.strftime("%Y-%m-%d, %H:%M").to_string()
}

/// Name and the "Version <n> · saved by <author>, <date>" line.
fn heading(record: &SkillRecord) -> Markup {
    html! {
        div id="skill-heading" class="min-w-0" {
            h1 class="min-w-0 truncate text-2xl font-semibold" { (record.skill.name) }
            p class="text-sm text-muted" {
                "Version " (record.version) " · saved by " (record.created_by) ", "
                (record.created_at.strftime("%Y-%m-%d"))
            }
        }
    }
}

/// The back link to the list.
fn back_link() -> Markup {
    let back = SettingsBack {
        href: "/skills",
        label: "Skills",
    };
    html! {
        a href=(back.href) class="mb-3 inline-flex min-h-11 items-center gap-1 text-sm text-muted hover:text-text lg:min-h-9" {
            (icon(Icon::ChevronLeft)) (back.label)
        }
    }
}

/// The fixed name of a skill with its `hint`.
fn name_field(name: &str, hint: &str) -> Markup {
    field(
        "Name",
        "name",
        &FormErrors::default(),
        Some(hint),
        html! { p id="name" class="min-h-10 py-2 font-mono text-base" { (name) } },
    )
}

/// The frame of the page: back link, heading, "Delete" and "Save", the form and the delete dialog.
fn frame(heading: &Markup, name: &str, users: &SkillUsers, form: Markup) -> Markup {
    html! {
        div id="skill-settings" class="group/page max-w-7xl" x-data {
            (back_link())
            div class="mb-5 flex flex-wrap items-center justify-between gap-x-4 gap-y-2" {
                (heading)
                div class="flex items-center gap-3" {
                    div id="save-status" role="status" aria-live="polite" class="text-sm" {}
                    span class="hidden gap-2 md:flex" {
                        (delete_button(""))
                        button type="submit" form="form" class={(action_class(ButtonKind::Primary)) " " (HIDE_SAVE)} {
                            (icon(Icon::Save)) "Save"
                        }
                    }
                }
            }
            (form)
            (delete_dialog(name, users))
        }
    }
}

fn delete_button(extra_class: &str) -> Markup {
    html! {
        button type="button" "x-on:click"="$refs.deleteDialog.showModal()" class={(action_class(ButtonKind::Danger)) " " (extra_class)} {
            (icon(Icon::Trash)) "Delete"
        }
    }
}

/// "a", "a and b" or "a, b and c".
fn and_list(items: &[String]) -> String {
    match items.split_last() {
        None => String::new(),
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
    }
}

fn users_sentence(users: &SkillUsers) -> String {
    let mut parts = Vec::new();
    if !users.personas.is_empty() {
        let noun = if users.personas.len() == 1 {
            "Persona"
        } else {
            "Personas"
        };
        parts.push(format!("{noun} {}", and_list(&users.personas)));
    }
    if !users.projects.is_empty() {
        let noun = if users.projects.len() == 1 {
            "project"
        } else {
            "projects"
        };
        parts.push(format!("{noun} {}", and_list(&users.projects)));
    }
    if parts.is_empty() {
        "No persona or project uses this skill. Deleting it deletes its versions.".to_string()
    } else {
        format!(
            "{} use this skill. Deleting it removes it from them and deletes its versions.",
            parts.join(" and ")
        )
    }
}

fn delete_dialog(name: &str, users: &SkillUsers) -> Markup {
    confirm_dialog(&Confirm {
        frame: DialogFrame {
            x_ref: "deleteDialog",
            title_id: "delete-skill-title",
            title: html! { "Delete " (name) "?" },
            open_on_load: false,
        },
        body: html! {
            p class=(crate::components::DIALOG_TEXT_CLASS) { (users_sentence(users)) }
            p class=(crate::components::DIALOG_TEXT_CLASS) { "Runs that already got it keep it until they end." }
        },
        keep_label: "Keep skill",
        confirm: html! {
            button type="button" hx-post={"/skills/" (name) "/delete"} class=(action_class(ButtonKind::Danger)) {
                (icon(Icon::Trash)) "Delete"
            }
        },
    })
}

/// The page of a built-in skill: the same tabs, read-only, without Save, Delete, the generate
/// button and the Versions tab.
fn builtin_page(builtin: &BuiltinSkill, requested: SkillTab) -> Markup {
    let skill = &builtin.skill;
    let open = if requested == SkillTab::Versions {
        SkillTab::General
    } else {
        requested
    };
    let shown = [SkillTab::General, SkillTab::Content, SkillTab::Files];
    let panel_ids: Vec<String> = shown
        .iter()
        .map(|tab| format!("panel-{}", tab.id()))
        .collect();
    let items: Vec<TabItem<'_>> = shown
        .iter()
        .zip(&panel_ids)
        .map(|(tab, panel_id)| TabItem {
            id: tab.id(),
            panel_id,
            label: tab.label(),
            count: None,
            no_save: true,
        })
        .collect();
    let panels = [
        html! {
            div class="space-y-6" {
                (form_group("Skill", html! {
                    (name_field(&skill.name, "Built-in skills ship with Dark Factory and cannot be changed. Every run gets this one."))
                    (field("Description", "description", &FormErrors::default(), None,
                        html! { p id="description" class="rounded-lg bg-sunk px-3 py-2 text-sm" { (skill.description) } }))
                }))
            }
        },
        html! { div class="rounded-lg border border-border bg-panel px-4 py-3.5 text-sm" { (crate::markdown_preview::fragment(&skill.body)) } },
        files_tab(&skill.files, &FormErrors::default(), None, true),
    ];
    html! {
        div id="skill-settings" class="group/page max-w-7xl" {
            (back_link())
            div class="mb-5" {
                div id="skill-heading" class="min-w-0" {
                    h1 class="min-w-0 truncate text-2xl font-semibold" { (skill.name) }
                    p class="text-sm text-muted" { "Built in · Dark Factory " (DARK_FACTORY_VERSION) }
                }
            }
            div class="md:rounded-xl md:border md:border-border md:bg-panel"
                x-data={"tabs(" (serde_json::Value::from(open.id())) ", true)"} {
                (tabs("Sections", TabsStyle::Underline, &items, open.id()))
                div class="min-w-0 space-y-4 py-5 md:px-6" {
                    @for (tab, panel) in shown.iter().zip(panels) {
                        div role="tabpanel" id={"panel-" (tab.id())} aria-labelledby={"tab-" (tab.id())} class="space-y-6"
                            "x-show"={"tab === '" (tab.id()) "'"} x-cloak[*tab != open] { (panel) }
                    }
                }
            }
        }
    }
}
