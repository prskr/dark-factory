//! The repository files of a run's sidecars (`specs/sidecar-services`, design D17): read from
//! one commit of the project's base branch, so an agent can't change what a sidecar loads.

use df_core::sidecar::{SidecarFile, SidecarSpec};
use df_core::{IntegrationError, ProjectId, RepoContent, Revision, RunId};
use df_db::push_checks::push_policy;
use df_db::runs::{RunSidecars, store_sidecar_files_commit};
use df_sandbox_contract::glob::{GlobSet, hidden_glob_set};

use crate::OrchestratorContext;
use crate::error::OrchestratorError;
use crate::repo_files::{Limits, Tally, WalkError, walk};
use crate::run_context::ProjectInfo;

/// The limits of the files of all sidecars of a run; the second keeps their `ConfigMap` below
/// its 1 MiB.
const LIMITS: Limits = Limits {
    count: 200,
    count_dirs: false,
    bytes: 900 * 1024,
};
const TOO_MANY: &str = "the sidecar files exceed the limit of 200 files";
const TOO_LARGE: &str = "the sidecar files exceed the limit of 900 KiB";

/// The files of the file entries of the run's sidecars. The first attempt of a run resolves the
/// commit they are read at.
pub(crate) async fn read_sidecar_files(
    ctx: &OrchestratorContext,
    project: &ProjectInfo,
    run: RunId,
    snapshot: &RunSidecars,
) -> Result<Vec<SidecarFile>, OrchestratorError> {
    let Some((first, entry)) = snapshot
        .sidecars
        .iter()
        .find_map(|sidecar| Some((sidecar, sidecar.files.first()?)))
    else {
        return Ok(Vec::new());
    };
    let commit = if let Some(commit) = &snapshot.files_commit {
        commit.clone()
    } else {
        let branch = &project.base_branch;
        let tip = ctx
            .forge
            .list_repo_dir(&project.id, &Revision::Branch(branch.clone()), "")
            .await
            .map_err(|error| {
                let reason = match error {
                    IntegrationError::NotFound(_) => {
                        format!("the base branch {branch} does not exist")
                    }
                    other => read_failure(&entry.path, &other),
                };
                refused(first, &reason)
            })?;
        store_sidecar_files_commit(&ctx.pool, run, &tip.commit).await?
    };
    let policy = push_policy(&ctx.pool, project.id.as_uuid()).await?;
    let hidden = hidden_glob_set(&policy.hidden_globs)
        .map_err(|e| OrchestratorError::InvalidData(format!("hidden paths: {e}")))?;
    let mut reader = Reader {
        ctx,
        project: project.id,
        at: Revision::Commit(commit),
        branch: &project.base_branch,
        hidden,
        globs: &policy.hidden_globs,
        tally: Tally::default(),
        files: Vec::new(),
    };
    for sidecar in &snapshot.sidecars {
        for (index, entry) in sidecar.files.iter().enumerate() {
            reader
                .entry(index, &entry.path, sidecar)
                .await
                .map_err(|reason| refused(sidecar, &reason))?;
        }
    }
    Ok(reader.files)
}

fn refused(sidecar: &SidecarSpec, reason: &str) -> OrchestratorError {
    OrchestratorError::SidecarFiles(format!("sidecar {}: {reason}", sidecar.name))
}

fn read_failure(path: &str, error: &IntegrationError) -> String {
    match error {
        IntegrationError::Unsupported(message) => {
            format!("{path}: reading files is not supported by this forge ({message})")
        }
        IntegrationError::TooLarge(_) => format!("{path}: {TOO_LARGE}"),
        other => format!("reading {path} from the forge failed: {other}"),
    }
}

struct Reader<'a> {
    ctx: &'a OrchestratorContext,
    project: ProjectId,
    at: Revision,
    branch: &'a str,
    hidden: GlobSet,
    /// The globs of `hidden`, in its order.
    globs: &'a [String],
    tally: Tally,
    files: Vec<SidecarFile>,
}

impl Reader<'_> {
    /// Reads the file or directory at `root`; the error is the reason the run fails with.
    async fn entry(
        &mut self,
        index: usize,
        root: &str,
        sidecar: &SidecarSpec,
    ) -> Result<(), String> {
        let walked = walk(
            self.ctx.forge.as_ref(),
            self.project,
            &self.at,
            root,
            LIMITS,
            &mut self.tally,
            &(),
        )
        .await;
        let paths = match walked {
            Ok(listed) => listed.into_iter().map(|file| file.path).collect(),
            // Not a directory: the entry names a file.
            Err(WalkError::Root(IntegrationError::InvalidInput(_))) => {
                self.tally.count += 1;
                vec![root.to_string()]
            }
            Err(error) => return Err(self.walk_failure(root, error)),
        };
        if self.tally.count > LIMITS.count {
            return Err(format!("{root}: {TOO_MANY}"));
        }
        for path in paths {
            let matched = self.hidden.matches(&path);
            if let Some(glob) = matched.first().and_then(|&index| self.globs.get(index)) {
                return Err(format!("{path} matches the hidden path {glob}"));
            }
            let bytes = self.read(&path).await?;
            // A single file was not listed, so its size was not counted yet.
            if path == root {
                self.tally.bytes += bytes.len() as u64;
                if self.tally.bytes > LIMITS.bytes {
                    return Err(format!("{path}: {TOO_LARGE}"));
                }
            }
            let below = path.strip_prefix(root).unwrap_or(&path);
            self.files.push(SidecarFile {
                sidecar: sidecar.name.clone(),
                entry: index,
                path: below.trim_start_matches('/').to_string(),
                bytes,
            });
        }
        Ok(())
    }

    async fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        let file = self
            .ctx
            .forge
            .read_repo_file(&self.project, &self.at, path)
            .await
            .map_err(|e| read_failure(path, &e))?;
        match file.content {
            RepoContent::File(bytes) => Ok(bytes),
            RepoContent::Symlink(_) => Err(format!("{path} is a symlink")),
            RepoContent::Submodule => Err(format!("{path} is a submodule")),
        }
    }

    fn walk_failure(&self, root: &str, error: WalkError) -> String {
        match error {
            WalkError::Root(IntegrationError::NotFound(_)) => {
                format!("{root} doesn't exist on the base branch {}", self.branch)
            }
            WalkError::Root(e) | WalkError::Forge(e) => read_failure(root, &e),
            WalkError::TooMany => format!("{root}: {TOO_MANY}"),
            WalkError::TooLarge => format!("{root}: {TOO_LARGE}"),
            WalkError::Symlink(path) => format!("{path} is a symlink"),
            WalkError::Submodule(path) => format!("{path} is a submodule"),
        }
    }
}
