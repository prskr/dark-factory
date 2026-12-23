//! Project image source and image build states (`projects.image_source`, `image_builds.state`).

use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::ParseEnumError;
use crate::config::ImageBuildConfig;

/// Where a project's project image comes from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "source", content = "image", rename_all = "snake_case")]
pub enum ProjectImage {
    /// A ready-made image reference.
    Image(String),
    /// Built from `.dark-factory/` of the repository.
    Build,
    /// The instance's `sandbox.defaultImage`.
    Default,
}

impl ProjectImage {
    /// The value of `projects.image_source`.
    pub const fn source(&self) -> &'static str {
        match self {
            Self::Image(_) => "image",
            Self::Build => "build",
            Self::Default => "default",
        }
    }

    /// The explicit image reference; `None` for a build or the instance default.
    pub fn reference(&self) -> Option<&str> {
        match self {
            Self::Image(reference) => Some(reference),
            Self::Build | Self::Default => None,
        }
    }

    /// Builds the value from the stored columns; a source `image` needs its reference.
    pub fn from_columns(source: &str, image: Option<String>) -> Result<Self, ParseEnumError> {
        match (source, image) {
            ("image", Some(reference)) => Ok(Self::Image(reference)),
            ("build", _) => Ok(Self::Build),
            ("default", _) => Ok(Self::Default),
            _ => Err(ParseEnumError {
                kind: "project image source",
                value: source.to_owned(),
            }),
        }
    }
}

/// Why a project has no usable image source on this instance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageProblem {
    /// The project uses the instance default and `sandbox.defaultImage` is not set.
    NoDefaultImage,
    /// The project builds its image and `imageBuild` lacks these keys.
    BuildsNotEnabled { missing: Vec<&'static str> },
}

impl ImageProblem {
    /// What the instance configuration lacks, as the sentence ending of the messages.
    pub fn lacks(&self) -> String {
        match self {
            Self::NoDefaultImage => "the instance sets no sandbox.defaultImage".to_owned(),
            Self::BuildsNotEnabled { missing } => {
                format!("the instance configuration lacks {}", missing.join(", "))
            }
        }
    }

    /// The notice body on the project's settings page.
    pub fn notice(&self, project_key: &str) -> String {
        let uses = match self {
            Self::NoDefaultImage => "uses the instance default image",
            Self::BuildsNotEnabled { .. } => "builds its image from the repository",
        };
        format!(
            "{project_key} {uses}, but {}. Its tasks stay queued. Choose another image source and save.",
            self.lacks()
        )
    }
}

/// The project image sources the instance offers: `sandbox.defaultImage` and `imageBuild`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImageSources {
    pub default_image: Option<String>,
    pub build: ImageBuildConfig,
}

/// Whether a project can start runs, from its image source and, for a build, its decisive build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageStatus {
    /// Runs can start.
    Usable,
    /// The instance does not offer the project's image source.
    NoSource(ImageProblem),
    /// The project builds its image and its latest build that wasn't cancelled has not succeeded:
    /// that build's number and state, if there is one.
    WaitsForBuild {
        latest: Option<(i64, ImageBuildState)>,
    },
}

impl ImageSources {
    /// The project's problem, if the image source it chose is not offered by the instance.
    pub fn problem(&self, image: &ProjectImage) -> Option<ImageProblem> {
        match image {
            ProjectImage::Default if self.default_image.is_none() => {
                Some(ImageProblem::NoDefaultImage)
            }
            ProjectImage::Build if !self.build.enabled() => Some(ImageProblem::BuildsNotEnabled {
                missing: self.build.missing_keys(),
            }),
            _ => None,
        }
    }

    /// Whether a project with `image` can start runs. `decisive` is the number and state of its
    /// latest build that wasn't cancelled (`specs/image-builds`, "Project image state").
    pub fn status(
        &self,
        image: &ProjectImage,
        decisive: Option<(i64, ImageBuildState)>,
    ) -> ImageStatus {
        if let Some(problem) = self.problem(image) {
            return ImageStatus::NoSource(problem);
        }
        match (image, decisive) {
            (ProjectImage::Build, Some((_, ImageBuildState::Succeeded))) => ImageStatus::Usable,
            (ProjectImage::Build, latest) => ImageStatus::WaitsForBuild { latest },
            _ => ImageStatus::Usable,
        }
    }

    /// The projects whose image source the instance does not offer, each with what is missing
    /// (`DF (the instance sets no sandbox.defaultImage); HL (...)`); `None` when every project has
    /// a usable source. The control plane logs it at startup.
    pub fn startup_warning<'a>(
        &self,
        projects: impl IntoIterator<Item = (&'a str, &'a ProjectImage)>,
    ) -> Option<String> {
        let listed: Vec<String> = projects
            .into_iter()
            .filter_map(|(key, image)| {
                let problem = self.problem(image)?;
                Some(format!("{key} ({})", problem.lacks()))
            })
            .collect();
        (!listed.is_empty()).then(|| listed.join("; "))
    }
}

/// An image reference text is an explicit image.
impl From<&str> for ProjectImage {
    fn from(reference: &str) -> Self {
        Self::Image(reference.to_owned())
    }
}

/// State of an image build (`image_builds.state`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageBuildState {
    /// Waits for a free build slot.
    Queued,
    /// The control plane reads the build context from the forge.
    Preparing,
    /// The build pod exists.
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

impl ImageBuildState {
    pub const ALL: &'static [Self] = &[
        Self::Queued,
        Self::Preparing,
        Self::Running,
        Self::Succeeded,
        Self::Failed,
        Self::Cancelled,
    ];

    /// The states of a build that is not over, for SQL (`state = ANY($n)`); pinned against
    /// [`Self::is_terminal`].
    pub const ACTIVE: &'static [&'static str] = &["queued", "preparing", "running"];

    /// The states in which a build holds one of the instance's build slots, for SQL
    /// (`state = ANY($n)`): picked up by a worker and not over.
    pub const OCCUPYING_A_SLOT: &'static [&'static str] = &["preparing", "running"];

    /// The states of a build that is over, for SQL (`state = ANY($n)`); pinned against
    /// [`Self::is_terminal`].
    pub const TERMINAL: &'static [&'static str] = &["succeeded", "failed", "cancelled"];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Preparing => "preparing",
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    /// Whether the build is over.
    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Succeeded | Self::Failed | Self::Cancelled)
    }
}

impl FromStr for ImageBuildState {
    type Err = ParseEnumError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .iter()
            .copied()
            .find(|state| state.as_str() == s)
            .ok_or_else(|| ParseEnumError {
                kind: "image build state",
                value: s.to_owned(),
            })
    }
}

impl std::fmt::Display for ImageBuildState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_list_matches_the_non_terminal_states() {
        let active: Vec<&str> = ImageBuildState::ALL
            .iter()
            .filter(|s| !s.is_terminal())
            .map(|s| s.as_str())
            .collect();
        assert_eq!(active, ImageBuildState::ACTIVE);
    }

    #[test]
    fn terminal_list_matches_the_terminal_states() {
        let terminal: Vec<&str> = ImageBuildState::ALL
            .iter()
            .filter(|s| s.is_terminal())
            .map(|s| s.as_str())
            .collect();
        assert_eq!(terminal, ImageBuildState::TERMINAL);
    }

    #[test]
    fn the_states_that_occupy_a_slot_are_the_active_ones_after_queued() {
        let occupying: Vec<&str> = ImageBuildState::ALL
            .iter()
            .filter(|s| !s.is_terminal() && **s != ImageBuildState::Queued)
            .map(|s| s.as_str())
            .collect();
        assert_eq!(occupying, ImageBuildState::OCCUPYING_A_SLOT);
    }

    #[test]
    fn states_round_trip_through_their_names() {
        for state in ImageBuildState::ALL {
            assert_eq!(state.as_str().parse::<ImageBuildState>().unwrap(), *state);
        }
        assert!("done".parse::<ImageBuildState>().is_err());
    }

    #[test]
    fn a_project_on_the_default_image_has_a_problem_without_a_configured_default() {
        let problem = ImageSources::default()
            .problem(&ProjectImage::Default)
            .unwrap();

        assert_eq!(
            problem.notice("DF"),
            "DF uses the instance default image, but the instance sets no sandbox.defaultImage. \
             Its tasks stay queued. Choose another image source and save."
        );
        let with_default = ImageSources {
            default_image: Some("ghcr.io/example/base:1".into()),
            ..ImageSources::default()
        };
        assert_eq!(with_default.problem(&ProjectImage::Default), None);
    }

    #[test]
    fn the_startup_warning_lists_the_projects_without_a_usable_source() {
        let projects = [
            ("DF", ProjectImage::Default),
            ("HL", ProjectImage::Image("img".into())),
        ];
        let listed = projects.iter().map(|(key, image)| (*key, image));
        let without_default = ImageSources::default();
        let with_default = ImageSources {
            default_image: Some("base:1".into()),
            ..ImageSources::default()
        };

        let warning = without_default.startup_warning(listed.clone()).unwrap();

        assert_eq!(warning, "DF (the instance sets no sandbox.defaultImage)");
        assert_eq!(with_default.startup_warning(listed), None);
    }

    #[test]
    fn a_project_that_builds_is_usable_once_its_latest_build_succeeded() {
        let sources = crate::testing::building_image_sources();
        let status = |latest| sources.status(&ProjectImage::Build, latest);

        assert_eq!(
            status(Some((3, ImageBuildState::Succeeded))),
            ImageStatus::Usable
        );
        assert_eq!(
            status(Some((4, ImageBuildState::Failed))),
            ImageStatus::WaitsForBuild {
                latest: Some((4, ImageBuildState::Failed))
            }
        );
        assert_eq!(status(None), ImageStatus::WaitsForBuild { latest: None });
    }

    #[test]
    fn a_project_on_a_source_the_instance_does_not_offer_has_no_image_whatever_its_builds_say() {
        let sources = ImageSources::default();

        let status = sources.status(&ProjectImage::Build, Some((1, ImageBuildState::Succeeded)));

        assert!(matches!(
            status,
            ImageStatus::NoSource(ImageProblem::BuildsNotEnabled { .. })
        ));
        assert_eq!(
            sources.status(&ProjectImage::Default, None),
            ImageStatus::NoSource(ImageProblem::NoDefaultImage)
        );
    }

    #[test]
    fn an_explicit_image_is_always_usable() {
        assert_eq!(
            ImageSources::default().status(&ProjectImage::Image("img:1".into()), None),
            ImageStatus::Usable
        );
    }

    #[test]
    fn a_project_that_builds_has_a_problem_naming_the_missing_keys() {
        let sources = ImageSources {
            build: ImageBuildConfig {
                namespace: "df-builds".into(),
                ..Default::default()
            },
            ..ImageSources::default()
        };

        let problem = sources.problem(&ProjectImage::Build).unwrap();

        assert!(
            problem
                .lacks()
                .starts_with("the instance configuration lacks imageBuild.registryPrefix")
        );
        assert_eq!(sources.problem(&ProjectImage::Image("x".into())), None);
    }

    #[test]
    fn project_image_needs_a_reference_only_for_the_image_source() {
        assert_eq!(
            ProjectImage::from_columns("image", Some("img:1".into())).unwrap(),
            ProjectImage::Image("img:1".into())
        );
        assert!(ProjectImage::from_columns("image", None).is_err());
        assert_eq!(
            ProjectImage::from_columns("build", None).unwrap(),
            ProjectImage::Build
        );
        assert_eq!(ProjectImage::Default.source(), "default");
        assert_eq!(ProjectImage::Build.reference(), None);
    }
}
