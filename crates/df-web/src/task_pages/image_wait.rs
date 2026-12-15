//! Why a queued task has no run yet because its project has no usable image
//! (`run-orchestration`, "Runs wait for the project image"): the second line of the "Now" section
//! of the task details.

use df_core::{ImageBuildState, ImageSources, ImageStatus, TaskStatus};
use df_db::DbError;
use df_db::catalog::ProjectRecord;
use df_db::image_builds::{ImageBuild, decisive_build};
use df_db::task_views::TaskDetail;
use maud::{Markup, html};

use crate::WebState;
use crate::components::{Icon, icon};

/// What a queued task waits for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ImageWait {
    /// The project builds its image and has no successful latest build: the number and state of
    /// the latest build that wasn't cancelled, if any.
    Build {
        project: String,
        latest: Option<(i64, ImageBuildState)>,
    },
    /// The instance does not offer the project's image source.
    NoSource { project: String },
}

impl ImageWait {
    /// What `project` lacks to start a run, given the project's decisive build.
    pub(crate) fn of(
        sources: &ImageSources,
        project: &ProjectRecord,
        decisive: Option<&ImageBuild>,
    ) -> Option<Self> {
        let key = project.key.clone();
        let latest = decisive.map(|build| (build.number, build.state));
        match sources.status(&project.image, latest) {
            ImageStatus::Usable => None,
            ImageStatus::NoSource(_) => Some(Self::NoSource { project: key }),
            ImageStatus::WaitsForBuild { latest } => Some(Self::Build {
                project: key,
                latest,
            }),
        }
    }

    /// The wait of a queued task; `None` for other statuses and projects with a usable image.
    pub(crate) async fn load(state: &WebState, task: &TaskDetail) -> Result<Option<Self>, DbError> {
        if task.status != TaskStatus::Queued {
            return Ok(None);
        }
        let Some(project) =
            df_db::catalog::get_project_by_key(&state.pool, &task.project_key).await?
        else {
            return Ok(None);
        };
        let decisive = decisive_build(&state.pool, project.id.into()).await?;
        Ok(Self::of(&state.image_sources, &project, decisive.as_ref()))
    }

    /// The line below the status: an hourglass and the reason, "Build #n" linking to the build.
    pub(crate) fn line(&self) -> Markup {
        let text = match self {
            Self::Build { project, latest } => html! {
                "Waits for a successful image build of " (project) ". "
                @match latest {
                    Some((number, state)) => {
                        a href={"/projects/" (project) "/builds/" (number)} class="underline" { "Build #" (number) }
                        " " (verb(*state)) "."
                    }
                    None => "No build yet.",
                }
            },
            Self::NoSource { project } => html! {
                "Waits for a project image: "
                a href={"/projects/" (project)} class="underline" { (project) }
                " has no usable image source."
            },
        };
        html! {
            p class="mt-1 flex items-start gap-2 text-sm text-muted" {
                span class="mt-0.5 [&_svg]:size-3.5" { (icon(Icon::Hourglass)) }
                span class="break-words" { (text) }
            }
        }
    }
}

/// "is running", "failed": what the sentence says about the latest build.
const fn verb(state: ImageBuildState) -> &'static str {
    match state {
        ImageBuildState::Queued => "is queued",
        ImageBuildState::Preparing | ImageBuildState::Running => "is running",
        ImageBuildState::Succeeded => "succeeded",
        ImageBuildState::Failed => "failed",
        ImageBuildState::Cancelled => "was cancelled",
    }
}
