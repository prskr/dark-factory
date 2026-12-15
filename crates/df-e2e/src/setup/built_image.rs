//! The image the fake pusher of the image builds reports (`setup built-image`): the digest of the
//! preloaded test project image and the names under which the node must know it, so a sandbox of a
//! built image (`<registry prefix>/<project key in lower case>@<digest>`, tag and digest) starts
//! without a pull. The node knows a loaded image by its tag only.

use anyhow::{Result, bail};
use serde::Serialize;

use crate::data;

/// What the script needs to tag the loaded image.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct BuiltImage {
    /// `sha256:<hex>`, passed to the pusher.
    pub digest: String,
    /// The names to give the image with `ctr images tag`, one per image build project.
    pub names: Vec<String>,
}

/// Reads the digest of `source` from the listing of `ctr images ls name==<source>` (columns REF,
/// TYPE, DIGEST, …) and names the image for every project of the image build tests.
pub fn plan(listing: &str, source: &str) -> Result<BuiltImage> {
    let digest = listing
        .lines()
        .filter_map(|line| {
            let mut columns = line.split_whitespace();
            let reference = columns.next()?;
            let digest = columns.nth(1)?;
            (reference == source).then_some(digest)
        })
        .find(|digest| digest.starts_with("sha256:"));
    let Some(digest) = digest else {
        bail!("the node does not know {source} by a digest (is it loaded?): '{listing}'");
    };
    let names = data::IMAGE_BUILD_PROJECTS
        .iter()
        .map(|project| {
            format!(
                "{}/{}@{digest}",
                data::IMAGE_BUILD_REGISTRY_PREFIX,
                project.key.to_lowercase()
            )
        })
        .collect();
    Ok(BuiltImage {
        digest: digest.to_owned(),
        names,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &str = "ghcr.io/prskr/dark-factory/test-project:e2e";
    const LISTING: &str = "REF                                         TYPE                                      DIGEST                                                                  SIZE     PLATFORMS   LABELS\n\
        ghcr.io/prskr/dark-factory/test-project:e2e application/vnd.oci.image.index.v1+json sha256:5f2dd00a8d5ab7a9b1f6f0c2a0d3a8b6e8f4c1a7d9e0b3c5a7f1d2e4b6c8a0f2 112.0 MiB linux/amd64 -\n";

    #[test]
    fn the_digest_of_the_loaded_image_names_it_for_every_image_build_project() {
        let image = plan(LISTING, SOURCE).unwrap();

        assert_eq!(
            image.digest,
            "sha256:5f2dd00a8d5ab7a9b1f6f0c2a0d3a8b6e8f4c1a7d9e0b3c5a7f1d2e4b6c8a0f2"
        );
        assert_eq!(image.names.len(), data::IMAGE_BUILD_PROJECTS.len());
        assert_eq!(
            image.names[0],
            format!("registry.e2e.test/df/ib@{}", image.digest)
        );
        assert!(image.names.iter().all(|name| name.contains("@sha256:")));
    }

    #[test]
    fn an_image_the_node_does_not_know_by_a_digest_is_an_error() {
        let error = plan("REF TYPE DIGEST SIZE\n", SOURCE).unwrap_err();

        assert!(error.to_string().contains("is it loaded?"), "{error}");
    }

    #[test]
    fn a_listing_of_another_image_gives_no_digest() {
        let listing = LISTING.replace("test-project", "other");

        assert!(plan(&listing, SOURCE).is_err());
    }
}
