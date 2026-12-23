//! The walk of the files below a repository directory at one commit, shared by the image build
//! context (`specs/image-builds`) and the sidecar files (`specs/sidecar-services`).

use async_trait::async_trait;
use df_core::{ForgeClient, IntegrationError, ProjectId, RepoEntryKind, Revision};

/// Told after every forge call: the worker is alive (`image_builds.heartbeat_at`).
#[async_trait]
pub trait Heartbeat: Send + Sync {
    async fn beat(&self);
}

/// For a caller that nobody watches.
#[async_trait]
impl Heartbeat for () {
    async fn beat(&self) {}
}

/// What [`walk`] may still find; the counts in [`Tally`] run over several walks.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Limits {
    pub count: usize,
    /// Whether directories count against `count`, not only files.
    pub count_dirs: bool,
    pub bytes: u64,
}

/// What the walks have found so far.
#[derive(Debug, Default)]
pub(crate) struct Tally {
    pub count: usize,
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Listed {
    /// Relative to the repository root.
    pub path: String,
    /// The blob SHA.
    pub sha: String,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum WalkError {
    /// `root` itself can't be listed: `NotFound`, or `InvalidInput` for a file.
    Root(IntegrationError),
    Forge(IntegrationError),
    TooMany,
    TooLarge,
    Symlink(String),
    Submodule(String),
}

/// Lists the files below the directory `root` at `at`, sorted by path, within `limits`.
pub(crate) async fn walk(
    forge: &dyn ForgeClient,
    project: ProjectId,
    at: &Revision,
    root: &str,
    limits: Limits,
    tally: &mut Tally,
    beat: &dyn Heartbeat,
) -> Result<Vec<Listed>, WalkError> {
    let mut files = Vec::new();
    let mut dirs = vec![root.to_owned()];
    while let Some(dir) = dirs.pop() {
        let listing = forge.list_repo_dir(&project, at, &dir).await.map_err(|e| {
            if dir == root {
                WalkError::Root(e)
            } else {
                WalkError::Forge(e)
            }
        })?;
        beat.beat().await;
        if listing.truncated {
            return Err(WalkError::TooMany);
        }
        for entry in listing.entries {
            if limits.count_dirs || entry.kind != RepoEntryKind::Dir {
                tally.count += 1;
            }
            match entry.kind {
                RepoEntryKind::File => {
                    tally.bytes += entry.size.unwrap_or_default();
                    files.push(Listed {
                        path: entry.path,
                        sha: entry.sha,
                    });
                }
                RepoEntryKind::Dir => dirs.push(entry.path),
                RepoEntryKind::Symlink => return Err(WalkError::Symlink(entry.path)),
                RepoEntryKind::Submodule => return Err(WalkError::Submodule(entry.path)),
            }
        }
        if tally.count > limits.count {
            return Err(WalkError::TooMany);
        }
        if tally.bytes > limits.bytes {
            return Err(WalkError::TooLarge);
        }
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(files)
}

#[cfg(test)]
mod tests {
    use df_core::testing::FakeForgeClient;

    use super::*;

    const LIMITS: Limits = Limits {
        count: 3,
        count_dirs: false,
        bytes: 10,
    };

    fn forge_with(files: &[(&str, &str)]) -> (FakeForgeClient, ProjectId) {
        let forge = FakeForgeClient::new();
        let project = ProjectId::new();
        for (path, content) in files {
            forge.add_repo_file(&project, "c1", path, content.as_bytes());
        }
        (forge, project)
    }

    async fn walked(
        forge: &FakeForgeClient,
        project: ProjectId,
        root: &str,
        tally: &mut Tally,
    ) -> Result<Vec<String>, WalkError> {
        let at = Revision::Commit("c1".into());
        let files = walk(forge, project, &at, root, LIMITS, tally, &()).await?;
        Ok(files.into_iter().map(|file| file.path).collect())
    }

    #[tokio::test]
    async fn a_nested_directory_is_listed_with_its_paths() {
        let (forge, project) = forge_with(&[("init/b.sql", "b"), ("init/more/a.sql", "a")]);
        let listed = walked(&forge, project, "init", &mut Tally::default()).await;
        assert_eq!(listed.unwrap(), ["init/b.sql", "init/more/a.sql"]);
    }

    #[tokio::test]
    async fn a_single_file_or_a_missing_path_is_an_error_of_the_root() {
        let (forge, project) = forge_with(&[("dev/dex.yaml", "x")]);
        let file = walked(&forge, project, "dev/dex.yaml", &mut Tally::default()).await;
        assert!(matches!(
            file,
            Err(WalkError::Root(IntegrationError::InvalidInput(_)))
        ));
        let missing = walked(&forge, project, "other", &mut Tally::default()).await;
        assert!(matches!(
            missing,
            Err(WalkError::Root(IntegrationError::NotFound(_)))
        ));
    }

    #[tokio::test]
    async fn the_limits_run_over_several_walks_and_directories_do_not_count() {
        let (forge, project) = forge_with(&[("a/x/1", "1234"), ("b/2", "1234"), ("c/3", "1234")]);
        let mut tally = Tally::default();
        walked(&forge, project, "a", &mut tally).await.unwrap();
        walked(&forge, project, "b", &mut tally).await.unwrap();
        assert_eq!((tally.count, tally.bytes), (2, 8));
        let third = walked(&forge, project, "c", &mut tally).await;
        assert_eq!(third, Err(WalkError::TooLarge));

        let (forge, project) = forge_with(&[("d/1", ""), ("d/2", ""), ("d/3", ""), ("d/4", "")]);
        let many = walked(&forge, project, "d", &mut Tally::default()).await;
        assert_eq!(many, Err(WalkError::TooMany));
    }
}
