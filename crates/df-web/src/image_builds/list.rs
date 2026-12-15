//! The build list of a project's settings page: group "Sandbox", below the image choices
//! (`specs/image-builds`, "Build list"). "Build image" and "Cancel build" post on their own and
//! answer with the section again.

use axum::Extension;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use df_core::{ImageBuildState, ProjectId, ProjectImage};
use df_db::catalog::{Actor, ProjectRecord};
use df_db::image_builds::{ImageBuild, cancel_build, get_build, list_builds, start_build};
use jiff::Timestamp;
use maud::{Markup, html};

use super::{ACTIONS_FORM, page_url};
use crate::WebState;
use crate::auth::CurrentUser;
use crate::components::time::duration_label;
use crate::components::{
    ButtonKind, Icon, action_class, build_badge, icon, icon_label, short_time,
};
use crate::htmx::Region;
use crate::responses::{internal_error, not_found};

/// The id of the section; the actions replace it.
const SECTION: &str = "project-builds";

/// "Started <time> by <name> · <duration>", or "Queued <time> by <name>" while the build waits.
pub(super) fn meta(build: &ImageBuild, now: Timestamp) -> String {
    let by = &build.created_by;
    let Some(started) = build
        .started_at
        .filter(|_| build.state != ImageBuildState::Queued)
    else {
        return format!("Queued {} by {by}", short_time(build.created_at));
    };
    let until = build.finished_at.unwrap_or(now);
    format!(
        "Started {} by {by} · {}",
        short_time(started),
        duration_label(until.duration_since(started))
    )
}

fn row(build: &ImageBuild, key: &str, now: Timestamp) -> Markup {
    let active = !build.state.is_terminal();
    let href = page_url(key, build.number);
    html! {
        li class="relative flex flex-wrap items-center gap-x-3 gap-y-1 px-4 py-3 md:min-h-[52px] md:flex-nowrap" {
            a href=(href) class="flex min-w-0 flex-1 flex-wrap items-center gap-x-3 gap-y-1 after:absolute after:inset-0 md:flex-nowrap" {
                span class="font-mono font-medium" { "#" (build.number) }
                (build_badge(build.state))
                span class="order-last basis-full text-sm text-muted md:order-none md:min-w-0 md:basis-auto md:truncate" { (meta(build, now)) }
            }
            @if active {
                (cancel_button(key, build.number, "relative z-10 order-last w-full md:order-none md:w-auto"))
            }
            span class="absolute top-3 right-4 text-faint md:static" aria-hidden="true" { (icon(Icon::ChevronRight)) }
        }
    }
}

/// "Cancel build" of a queued or running build; `class` positions it in its row or on the page.
pub(super) fn cancel_button(key: &str, number: i64, class: &str) -> Markup {
    html! {
        button type="button" form=(ACTIONS_FORM) hx-post={"/projects/" (key) "/builds/" (number) "/cancel"}
            hx-target={"#" (SECTION)} hx-swap="outerHTML" class={(action_class(ButtonKind::Secondary)) " " (class)} {
            (icon_label(Icon::Close, "Cancel build"))
        }
    }
}

/// What the section knows about the project.
pub(crate) struct Section<'a> {
    pub project: &'a ProjectRecord,
    /// The builds, newest first.
    pub builds: &'a [ImageBuild],
    /// Whether image builds are enabled: "Build image" is offered only then.
    pub enabled: bool,
    /// Why the last action was refused, shown above the list.
    pub refusal: Option<&'a str>,
}

/// The section "Builds": heading with "Build image" (a project that builds, builds enabled), the
/// builds newest first or "No builds yet", and what a save does or when runs start.
pub(crate) fn section(section: &Section<'_>, now: Timestamp) -> Markup {
    let Section {
        project,
        builds,
        enabled,
        refusal,
    } = section;
    let builds_now = project.image == ProjectImage::Build;
    html! {
        div id=(SECTION) class="space-y-3" {
            div class="flex items-center justify-between gap-3" {
                h4 class="text-sm font-semibold" { "Builds" }
                @if builds_now && *enabled {
                    button type="button" form=(ACTIONS_FORM) hx-post={"/projects/" (project.key) "/builds"}
                        hx-target={"#" (SECTION)} hx-swap="outerHTML" class=(action_class(ButtonKind::Secondary)) {
                        (icon_label(Icon::Hammer, "Build image"))
                    }
                }
            }
            @if let Some(refusal) = refusal {
                p role="alert" class="text-sm text-failed" { (refusal) }
            }
            @if builds.is_empty() {
                p class="rounded-xl border border-border px-4 py-3 text-sm text-muted" { "No builds yet" }
            } @else {
                ul class="divide-y divide-border rounded-xl border border-border bg-panel" {
                    @for build in *builds { (row(build, &project.key, now)) }
                }
            }
            @if builds_now {
                p class="text-xs text-faint" { "Builds read .dark-factory/ at the base branch. Runs start once the latest build succeeded." }
            } @else {
                p class="text-xs text-faint" { "Saving the project starts build " (builds.first().map_or(1, |b| b.number + 1)) "." }
            }
        }
    }
}

/// `POST /projects/{key}/builds`: starts a build of a project that builds its image.
pub(super) async fn start(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    Path(key): Path<String>,
) -> Response {
    let project = match df_db::catalog::get_project_by_key(&state.pool, &key).await {
        Ok(Some(project)) => project,
        Ok(None) => return not_found("The project"),
        Err(e) => return internal_error(&e),
    };
    if project.image != ProjectImage::Build || !state.image_sources.build.enabled() {
        // The message shows in the section the button swaps, not as an error page.
        let refusal = format!("{key} does not build its image from the repository.");
        let mut response = region_with(&state, &project, Some(&refusal)).await;
        *response.status_mut() = StatusCode::CONFLICT;
        return response;
    }
    let principal = user.principal();
    let actor = Actor {
        principal: &principal,
        roles: &user.roles,
    };
    if let Err(e) = start_build(&state.pool, actor, ProjectId::from_uuid(project.id)).await {
        return internal_error(&e);
    }
    region(&state, &project).await
}

/// `POST /projects/{key}/builds/{number}/cancel`: cancels a queued or running build. A build that
/// is over stays as it is.
pub(super) async fn cancel(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Path((key, number)): Path<(String, i64)>,
) -> Response {
    let build = match df_db::image_builds::get_build_by_number(&state.pool, &key, number).await {
        Ok(Some(build)) => build,
        Ok(None) => return not_found("The build"),
        Err(e) => return internal_error(&e),
    };
    let project = match df_db::catalog::get_project_by_key(&state.pool, &key).await {
        Ok(Some(project)) => project,
        Ok(None) => return not_found("The project"),
        Err(e) => return internal_error(&e),
    };
    let principal = user.principal();
    let actor = Actor {
        principal: &principal,
        roles: &user.roles,
    };
    if let Err(e) = cancel_build(&state.pool, actor, build.id).await {
        return internal_error(&e);
    }
    // The build page asks for its details, the list of the settings page for the list.
    let from_build_page = headers
        .get("hx-target")
        .is_some_and(|target| target.as_bytes() == Region::BuildDetails.id().as_bytes());
    if !from_build_page {
        return region(&state, &project).await;
    }
    match get_build(&state.pool, build.id).await {
        Ok(Some(build)) => super::page::details(&build, Timestamp::now()).into_response(),
        Ok(None) => not_found("The build"),
        Err(e) => internal_error(&e),
    }
}

/// The section of `project` with its stored builds.
pub(crate) async fn region(state: &WebState, project: &ProjectRecord) -> Response {
    region_with(state, project, None).await
}

/// The section of `project`, with the reason the last action was refused.
async fn region_with(state: &WebState, project: &ProjectRecord, refusal: Option<&str>) -> Response {
    let builds = match list_builds(&state.pool, ProjectId::from_uuid(project.id)).await {
        Ok(builds) => builds,
        Err(e) => return internal_error(&e),
    };
    section(
        &Section {
            project,
            builds: &builds,
            enabled: state.image_sources.build.enabled(),
            refusal,
        },
        Timestamp::now(),
    )
    .into_response()
}
