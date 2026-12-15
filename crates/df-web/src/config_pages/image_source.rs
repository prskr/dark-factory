//! The project image source of the project form (`configuration-management`, "Project image
//! source"): the radio rows "Image", "Build from repository" and "Instance default" of the group
//! "Sandbox", the image reference below the first, and the notice of a project whose chosen source
//! the instance does not offer.

use df_core::{ImageSources, ProjectImage};
use maud::{Markup, html};

use crate::components::forms::INPUT_CLASS;
use crate::components::{FormErrors, Icon, icon, legend_label};
use crate::htmx::Region;

/// The value of the radio rows and of `projects.image_source`.
const IMAGE: &str = "image";
const BUILD: &str = "build";
const DEFAULT: &str = "default";

/// The image source and reference as a form carries them. An empty source means "Image": a form
/// that predates the choice posts only the reference.
pub(super) fn validate(
    sources: &ImageSources,
    stored: Option<&ProjectImage>,
    source: &str,
    image: &str,
    errors: &mut FormErrors,
) -> ProjectImage {
    // A project may keep a source the instance no longer offers (the page says so); it cannot
    // switch to one.
    let keeps = |current: &ProjectImage| stored == Some(current);
    match if source.is_empty() { IMAGE } else { source } {
        IMAGE => {
            let image = image.trim();
            if image.is_empty() {
                errors.add("image", "Enter an image reference.");
            }
            ProjectImage::Image(image.to_owned())
        }
        BUILD => {
            if !sources.build.enabled() && !keeps(&ProjectImage::Build) {
                errors.add("image_source", unavailable_build(sources));
            }
            ProjectImage::Build
        }
        DEFAULT => {
            if sources.default_image.is_none() && !keeps(&ProjectImage::Default) {
                errors.add(
                    "image_source",
                    "Instance default is not available: the instance sets no sandbox.defaultImage.",
                );
            }
            ProjectImage::Default
        }
        _ => {
            errors.add("image_source", "Choose a project image.");
            ProjectImage::Image(image.trim().to_owned())
        }
    }
}

/// "Build from repository is not available: the instance configuration lacks <keys>."
fn unavailable_build(sources: &ImageSources) -> String {
    format!(
        "Build from repository is not available: the instance configuration lacks {}.",
        sources.build.missing_keys().join(", ")
    )
}

/// What the group shows of the posted or stored values.
pub(super) struct Values<'a> {
    /// `image`, `build` or `default`.
    pub source: &'a str,
    pub image: &'a str,
    /// The source the project is stored with; `None` for a new project.
    pub stored: Option<&'a ProjectImage>,
}

/// One radio row: the control, its label and the description below.
fn radio(value: &'static str, label: &str, description: Markup, checked: bool) -> Markup {
    let id = format!("image-source-{value}");
    html! {
        div class="space-y-1" {
            label for=(id) class="inline-flex min-h-11 cursor-pointer items-center gap-2.5 text-sm font-medium" {
                input id=(id) name="image_source" type="radio" value=(value) x-model="source"
                    checked[checked] class="size-5 accent-accent-strong";
                (label)
            }
            p class="pl-7 text-xs text-muted" { (description) }
        }
    }
}

/// The radio rows, the reference field and, below them, the hint about "Build from repository".
/// The caller wraps it in `x-data="{ source: … }"` (see [`source_state`]), which the rows and the
/// build list share.
pub(super) fn choices(sources: &ImageSources, values: &Values<'_>, errors: &FormErrors) -> Markup {
    let uses = |current: &ProjectImage| values.stored == Some(current);
    let show_build = sources.build.enabled() || uses(&ProjectImage::Build);
    let show_default = sources.default_image.is_some() || uses(&ProjectImage::Default);
    let not_configured = |lacks: String| {
        html! { span class="text-failed" { "Not configured: " (lacks) "." } }
    };
    html! {
        fieldset class="space-y-2" aria-describedby=[errors.get("image_source").map(|_| "image_source-error")] {
            (legend_label("Project image"))
            (radio(IMAGE, "Image", html! { "A ready-made image reference." }, values.source == IMAGE))
            div class="space-y-1 pl-7" "x-show"="source === 'image'" x-cloak[values.source != IMAGE] {
                label for="image" class="sr-only" { "Image reference" }
                input id="image" name="image" type="text" value=(values.image) class=(INPUT_CLASS)
                    aria-invalid=[errors.get("image").map(|_| "true")]
                    aria-describedby=[errors.get("image").map(|_| "image-error")];
                @if let Some(error) = errors.get("image") {
                    p id="image-error" class="text-sm text-failed" role="alert" { (error) }
                }
            }
            @if show_build {
                (radio(BUILD, "Build from repository", if sources.build.enabled() {
                    html! { "Built from .dark-factory/Containerfile on the base branch." }
                } else {
                    not_configured(format!("the instance configuration lacks {}", sources.build.missing_keys().join(", ")))
                }, values.source == BUILD))
            }
            @if show_default {
                (radio(DEFAULT, "Instance default", match &sources.default_image {
                    Some(image) => html! { span class="font-mono" { (image) } },
                    None => not_configured("the instance sets no sandbox.defaultImage".to_owned()),
                }, values.source == DEFAULT))
            }
            @if !show_build {
                p class="pl-7 text-xs text-faint" { (unavailable_build(sources)) }
            }
            @if let Some(error) = errors.get("image_source") {
                p id="image_source-error" class="text-sm text-failed" role="alert" { (error) }
            }
        }
    }
}

/// The attribute value for `x-data` of the element that wraps [`choices`] and the build list.
pub(super) fn source_state(source: &str) -> String {
    let source = if source.is_empty() { IMAGE } else { source };
    serde_json::json!({ "source": source }).to_string()
}

/// The place of the notice "No project image": empty when the project has a usable source. The
/// answer of a save swaps its content.
pub(super) fn notice_region(
    sources: &ImageSources,
    project_key: &str,
    image: &ProjectImage,
) -> Markup {
    html! {
        div id=(Region::ImageNotice.id()) {
            @if let Some(notice) = notice(sources, project_key, image) { (notice) }
        }
    }
}

/// The notice "No project image" for a project whose source the instance does not offer; `None`
/// when it has a usable one.
pub(super) fn notice(
    sources: &ImageSources,
    project_key: &str,
    image: &ProjectImage,
) -> Option<Markup> {
    let problem = sources.problem(image)?;
    Some(html! {
        div role="alert" class="mb-5 flex items-start gap-3 rounded-xl bg-danger-soft px-4 py-3" {
            span class="mt-0.5 text-failed" { (icon(Icon::CircleAlert)) }
            div class="space-y-1" {
                p class="text-sm font-semibold" { "No project image" }
                p class="text-sm text-muted" { (problem.notice(project_key)) }
            }
        }
    })
}
