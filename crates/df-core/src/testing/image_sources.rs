//! Project image sources for tests.

use crate::ImageSources;
use crate::config::{BuildContainerConfig, ImageBuildConfig};

/// Image builds are enabled (`imageBuild` is complete), the instance sets no default image.
pub fn building_image_sources() -> ImageSources {
    ImageSources {
        default_image: None,
        build: ImageBuildConfig {
            namespace: "df-builds".into(),
            registry_prefix: "registry.example.org/df".into(),
            push_secret: "df-push".into(),
            builder: BuildContainerConfig {
                image: "builder:1".into(),
                ..BuildContainerConfig::default()
            },
            pusher: BuildContainerConfig {
                image: "pusher:1".into(),
                ..BuildContainerConfig::default()
            },
            ..ImageBuildConfig::default()
        },
    }
}

/// The instance default image is set, image builds are off.
pub fn default_image_sources() -> ImageSources {
    ImageSources {
        default_image: Some("ghcr.io/example/base:1".into()),
        build: ImageBuildConfig::default(),
    }
}
