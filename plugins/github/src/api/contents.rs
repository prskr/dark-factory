//! `contents.list` and `contents.get-file` through the contents API at a resolved commit.

use serde::Deserialize;

use crate::darkfactory::integrations::types::{Error, RepoRef};
use crate::exports::darkfactory::integrations::contents::{
    Blob, Entry, EntryKind, File, Listing, Revision,
};
use forge_common::contents::{
    Body, BodyError, Contents, Item, ItemKind, MAX_ENTRIES, MAX_FILE_BYTES, check_file_bytes,
    contents_path, decode_base64, sort_and_cut,
};
use forge_common::log::Log;
use forge_common::url;

use super::ci::unknown_ref_not_found;
use super::{Clock, GitHub, Method, Transport, repo_path};

/// The response of the contents API with the files' base64 content inline, and a directory as an
/// object.
const OBJECT_ACCEPT: &str = "application/vnd.github.object+json";

/// The raw bytes of a file, for a file above the inline limit of the object media type.
const RAW_ACCEPT: &str = "application/vnd.github.raw";

/// The commit's SHA as plain text, nothing else.
const SHA_ACCEPT: &str = "application/vnd.github.sha";

impl<T: Transport, C: Clock, L: Log> GitHub<T, C, L> {
    /// The entries of directory `path` (empty: the root) at `rev`, sorted by name. GitHub returns
    /// at most 1,000 entries without saying more exist, so exactly that many count as truncated.
    pub fn list(&self, repo: &RepoRef, rev: &Revision, path: &str) -> Result<Listing, Error> {
        let commit = self.resolve_commit(repo, rev)?;
        let Contents::Dir(mut items) =
            self.read_contents(repo, &commit, path, super::DEFAULT_ACCEPT)?
        else {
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
            truncated: found >= MAX_ENTRIES,
        })
    }

    /// The file at `path` at `rev`; a symlink is not followed.
    pub fn get_file(&self, repo: &RepoRef, rev: &Revision, path: &str) -> Result<File, Error> {
        let commit = self.resolve_commit(repo, rev)?;
        let Contents::Item(item) = self.read_contents(repo, &commit, path, OBJECT_ACCEPT)? else {
            return Err(Error::InvalidInput(format!("`{path}` is a directory")));
        };
        // GitHub follows a symlink to a file and describes the file it points at.
        if !same_path(&item.path, path) {
            return self.symlink(repo, &commit, path, &item.path);
        }
        if lacks_inline_content(&item) {
            let bytes = self.read_raw(repo, &commit, path)?;
            check_file_bytes(path, bytes.len(), item.size).map_err(body_error)?;
            return Ok(File {
                commit,
                sha: item.sha,
                size: item.size,
                blob: Blob::File(bytes),
            });
        }
        let blob = match item.body().map_err(body_error)? {
            Body::File(bytes) => Blob::File(bytes),
            Body::Symlink(target) => Blob::Symlink(target),
            Body::Submodule => Blob::Submodule,
            Body::Dir => return Err(Error::InvalidInput(format!("`{path}` is a directory"))),
        };
        Ok(File {
            commit,
            sha: item.sha,
            size: item.size,
            blob,
        })
    }

    /// The symlink at `path`, whose target `followed` GitHub described instead: found in the
    /// parent directory, its target is the text of its blob.
    fn symlink(
        &self,
        repo: &RepoRef,
        commit: &str,
        path: &str,
        followed: &str,
    ) -> Result<File, Error> {
        let mismatch = || {
            Error::Internal(format!(
                "GitHub answered a read of `{path}` with `{followed}`, which is not a symlink target"
            ))
        };
        let (parent, name) = path.rsplit_once('/').unwrap_or(("", path));
        let Contents::Dir(siblings) =
            self.read_contents(repo, commit, parent, super::DEFAULT_ACCEPT)?
        else {
            return Err(mismatch());
        };
        let link = siblings
            .into_iter()
            .find(|item| item.name == name && item.kind() == ItemKind::Symlink)
            .ok_or_else(mismatch)?;
        let blob: ApiBlob = self.rest(
            Method::Get,
            &format!("{}/git/blobs/{}", repo_path(repo), url::encode(&link.sha)),
            None,
        )?;
        let target = decode_base64(&blob.content).ok_or_else(|| {
            Error::Internal(format!("the blob of symlink `{path}` is not base64"))
        })?;
        let target = String::from_utf8_lossy(&target).into_owned();
        Ok(File {
            commit: commit.to_string(),
            sha: link.sha,
            size: target.len() as u64,
            blob: Blob::Symlink(target),
        })
    }

    /// The full SHA of the commit `rev` names; `not-found` if it doesn't exist.
    fn resolve_commit(&self, repo: &RepoRef, rev: &Revision) -> Result<String, Error> {
        let git_ref = match rev {
            Revision::Branch(name) => format!("heads/{}", url::encode_path(name)),
            Revision::Tag(name) => format!("tags/{}", url::encode_path(name)),
            Revision::Commit(sha) => url::encode(sha),
        };
        let response = self
            .rest_response(
                Method::Get,
                &format!("{}/commits/{git_ref}", repo_path(repo)),
                None,
                SHA_ACCEPT,
            )
            .map_err(|failure| unknown_ref_not_found(failure.error))?;
        Ok(String::from_utf8_lossy(&response.body).trim().to_string())
    }

    fn read_contents(
        &self,
        repo: &RepoRef,
        commit: &str,
        path: &str,
        accept: &str,
    ) -> Result<Contents, Error> {
        let response = self
            .rest_response(Method::Get, &contents_url(repo, commit, path), None, accept)
            .map_err(|failure| failure.error)?;
        serde_json::from_slice(&response.body)
            .map_err(|e| Error::Internal(format!("unexpected GitHub response: {e}")))
    }

    /// The bytes of the file at `path`, for a file GitHub sends no inline content for.
    fn read_raw(&self, repo: &RepoRef, commit: &str, path: &str) -> Result<Vec<u8>, Error> {
        self.rest_response(
            Method::Get,
            &contents_url(repo, commit, path),
            None,
            RAW_ACCEPT,
        )
        .map(|response| response.body)
        .map_err(|failure| failure.error)
    }
}

fn contents_url(repo: &RepoRef, commit: &str, path: &str) -> String {
    format!(
        "{}/contents{}?ref={}",
        repo_path(repo),
        contents_path(path),
        url::encode(commit)
    )
}

fn body_error(error: BodyError) -> Error {
    match error {
        BodyError::TooLarge(size) => Error::TooLarge(size),
        BodyError::Malformed(what) => Error::Internal(what),
    }
}

/// A file of at most 1 MiB whose response carries no content, as GitHub answers for files above
/// its inline limit.
fn lacks_inline_content(item: &Item) -> bool {
    item.kind() == ItemKind::File
        && item.size > 0
        && item.size <= MAX_FILE_BYTES
        && item.content.as_deref().is_none_or(str::is_empty)
}

/// Whether the `path` of a response is the `requested` one, which may differ in a trailing `/`
/// and in percent-encoding.
fn same_path(response: &str, requested: &str) -> bool {
    let response = response.trim_end_matches('/');
    let requested = requested.trim_end_matches('/');
    response == requested || url::decode(response) == requested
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
struct ApiBlob {
    content: String,
}

#[cfg(test)]
mod tests;
