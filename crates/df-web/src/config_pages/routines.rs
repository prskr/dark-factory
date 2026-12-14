//! Routines page (`specs/routines/spec.md`): the list with its project filter, the modal to create
//! and edit a routine, the enabled switch, Run now, delete and the live preview of the next
//! firing. The markup is in [`list`] and [`form`].

mod form;
mod list;

use axum::extract::{Form, Path, Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Extension, Router};
use df_core::schedule::Schedule;
use df_core::{PersonaId, ProjectId, RoutineId};
use df_db::DbError;
use df_db::catalog::Actor;
use df_db::routines::{self, FireResult, Outcome, Routine, RoutineInput};
use jiff::Timestamp;
use maud::html;
use serde::Deserialize;
use uuid::Uuid;

use super::{conflict, modal, saved};
use crate::WebState;
use crate::auth::CurrentUser;
use crate::components::{FormErrors, ToastTone, toast, with_toast};
use crate::layout::{Shell, routines_layout};
use crate::responses::{internal_error, invalid, not_found};

pub(super) fn routes() -> Router<WebState> {
    Router::new()
        .route("/routines", get(page).post(create))
        .route("/routines/new", get(new_form))
        .route("/routines/preview", get(form::preview_fragment))
        .route("/routines/{id}", post(update))
        .route("/routines/{id}/edit", get(edit_form))
        .route("/routines/{id}/enabled", post(set_enabled))
        .route("/routines/{id}/run", post(run_now))
        .route("/routines/{id}/delete", post(delete))
}

/// The routine form as the browser posts it. `filter` is the project key the list is filtered by,
/// so the list that a save answers with stays filtered.
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
pub(super) struct RoutineForm {
    project_id: String,
    persona_id: String,
    name: String,
    prompt: String,
    schedule: String,
    timezone: String,
    enabled: Option<String>,
    filter: String,
}

impl RoutineForm {
    fn of(routine: &Routine, filter: &str) -> Self {
        Self {
            project_id: routine.project_id.to_string(),
            persona_id: routine.input.persona_id.to_string(),
            name: routine.input.name.clone(),
            prompt: routine.input.prompt.clone(),
            schedule: routine.input.schedule.clone(),
            timezone: routine.input.timezone.clone(),
            enabled: routine.input.enabled.then(|| "on".to_owned()),
            filter: filter.to_owned(),
        }
    }

    fn enabled(&self) -> bool {
        self.enabled.is_some()
    }
}

#[derive(Debug, Default, Deserialize)]
struct FilterQuery {
    project: Option<String>,
}

/// What the form's selects offer.
struct Choices {
    projects: Vec<df_db::catalog::ProjectRecord>,
    personas: Vec<df_db::catalog::PersonaRecord>,
}

impl Choices {
    async fn load(state: &WebState) -> Result<Self, Response> {
        let (projects, personas) = tokio::try_join!(
            df_db::catalog::list_projects(&state.pool),
            df_db::catalog::list_personas(&state.pool)
        )
        .map_err(|e| internal_error(&e))?;
        Ok(Self { projects, personas })
    }
}

fn now(state: &WebState) -> Timestamp {
    Timestamp::from_second(state.clock.now_unix()).unwrap_or(Timestamp::UNIX_EPOCH)
}

/// Checks the form like the database layer would, with the messages at the fields. `project` is
/// the project of a routine that is edited (it cannot change); a new routine takes it from the
/// form.
fn validate(
    form: &RoutineForm,
    choices: &Choices,
    project: Option<ProjectId>,
) -> Result<(ProjectId, RoutineInput), FormErrors> {
    let mut errors = FormErrors::default();
    let project = project.or_else(|| {
        let id = Uuid::parse_str(&form.project_id).ok()?;
        let known = choices.projects.iter().any(|p| p.id == id);
        known.then(|| ProjectId::from_uuid(id))
    });
    if project.is_none() {
        errors.add("project_id", "Choose a project.");
    }
    let persona = Uuid::parse_str(&form.persona_id)
        .ok()
        .filter(|id| choices.personas.iter().any(|p| p.id == *id));
    if persona.is_none() {
        errors.add("persona_id", "Choose a persona.");
    }
    let name = form.name.trim();
    if name.is_empty() {
        errors.add("name", "Name is required.");
    }
    let prompt = form.prompt.replace("\r\n", "\n");
    if prompt.trim().is_empty() {
        errors.add("prompt", "Prompt is required.");
    }
    let schedule = form.schedule.trim();
    let timezone = form.timezone.trim();
    if let Err(error) = Schedule::parse(schedule, timezone) {
        errors.add(error.field(), error.to_string());
    }
    let (Some(project), Some(persona)) = (project, persona) else {
        return Err(errors);
    };
    errors.into_result((
        project,
        RoutineInput {
            name: name.to_owned(),
            persona_id: PersonaId::from_uuid(persona),
            prompt,
            schedule: schedule.to_owned(),
            timezone: timezone.to_owned(),
            enabled: form.enabled(),
        },
    ))
}

/// The list region, filtered by the project key `filter` (all projects when empty).
async fn list_region(
    state: &WebState,
    user: &CurrentUser,
    filter: &str,
) -> Result<maud::Markup, Response> {
    let projects = df_db::catalog::list_projects(&state.pool)
        .await
        .map_err(|e| internal_error(&e))?;
    let project = projects.iter().find(|p| p.key == filter).map(|p| p.id);
    // A key that names no project lists nothing.
    let rows = if !filter.is_empty() && project.is_none() {
        Vec::new()
    } else {
        routines::list(&state.pool, project.map(ProjectId::from_uuid))
            .await
            .map_err(|e| internal_error(&e))?
    };
    let shell = Shell::new(user, state).await;
    Ok(list::region(&rows, &projects, filter, &shell))
}

async fn page(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    shell: Shell,
    Query(query): Query<FilterQuery>,
) -> Response {
    let filter = query.project.unwrap_or_default();
    match list_region(&state, &user, &filter).await {
        Ok(region) => {
            let new_href = list::with_filter("/routines/new", &filter);
            routines_layout(&shell, &new_href, region).into_response()
        }
        Err(response) => response,
    }
}

async fn new_form(
    State(state): State<WebState>,
    headers: HeaderMap,
    Query(query): Query<FilterQuery>,
) -> Response {
    let filter = query.project.unwrap_or_default();
    if !crate::htmx::is_htmx(&headers) {
        return Redirect::to(&list::with_filter("/routines", &filter)).into_response();
    }
    let choices = match Choices::load(&state).await {
        Ok(choices) => choices,
        Err(response) => return response,
    };
    let project = choices
        .projects
        .iter()
        .find(|p| p.key == filter)
        .map_or_default(|p| p.id.to_string());
    let values = RoutineForm {
        project_id: project,
        timezone: "UTC".to_owned(),
        enabled: Some("on".to_owned()),
        filter,
        ..RoutineForm::default()
    };
    modal(
        "New routine",
        form::form(None, &values, &FormErrors::default(), &choices, now(&state)),
    )
}

async fn edit_form(
    State(state): State<WebState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Query(query): Query<FilterQuery>,
) -> Response {
    let filter = query.project.unwrap_or_default();
    if !crate::htmx::is_htmx(&headers) {
        return Redirect::to(&list::with_filter("/routines", &filter)).into_response();
    }
    let (routine, choices) = match tokio::try_join!(
        async {
            routines::get(&state.pool, RoutineId::from_uuid(id))
                .await
                .map_err(|e| internal_error(&e))
        },
        Choices::load(&state)
    ) {
        Ok(found) => found,
        Err(response) => return response,
    };
    let Some(routine) = routine else {
        return not_found("The routine");
    };
    let values = RoutineForm::of(&routine, &filter);
    modal(
        "Edit routine",
        form::form(
            Some(&routine),
            &values,
            &FormErrors::default(),
            &choices,
            now(&state),
        ),
    )
}

async fn create(
    state: State<WebState>,
    user: Extension<CurrentUser>,
    form: Form<RoutineForm>,
) -> Response {
    save(state, user, None, form.0).await
}

async fn update(
    state: State<WebState>,
    user: Extension<CurrentUser>,
    Path(id): Path<Uuid>,
    form: Form<RoutineForm>,
) -> Response {
    save(state, user, Some(RoutineId::from_uuid(id)), form.0).await
}

/// Creates (`id` is `None`) or updates a routine; the answer is the list with the modal closed, or
/// the form with the errors at the fields.
async fn save(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    id: Option<RoutineId>,
    form: RoutineForm,
) -> Response {
    let choices = match Choices::load(&state).await {
        Ok(choices) => choices,
        Err(response) => return response,
    };
    let existing = match id {
        Some(id) => match routines::get(&state.pool, id).await {
            Ok(Some(routine)) => Some(routine),
            Ok(None) => return not_found("The routine"),
            Err(e) => return internal_error(&e),
        },
        None => None,
    };
    let result = validate(&form, &choices, existing.as_ref().map(|r| r.project_id));
    let errors = match result {
        Ok((project, input)) => {
            let principal = user.principal();
            let actor = Actor {
                principal: &principal,
                roles: &user.roles,
            };
            let stored = match id {
                Some(id) => routines::update(&state.pool, actor, id, &input, now(&state)).await,
                None => routines::create(&state.pool, actor, project, &input, now(&state))
                    .await
                    .map(|_| ()),
            };
            match stored {
                Ok(()) => return answer_list(&state, &user, &form.filter).await,
                Err(DbError::NotFound(_)) => return not_found("The routine"),
                Err(e) => {
                    let mut errors = FormErrors::default();
                    if let Some(response) = conflict(&mut errors, "name", e) {
                        return response;
                    }
                    errors
                }
            }
        }
        Err(errors) => errors,
    };
    invalid(form::form(
        existing.as_ref(),
        &form,
        &errors,
        &choices,
        now(&state),
    ))
}

/// The answer of a successful save: the list for `#config-list`, and the modal closes.
async fn answer_list(state: &WebState, user: &CurrentUser, filter: &str) -> Response {
    match list_region(state, user, filter).await {
        Ok(region) => saved(region),
        Err(response) => response,
    }
}

/// The list as an answer to an action on a row, for `#config-list` (no modal to close).
async fn list_answer(state: &WebState, user: &CurrentUser, filter: &str) -> Response {
    match list_region(state, user, filter).await {
        Ok(region) => region.into_response(),
        Err(response) => response,
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RowForm {
    enabled: Option<String>,
    filter: String,
}

/// The switch of a row: its checked state is the new state.
async fn set_enabled(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    Path(id): Path<Uuid>,
    Form(form): Form<RowForm>,
) -> Response {
    let principal = user.principal();
    let actor = Actor {
        principal: &principal,
        roles: &user.roles,
    };
    let id = RoutineId::from_uuid(id);
    let enabled = form.enabled.is_some();
    match routines::set_enabled(&state.pool, actor, id, enabled, now(&state)).await {
        Ok(()) => list_answer(&state, &user, &form.filter).await,
        Err(DbError::NotFound(_)) => not_found("The routine"),
        Err(e) => internal_error(&e),
    }
}

/// Run now: fires the routine like its schedule would and reports what happened in a toast.
async fn run_now(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    Path(id): Path<Uuid>,
    Form(form): Form<RowForm>,
) -> Response {
    let principal = user.principal();
    let actor = Actor {
        principal: &principal,
        roles: &user.roles,
    };
    let firing =
        match routines::run_now(&state.pool, RoutineId::from_uuid(id), actor, now(&state)).await {
            Ok(firing) => firing,
            Err(DbError::NotFound(_)) => return not_found("The routine"),
            Err(e) => return internal_error(&e),
        };
    let message = match firing.result {
        FireResult::Fired {
            outcome: Outcome::Created,
            task,
        } => format!("Created {task}"),
        FireResult::Fired {
            outcome: Outcome::Skipped,
            task,
        } => format!("Skipped: {task} is still open"),
        FireResult::Disabled => {
            "The schedule no longer parses: the routine was disabled".to_owned()
        }
    };
    let region = match list_region(&state, &user, &form.filter).await {
        Ok(region) => region,
        Err(response) => return response,
    };
    with_toast(region, toast(ToastTone::Success, html! { (message) })).into_response()
}

async fn delete(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    Path(id): Path<Uuid>,
    Form(form): Form<RowForm>,
) -> Response {
    let principal = user.principal();
    let actor = Actor {
        principal: &principal,
        roles: &user.roles,
    };
    match routines::delete(&state.pool, actor, RoutineId::from_uuid(id)).await {
        Ok(()) => list_answer(&state, &user, &form.filter).await,
        Err(DbError::NotFound(_)) => not_found("The routine"),
        Err(e) => internal_error(&e),
    }
}
