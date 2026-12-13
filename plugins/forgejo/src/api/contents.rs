//! `contents.list` and `contents.get-file` through the contents API at a resolved commit.

use serde::Deserialize;

use crate::darkfactory::integrations::types::{Error, RepoRef};
use crate::exports::darkfactory::integrations::contents::{
    Blob, Entry, EntryKind, File, Listing, Revision,
};
use forge_common::contents::{
    Body, BodyError, Contents, ItemKind, MAX_ENTRIES, contents_path, sort_and_cut,
};
use forge_common::log::Log;
use forge_common::url;

use super::{Forgejo, Method, Transport, repo_path};

impl<T: Transport, L: Log> Forgejo<T, L> {
    /// The entries of directory `path` (empty: the root) at `rev`, sorted by name.
    pub fn list(&self, repo: &RepoRef, rev: &Revision, path: &str) -> Result<Listing, Error> {
        let commit = self.resolve_commit(repo, rev)?;
        let Contents::Dir(mut items) = self.read_contents(repo, &commit, path)? else {
            return Err(Error::InvalidInput(format!("`{path}` is a file")));
        };
        let found = sort_and_cut(&mut items);
        let entries = items
            .into_iter()
            .map(|item| Entry {
                size: item.listed_size(),
                kind: entry_kind(item.kind()),
                name: item.name,
                path: item.path,
                sha: item.sha,
            })
            .collect();
        Ok(Listing {
            commit,
            entries,
            truncated: found > MAX_ENTRIES,
        })
    }

    /// The file at `path` at `rev`; a symlink is not followed.
    pub fn get_file(&self, repo: &RepoRef, rev: &Revision, path: &str) -> Result<File, Error> {
        let commit = self.resolve_commit(repo, rev)?;
        let Contents::Item(item) = self.read_contents(repo, &commit, path)? else {
            return Err(Error::InvalidInput(format!("`{path}` is a directory")));
        };
        let blob = match item.body() {
            Ok(Body::File(bytes)) => Blob::File(bytes),
            Ok(Body::Symlink(target)) => Blob::Symlink(target),
            Ok(Body::Submodule) => Blob::Submodule,
            Ok(Body::Dir) => return Err(Error::InvalidInput(format!("`{path}` is a directory"))),
            Err(BodyError::TooLarge(size)) => return Err(Error::TooLarge(size)),
            Err(BodyError::Malformed(what)) => return Err(Error::Internal(what)),
        };
        Ok(File {
            commit,
            sha: item.sha,
            size: item.size,
            blob,
        })
    }

    /// The full SHA of the commit `rev` names; `not-found` if it doesn't exist.
    fn resolve_commit(&self, repo: &RepoRef, rev: &Revision) -> Result<String, Error> {
        let repo = repo_path(repo);
        match rev {
            Revision::Branch(name) => {
                let branch: ApiBranch = self.call(
                    Method::Get,
                    format!("{repo}/branches/{}", url::encode_path(name)),
                    None,
                )?;
                Ok(branch.commit.id)
            }
            Revision::Tag(name) => {
                let tag: ApiTag = self.call(
                    Method::Get,
                    format!("{repo}/tags/{}", url::encode_path(name)),
                    None,
                )?;
                Ok(tag.commit.sha)
            }
            Revision::Commit(sha) => {
                let commit: ApiCommit = self.call(
                    Method::Get,
                    format!("{repo}/git/commits/{}", url::encode(sha)),
                    None,
                )?;
                Ok(commit.sha)
            }
        }
    }

    fn read_contents(&self, repo: &RepoRef, commit: &str, path: &str) -> Result<Contents, Error> {
        self.call(
            Method::Get,
            format!(
                "{}/contents{}?ref={}",
                repo_path(repo),
                contents_path(path),
                url::encode(commit)
            ),
            None,
        )
    }
}

fn entry_kind(kind: ItemKind) -> EntryKind {
    match kind {
        ItemKind::File => EntryKind::File,
        ItemKind::Dir => EntryKind::Dir,
        ItemKind::Symlink => EntryKind::Symlink,
        ItemKind::Submodule => EntryKind::Submodule,
    }
}

#[derive(Deserialize)]
struct ApiBranch {
    commit: ApiBranchCommit,
}

#[derive(Deserialize)]
struct ApiBranchCommit {
    id: String,
}

#[derive(Deserialize)]
struct ApiTag {
    commit: ApiTagCommit,
}

#[derive(Deserialize)]
struct ApiTagCommit {
    sha: String,
}

#[derive(Deserialize)]
struct ApiCommit {
    sha: String,
}

#[cfg(test)]
mod tests;
