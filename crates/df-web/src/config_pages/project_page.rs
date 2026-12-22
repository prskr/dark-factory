//! The settings page of a project, `/projects/{key}` (`configuration-management`, "Project
//! settings page"): a back link, the project's heading, the tabs of [`super::project_form`] and one
//! "Save project" for General and Security.
//!
//! A save swaps only the form and, out of band, the heading and the status line of the header, so
//! the live region exists before its text changes and screen readers announce "Project saved".

use axum::Extension;
use axum::extract::{Path, Query, State};
use axum::response::{IntoResponse, Response};
use df_core::CredentialRef;
use df_db::catalog::ProjectRecord;
use maud::{Markup, html};
use serde::Deserialize;

use super::skill_choice::SkillChoice;
use super::{
    Editing, FormContext, SettingsBack, project_form, project_values, saved_markup,
    settings_page_frame,
};
use crate::WebState;
use crate::auth::CurrentUser;
use crate::components::{FormErrors, forge_icon, project_forge_kind};
use crate::htmx::Region;
use crate::layout::{Nav, Shell, layout};
use crate::project_subscriptions;
use crate::responses::{internal_error, not_found};

#[derive(Debug, Default, Deserialize)]
pub(super) struct PageQuery {
    tab: Option<String>,
    /// The filters of the Memory tab (`q`, `scope`, `author`, `pinned`, `run`).
    #[serde(flatten)]
    memory: super::memory_tab::Filters,
}

/// `GET /projects/{key}?tab=`: the page. An unknown or forbidden `tab` opens General.
pub(super) async fn page(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    Path(key): Path<String>,
    Query(query): Query<PageQuery>,
) -> Response {
    let (project, credentials) = match tokio::try_join!(
        df_db::catalog::get_project_by_key(&state.pool, &key),
        df_db::catalog::list_credential_refs(&state.pool)
    ) {
        Ok((Some(project), credentials)) => (project, credentials),
        Ok((None, _)) => return not_found("The project"),
        Err(e) => return internal_error(&e),
    };
    let editing = Editing::of(true, &user);
    let form = match form_of(
        &state,
        &project,
        &credentials,
        editing,
        query.tab.as_deref(),
        Some(&query.memory),
    )
    .await
    {
        Ok(form) => form,
        Err(response) => return *response,
    };
    let body = settings_page_frame(
        "project-settings",
        SettingsBack {
            href: "/projects",
            label: "Projects",
        },
        heading(&project, &state),
        "Save project",
        html! {
            (super::image_source::notice_region(&state.image_sources, &project.key, &project.image))
            (form)
            // The posting buttons of the build list belong to this empty form too.
            (crate::image_builds::form_anchor())
            // The posting buttons of the Egress tab belong to this empty form, so they do not send
            // the fields of the project form around them.
            (crate::egress::project_tab::form_anchor())
            // The subscription editor's form cannot sit inside the project form.
            @if editing == Editing::AsAdmin {
                (project_subscriptions::form_anchor())
                (super::mcp_servers::project_tab::form_anchor(&project.key))
            }
            // The retention group's controls belong to this empty form too.
            (super::retention::form_anchor())
        },
    );
    layout(
        &project.name,
        Nav::ProjectSettings,
        &Shell::new(&user, &state).await,
        body,
    )
    .into_response()
}

/// The answer of a successful save: the form with the stored values and, out of band, the heading
/// (the name may have changed) and the "Project saved" status. The tab stays open.
pub(super) async fn saved(
    state: &WebState,
    user: &CurrentUser,
    project: &ProjectRecord,
    credentials: &[CredentialRef],
    tab: &str,
) -> Response {
    let form = match form_of(
        state,
        project,
        credentials,
        Editing::of(true, user),
        Some(tab),
        None,
    )
    .await
    {
        Ok(form) => form,
        Err(response) => return *response,
    };
    html! {
        (saved_markup(form, "project-heading", heading(project, state), "Project saved"))
        // The save may have fixed (or broken) the image source: the notice follows it.
        template hx type="partial" hx-target=(Region::ImageNotice.selector()) hx-swap="innerHTML" {
            @if let Some(notice) = super::image_source::notice(&state.image_sources, &project.key, &project.image) {
                (notice)
            }
        }
    }
    .into_response()
}

/// The project form with the stored values, opened on `tab`.
async fn form_of(
    state: &WebState,
    project: &ProjectRecord,
    credentials: &[CredentialRef],
    editing: Editing,
    tab: Option<&str>,
    memory_filters: Option<&super::memory_tab::Filters>,
) -> Result<Markup, Box<Response>> {
    let policy = df_db::push_checks::push_policy(&state.pool, project.id)
        .await
        .map_err(|e| Box::new(internal_error(&e)))?;
    let choice = SkillChoice::of_project(&state.pool, project.id, None)
        .await
        .map_err(|e| Box::new(internal_error(&e)))?;
    let builds = df_db::image_builds::list_builds(&state.pool, project.id.into())
        .await
        .map_err(|e| Box::new(internal_error(&e)))?;
    let retention = super::retention::load(state, &project.key)
        .await
        .map_err(Box::new)?;
    Ok(project_form(
        &format!("/projects/{}", project.key),
        &project_values(project, &policy),
        &FormErrors::default(),
        credentials,
        state,
        FormContext {
            editing,
            project: Some(project),
            builds: &builds,
            tab: tab.unwrap_or_default(),
            skills: Some(&choice),
            memory_filters,
            minion_on: crate::minion_pages::is_on(state).await,
        },
        Some(&retention),
    ))
}

/// Key, name and forge icon of the project.
fn heading(project: &ProjectRecord, state: &WebState) -> Markup {
    html! {
        div id="project-heading" class="flex min-w-0 items-center gap-3" {
            span class="rounded-md bg-sunk px-2 py-0.5 font-mono text-xs font-medium text-muted" { (project.key) }
            h1 class="min-w-0 truncate text-2xl font-semibold" { (project.name) }
            (forge_icon(project_forge_kind(&state.forges, project).as_ref()))
        }
    }
}
