//! The tab "Sidecars" of the project settings page and the sidecar page
//! (`specs/sidecar-services`, `configuration-management`, design D14). Admins only: sidecars
//! choose images that run in every task's pod.
//!
//! The tab loads its list from its own route, and every action of it saves on its own, so
//! "Save project" never sees a sidecar.

mod form;
mod list;

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware;
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Extension, Router, body::Bytes};
use df_core::ProjectId;
use df_core::sidecar::{SidecarSpec, validate_in_project};
use df_db::DbError;
use df_db::catalog::{Actor, ProjectRecord};
use df_db::projects::sidecars;
use maud::{Markup, html};
use serde::Deserialize;

use super::{SettingsBack, Tab, saved_response, settings_page_frame};
use crate::WebState;
use crate::auth::{CurrentUser, require_admin};
use crate::components::FormErrors;
use crate::htmx::Region;
use crate::layout::{Nav, Shell, layout};
use crate::responses::{internal_error, invalid, not_found};
use form::{Values, field_name, sidecar_form};

pub(super) fn routes() -> Router<WebState> {
    Router::new()
        .route("/projects/{key}/sidecars", get(region).post(create))
        .route("/projects/{key}/sidecars/new", get(new_page))
        .route(
            "/projects/{key}/sidecars/{name}",
            get(edit_page).post(update).delete(remove),
        )
        .route("/projects/{key}/sidecars/{name}/move", post(reorder))
        .route_layer(middleware::from_fn(require_admin))
}

fn list_path(key: &str) -> String {
    format!("/projects/{key}/sidecars")
}

fn page_path(key: &str, name: &str) -> String {
    format!("/projects/{key}/sidecars/{name}")
}

/// The tab of the settings page: its panel loads when it scrolls into view.
pub(super) fn tab(key: &str) -> Tab {
    Tab {
        id: "sidecars",
        label: "Sidecars",
        saves: false,
        panel: html! {
            div id=(Region::SidecarsList.id()) hx-get=(list_path(key)) hx-trigger="intersect once" hx-swap="outerHTML" class="min-h-px text-sm text-muted" {
                "Loading sidecars…"
            }
        },
    }
}

/// A project and its sidecars in start order.
struct Loaded {
    project: ProjectRecord,
    sidecars: Vec<SidecarSpec>,
}

impl Loaded {
    fn id(&self) -> ProjectId {
        ProjectId::from_uuid(self.project.id)
    }

    fn find(&self, name: &str) -> Result<&SidecarSpec, Box<Response>> {
        self.sidecars
            .iter()
            .find(|sidecar| sidecar.name == name)
            .ok_or_else(|| Box::new(not_found("The sidecar")))
    }
}

async fn load(state: &WebState, key: &str) -> Result<Loaded, Box<Response>> {
    let project = match df_db::catalog::get_project_by_key(&state.pool, key).await {
        Ok(Some(project)) => project,
        Ok(None) => return Err(Box::new(not_found("The project"))),
        Err(e) => return Err(Box::new(internal_error(&e))),
    };
    let sidecars = sidecars::list(&state.pool, ProjectId::from_uuid(project.id))
        .await
        .map_err(|e| Box::new(internal_error(&e)))?;
    Ok(Loaded { project, sidecars })
}

fn list_response(state: &WebState, loaded: &Loaded) -> Response {
    list::content(
        &loaded.project.key,
        &loaded.sidecars,
        &state.sidecar_defaults,
    )
    .into_response()
}

/// `GET /projects/{key}/sidecars`: the content of the tab; a plain browser request opens it.
async fn region(
    State(state): State<WebState>,
    headers: HeaderMap,
    Path(key): Path<String>,
) -> Response {
    if !crate::htmx::is_htmx(&headers) {
        return Redirect::to(&format!("/projects/{key}?tab=sidecars")).into_response();
    }
    match load(&state, &key).await {
        Ok(loaded) => list_response(&state, &loaded),
        Err(response) => *response,
    }
}

/// `GET /projects/{key}/sidecars/new`.
async fn new_page(
    State(state): State<WebState>,
    shell: Shell,
    Path(key): Path<String>,
) -> Response {
    page(&state, &shell, &key, None).await
}

/// `GET /projects/{key}/sidecars/{name}`.
async fn edit_page(
    State(state): State<WebState>,
    shell: Shell,
    Path((key, name)): Path<(String, String)>,
) -> Response {
    page(&state, &shell, &key, Some(&name)).await
}

/// The sidecar page of the sidecar `name`, or of a new one.
async fn page(state: &WebState, shell: &Shell, key: &str, name: Option<&str>) -> Response {
    let loaded = match load(state, key).await {
        Ok(loaded) => loaded,
        Err(response) => return *response,
    };
    let values = match name.map(|name| loaded.find(name)).transpose() {
        Ok(spec) => spec.map_or_else(Values::new, Values::of),
        Err(response) => return *response,
    };
    let form = match render_form(state, &loaded, name, &values, &FormErrors::default()).await {
        Ok(form) => form,
        Err(response) => return *response,
    };
    let title = title(name);
    let body = settings_page_frame(
        "sidecar-settings",
        SettingsBack {
            href: &format!("/projects/{key}?tab=sidecars"),
            label: "Sidecars",
        },
        heading(key, title),
        submit_label(name),
        form,
    );
    layout(title, Nav::ProjectSettings, shell, body).into_response()
}

fn title(name: Option<&str>) -> &str {
    name.unwrap_or("New sidecar")
}

fn submit_label(name: Option<&str>) -> &'static str {
    if name.is_some() {
        "Save"
    } else {
        "Create sidecar"
    }
}

fn heading(key: &str, title: &str) -> Markup {
    html! {
        div id="sidecar-heading" class="flex min-w-0 items-center gap-3" {
            span class="rounded-md bg-sunk px-2 py-0.5 font-mono text-xs font-medium text-muted" { (key) }
            h1 class="min-w-0 truncate text-2xl font-semibold" { (title) }
        }
    }
}

/// The form of the sidecar `name` (`None`: a new one) holding `values`.
async fn render_form(
    state: &WebState,
    loaded: &Loaded,
    name: Option<&str>,
    values: &Values,
    errors: &FormErrors,
) -> Result<Markup, Box<Response>> {
    let policy = df_db::push_checks::push_policy(&state.pool, loaded.project.id)
        .await
        .map_err(|e| Box::new(internal_error(&e)))?;
    let key = &loaded.project.key;
    let action = name.map_or_else(|| list_path(key), |name| page_path(key, name));
    Ok(sidecar_form(&form::Form {
        action: &action,
        submit: submit_label(name),
        values,
        errors,
        defaults: &state.sidecar_defaults,
        hidden_globs: &policy.hidden_globs,
    }))
}

/// Every problem of `spec` next to the `others` of its project, at the fields of the form.
fn validate(spec: &SidecarSpec, others: Vec<SidecarSpec>) -> FormErrors {
    let mut errors = FormErrors::default();
    for problem in validate_in_project(spec, others) {
        errors.add(field_name(&problem.field), problem.message);
    }
    errors
}

/// Saves the posted form as sidecar `name` of the project (`None`: a new one). `Err` answers a
/// form that was not saved.
async fn store(
    state: &WebState,
    user: &CurrentUser,
    loaded: &Loaded,
    name: Option<&str>,
    body: &[u8],
) -> Result<SidecarSpec, Box<Response>> {
    let values = Values::parse(body);
    let spec = values.to_spec();
    let others = loaded
        .sidecars
        .iter()
        .filter(|sidecar| Some(sidecar.name.as_str()) != name)
        .cloned()
        .collect();
    let mut errors = validate(&spec, others);
    if errors.is_empty() {
        let principal = user.principal();
        let actor = Actor {
            principal: &principal,
            roles: &user.roles,
        };
        let stored = match name {
            Some(name) => sidecars::update(&state.pool, actor, loaded.id(), name, &spec).await,
            None => sidecars::insert(&state.pool, actor, loaded.id(), &spec).await,
        };
        match stored {
            Ok(()) => return Ok(spec),
            // Another admin saved in between.
            Err(DbError::Conflict(message)) => errors.add("", message),
            Err(DbError::NotFound(_)) => return Err(Box::new(not_found("The sidecar"))),
            Err(e) => return Err(Box::new(internal_error(&e))),
        }
    }
    let form = render_form(state, loaded, name, &values, &errors).await?;
    Err(Box::new(invalid(form)))
}

/// `POST /projects/{key}/sidecars`: adds a sidecar and opens its page, which shows the hints.
async fn create(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    Path(key): Path<String>,
    body: Bytes,
) -> Response {
    let loaded = match load(&state, &key).await {
        Ok(loaded) => loaded,
        Err(response) => return *response,
    };
    match store(&state, &user, &loaded, None, &body).await {
        Ok(spec) => (
            StatusCode::OK,
            [("hx-redirect", page_path(&key, &spec.name))],
        )
            .into_response(),
        Err(response) => *response,
    }
}

/// `POST /projects/{key}/sidecars/{name}`: saves the sidecar; a rename moves the page's URL.
async fn update(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    Path((key, name)): Path<(String, String)>,
    body: Bytes,
) -> Response {
    let loaded = match load(&state, &key).await {
        Ok(loaded) => loaded,
        Err(response) => return *response,
    };
    let spec = match store(&state, &user, &loaded, Some(&name), &body).await {
        Ok(spec) => spec,
        Err(response) => return *response,
    };
    let form = render_form(
        &state,
        &loaded,
        Some(&spec.name),
        &Values::of(&spec),
        &FormErrors::default(),
    )
    .await;
    match form {
        Ok(form) => (
            [("hx-replace-url", page_path(&key, &spec.name))],
            saved_response(
                form,
                "sidecar-heading",
                heading(&key, &spec.name),
                "Sidecar saved",
            ),
        )
            .into_response(),
        Err(response) => *response,
    }
}

#[derive(Deserialize)]
struct Move {
    dir: Direction,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Direction {
    Up,
    Down,
}

/// `POST /projects/{key}/sidecars/{name}/move?dir=up|down`.
async fn reorder(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    Path((key, name)): Path<(String, String)>,
    Query(Move { dir }): Query<Move>,
) -> Response {
    let loaded = match load(&state, &key).await {
        Ok(loaded) => loaded,
        Err(response) => return *response,
    };
    let principal = user.principal();
    let actor = Actor {
        principal: &principal,
        roles: &user.roles,
    };
    let up = dir == Direction::Up;
    match sidecars::move_by_one(&state.pool, actor, loaded.id(), &name, up).await {
        Ok(()) => {}
        Err(DbError::NotFound(_)) => return not_found("The sidecar"),
        Err(e) => return internal_error(&e),
    }
    match load(&state, &key).await {
        Ok(loaded) => list_response(&state, &loaded),
        Err(response) => *response,
    }
}

/// `DELETE /projects/{key}/sidecars/{name}`.
async fn remove(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    Path((key, name)): Path<(String, String)>,
) -> Response {
    let loaded = match load(&state, &key).await {
        Ok(loaded) => loaded,
        Err(response) => return *response,
    };
    let principal = user.principal();
    let actor = Actor {
        principal: &principal,
        roles: &user.roles,
    };
    match sidecars::delete(&state.pool, actor, loaded.id(), &name).await {
        Ok(()) => {}
        Err(DbError::NotFound(_)) => return not_found("The sidecar"),
        Err(e) => return internal_error(&e),
    }
    match load(&state, &key).await {
        Ok(loaded) => list_response(&state, &loaded),
        Err(response) => *response,
    }
}
