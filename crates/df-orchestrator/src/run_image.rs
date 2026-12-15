//! The project image of a run (`specs/run-orchestration`, "Image of a run").

use df_core::{ImageProblem, ProjectImage};
use df_db::image_builds::decisive_build;
use df_db::runs::{pin_run_image, run_image};

use crate::OrchestratorContext;
use crate::error::OrchestratorError;
use crate::run_context::RunContext;

/// The image the sandbox of `rc.run` runs, resolved once: a run provisioned again keeps the image
/// it started with, even when the project switched its image source or built a newer image since.
pub async fn resolve_run_image(
    ctx: &OrchestratorContext,
    rc: &RunContext,
) -> Result<String, OrchestratorError> {
    if let Some(stored) = run_image(&ctx.pool, rc.run.id).await? {
        return Ok(stored);
    }
    let project = &rc.project;
    let no_image = |why: &str| OrchestratorError::NoImage(format!("{} {why}", project.key));
    // The gate (`ImageSources::status`, the SQL `project_image_usable`) decides when a run
    // starts; here a run that exists gets the image its source names. A project that builds gets
    // its latest successful build also when builds are not enabled right now.
    let image = match &project.image {
        ProjectImage::Image(reference) => reference.clone(),
        ProjectImage::Default => {
            ctx.config
                .image_sources
                .default_image
                .clone()
                .ok_or_else(|| {
                    no_image(&format!(
                        "has no usable image source: {}",
                        ImageProblem::NoDefaultImage.lacks()
                    ))
                })?
        }
        ProjectImage::Build => decisive_build(&ctx.pool, project.id)
            .await?
            .and_then(|build| build.digest_reference())
            .ok_or_else(|| no_image("has no successful image build"))?,
    };
    Ok(pin_run_image(&ctx.pool, rc.run.id, &image).await?)
}
