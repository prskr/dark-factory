//! Build preparation (`specs/image-builds`, "Build context", "Image name"; design D2 step 3):
//! resolve the base branch, walk `.dark-factory/` at that commit, check the limits, hash the
//! listing and read the files.

use async_trait::async_trait;
use df_core::{BuildFile, ForgeClient, IntegrationError, ProjectId, RepoEntryKind, Revision};

/// The directory that holds the build context.
const CONTEXT_DIR: &str = ".dark-factory";
const CONTAINERFILE: &str = ".dark-factory/Containerfile";
/// Most entries (files and directories) of the context.
pub const MAX_ENTRIES: usize = 200;
/// Most bytes of file content of the context.
pub const MAX_BYTES: u64 = 900 * 1024;

/// Told after every forge call: the worker is alive (`image_builds.heartbeat_at`).
#[async_trait]
pub trait Heartbeat: Send + Sync {
    async fn beat(&self);
}

/// The build context of a commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedContext {
    /// The commit of the base branch that was read.
    pub commit: String,
    /// Hex SHA-256 over the lines `<path>\0<blob SHA>\n` of the files, sorted by path.
    pub context_hash: String,
    /// The files with paths relative to `.dark-factory/`.
    pub files: Vec<BuildFile>,
}

/// A build that cannot start: the reason is shown on the build page after "Failed: ".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrepareFailure {
    pub reason: String,
    /// The commit that was read, once known.
    pub commit: Option<String>,
}

impl PrepareFailure {
    fn at(commit: &str, reason: String) -> Self {
        Self {
            reason,
            commit: Some(commit.to_owned()),
        }
    }
}

/// The image `<registry prefix>/<project key in lower case>:<context hash>-<build number>`.
pub fn image_ref(
    registry_prefix: &str,
    project_key: &str,
    context_hash: &str,
    number: i64,
) -> String {
    format!(
        "{registry_prefix}/{}:{context_hash}-{number}",
        project_key.to_lowercase()
    )
}

struct Listed {
    path: String,
    sha: String,
}

fn short(commit: &str) -> &str {
    commit.get(..7).unwrap_or(commit)
}

fn read_failure(error: &IntegrationError) -> String {
    match error {
        IntegrationError::Unsupported(message) => {
            format!("The forge of this project does not support repository reads: {message}.")
        }
        other => format!("Reading the repository failed: {other}."),
    }
}

/// Reads the context of `project` at the tip of `base_branch`.
pub async fn prepare_context(
    forge: &dyn ForgeClient,
    project: ProjectId,
    base_branch: &str,
    beat: &dyn Heartbeat,
) -> Result<PreparedContext, PrepareFailure> {
    let fail = |reason: String| PrepareFailure {
        reason,
        commit: None,
    };
    let root = forge
        .list_repo_dir(&project, &Revision::Branch(base_branch.to_owned()), "")
        .await
        .map_err(|e| match e {
            IntegrationError::NotFound(_) => {
                fail(format!("The base branch {base_branch} does not exist."))
            }
            other => fail(read_failure(&other)),
        })?;
    beat.beat().await;
    let commit = root.commit;
    let at = Revision::Commit(commit.clone());
    let listed = walk(forge, project, &at, &commit, beat).await?;
    if !listed.iter().any(|file| file.path == CONTAINERFILE) {
        return Err(PrepareFailure::at(
            &commit,
            format!("{CONTAINERFILE} is missing at commit {}.", short(&commit)),
        ));
    }
    let mut hashed = Vec::new();
    for file in &listed {
        hashed.extend_from_slice(file.path.as_bytes());
        hashed.push(0);
        hashed.extend_from_slice(file.sha.as_bytes());
        hashed.push(b'\n');
    }
    let mut files = Vec::with_capacity(listed.len());
    for file in &listed {
        files.push(read_file(forge, project, &at, &commit, file, beat).await?);
    }
    Ok(PreparedContext {
        context_hash: df_db::sha256_hex(&hashed),
        commit,
        files,
    })
}

/// Lists the files below `.dark-factory/`, sorted by path, within the limits.
async fn walk(
    forge: &dyn ForgeClient,
    project: ProjectId,
    at: &Revision,
    commit: &str,
    beat: &dyn Heartbeat,
) -> Result<Vec<Listed>, PrepareFailure> {
    let mut files = Vec::new();
    let mut dirs = vec![CONTEXT_DIR.to_owned()];
    let (mut entries, mut bytes) = (0, 0_u64);
    while let Some(dir) = dirs.pop() {
        let listing = match forge.list_repo_dir(&project, at, &dir).await {
            Ok(listing) => listing,
            // The directory `.dark-factory/` does not exist: the Containerfile is missing.
            Err(IntegrationError::NotFound(_)) if dir == CONTEXT_DIR => break,
            Err(e) => return Err(PrepareFailure::at(commit, read_failure(&e))),
        };
        beat.beat().await;
        entries += listing.entries.len();
        if listing.truncated || entries > MAX_ENTRIES {
            return Err(PrepareFailure::at(
                commit,
                format!("{CONTEXT_DIR}/ has more than {MAX_ENTRIES} entries."),
            ));
        }
        for entry in listing.entries {
            match entry.kind {
                RepoEntryKind::File => {
                    bytes += entry.size.unwrap_or_default();
                    files.push(Listed {
                        path: entry.path,
                        sha: entry.sha,
                    });
                }
                RepoEntryKind::Dir => dirs.push(entry.path),
                RepoEntryKind::Symlink => {
                    return Err(PrepareFailure::at(
                        commit,
                        format!(
                            "{} is a symlink; the build context holds no symlinks.",
                            entry.path
                        ),
                    ));
                }
                RepoEntryKind::Submodule => {
                    return Err(PrepareFailure::at(
                        commit,
                        format!(
                            "{} is a submodule; the build context holds no submodules.",
                            entry.path
                        ),
                    ));
                }
            }
        }
        if bytes > MAX_BYTES {
            return Err(PrepareFailure::at(
                commit,
                format!("The files under {CONTEXT_DIR}/ exceed the limit of 900 KiB."),
            ));
        }
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(files)
}

async fn read_file(
    forge: &dyn ForgeClient,
    project: ProjectId,
    at: &Revision,
    commit: &str,
    file: &Listed,
    beat: &dyn Heartbeat,
) -> Result<BuildFile, PrepareFailure> {
    let read = forge
        .read_repo_file(&project, at, &file.path)
        .await
        .map_err(|e| PrepareFailure::at(commit, read_failure(&e)))?;
    beat.beat().await;
    let df_core::RepoContent::File(bytes) = read.content else {
        return Err(PrepareFailure::at(
            commit,
            format!(
                "{} is not a regular file; the build context holds only files.",
                file.path
            ),
        ));
    };
    let relative = file
        .path
        .strip_prefix(CONTEXT_DIR)
        .and_then(|rest| rest.strip_prefix('/'))
        .unwrap_or(&file.path);
    Ok(BuildFile {
        path: relative.to_owned(),
        bytes,
    })
}

#[cfg(test)]
mod tests;
