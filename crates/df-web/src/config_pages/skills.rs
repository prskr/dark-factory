//! The skills page `/skills` (`skills`, "Skills page"): built-in and instance skills in two-line
//! rows, the "New skill" modal and the routes of the skill page ([`super::skill_page`]).

use axum::extract::{Form, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Extension, Router};
use df_core::skill::{Skill, SkillError, builtin_skills};
use df_db::DbError;
use df_db::catalog::Actor;
use df_db::skills::{SkillRecord, create_skill, list_skills};
use maud::{Markup, html};
use serde::Deserialize;

use super::{create_button, form_footer, full_row, list_header, list_page, modal, skill_page};
use crate::WebState;
use crate::auth::CurrentUser;
use crate::components::forms::{INPUT_CLASS, field};
use crate::components::{FormErrors, empty_panel, text_field};
use crate::htmx::Region;
use crate::layout::{Nav, Shell};
use crate::responses::{htmx_redirect, internal_error, invalid};

/// The "Built-in" chip after the name of a built-in skill.
pub(super) const BUILTIN_CHIP: &str =
    "rounded-md border border-border bg-sunk px-1.5 py-0.5 text-xs font-medium text-muted";

pub(super) fn routes() -> Router<WebState> {
    Router::new()
        .route("/skills", get(skills_list).post(skill_create))
        .route("/skills/new", get(skill_new))
        .route(
            "/skills/{name}",
            get(skill_page::page).post(skill_page::save),
        )
        .route("/skills/{name}/delete", post(skill_page::delete))
}

/// The field of a skill form a [`SkillError`] belongs to.
pub(super) fn error_field(error: &SkillError) -> &'static str {
    match error {
        SkillError::Name | SkillError::ReservedName => "name",
        SkillError::DescriptionEmpty
        | SkillError::DescriptionMultiline
        | SkillError::DescriptionTooLong => "description",
        SkillError::FilePath(_) | SkillError::FileConflict { .. } | SkillError::TooManyFiles => {
            "files"
        }
        SkillError::TooLarge => "size",
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct NewSkillForm {
    name: String,
    description: String,
}

async fn skills_list(State(state): State<WebState>, shell: Shell) -> Response {
    match list_skills(&state.pool).await {
        Ok(skills) => list_page("Skills", Nav::Skills, &shell, skills_region(&skills)),
        Err(e) => internal_error(&e),
    }
}

async fn skill_new(headers: HeaderMap) -> Response {
    if !crate::htmx::is_htmx(&headers) {
        return Redirect::to("/skills").into_response();
    }
    modal(
        "New skill",
        create_form(&NewSkillForm::default(), &FormErrors::default()),
    )
}

async fn skill_create(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    Form(form): Form<NewSkillForm>,
) -> Response {
    let skill = Skill {
        name: form.name.trim().to_string(),
        description: form.description.trim().to_string(),
        body: String::new(),
        files: Vec::new(),
    };
    let mut errors = FormErrors::default();
    if let Err(error) = skill.validate_instance() {
        errors.add(error_field(&error), error.to_string());
    } else {
        let principal = user.principal();
        let actor = Actor {
            principal: &principal,
            roles: &user.roles,
        };
        match create_skill(&state.pool, actor, &skill).await {
            Ok(record) => return htmx_redirect(&format!("/skills/{}", record.skill.name)),
            Err(DbError::Conflict(_)) => errors.add(
                "name",
                format!("A skill named `{}` already exists.", skill.name),
            ),
            Err(e) => return internal_error(&e),
        }
    }
    invalid(create_form(&form, &errors))
}

/// The "New skill" modal: name and description, both required (the harness shows only these two
/// to the model).
fn create_form(values: &NewSkillForm, errors: &FormErrors) -> Markup {
    html! {
        form id=(Region::Form.id()) hx-post="/skills" hx-target=(Region::Form.selector()) hx-swap="outerHTML" class="space-y-4" {
            (text_field("Name", "name", &values.name, errors, Some("Lowercase letters, digits and hyphens. It cannot change later.")))
            (field("Description", "description", errors, Some("What the skill is for and when to load it."), html! {
                textarea id="description" name="description" rows="3" class=(INPUT_CLASS)
                    aria-invalid=[errors.get("description").map(|_| "true")] { (values.description) }
            }))
            (full_row(form_footer("Create")))
        }
    }
}

/// The skills as rows: the built-ins first, then the instance skills by name.
fn skills_region(skills: &[SkillRecord]) -> Markup {
    html! {
        div id=(Region::ConfigList.id()) {
            (list_header("Skills", skills.len() + builtin_skills().len(), create_button("/skills/new", "New skill"), None))
            ul class="divide-y divide-border rounded-xl border border-border bg-panel" {
                @for builtin in builtin_skills() {
                    (row(&builtin.skill.name, &builtin.skill.description, true))
                }
                @for record in skills {
                    (row(&record.skill.name, &record.skill.description, false))
                }
            }
            @if skills.is_empty() {
                (empty_panel(
                    "No skills of your own yet.",
                    "Create a skill to give personas and projects their own instructions. Built-in skills reach every run.",
                    html! {},
                ))
            }
        }
    }
}

fn row(name: &str, description: &str, builtin: bool) -> Markup {
    html! {
        li {
            a href={"/skills/" (name)} class="block min-h-11 px-4 py-3 hover:bg-sunk" {
                span class="flex items-center gap-2" {
                    span class="font-medium" { (name) }
                    @if builtin { span class=(BUILTIN_CHIP) { "Built-in" } }
                }
                span class="mt-0.5 block truncate text-sm text-muted" { (description) }
            }
        }
    }
}
