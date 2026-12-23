//! Repository contents of [`FakeForgeClient`]: files by commit and path, branches and tags that
//! point at commits.

use std::collections::{BTreeMap, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};

use crate::ids::ProjectId;
use crate::seams::{
    IntegrationError, MAX_REPO_FILE_BYTES, MAX_REPO_LISTING_ENTRIES, RepoContent, RepoEntry,
    RepoEntryKind, RepoFile, RepoListing, Revision,
};

use super::FakeForgeClient;

/// The repository of one project: what each commit holds and where branches and tags point.
#[derive(Default)]
pub(super) struct FakeRepo {
    branches: HashMap<String, String>,
    tags: HashMap<String, String>,
    /// `(commit, path)` of every file, symlink and submodule; directories follow from the paths.
    nodes: BTreeMap<(String, String), RepoContent>,
    /// The project's plugin has no `contents` capability.
    unsupported: bool,
    /// The forge can't be reached.
    unreachable: bool,
}

impl FakeForgeClient {
    /// Makes the repository reads of the project fail with `Unsupported`, like a plugin without
    /// the `contents` capability.
    pub fn set_repo_reads_unsupported(&self, p: &ProjectId) {
        self.with_repo(p, |repo| repo.unsupported = true);
    }

    /// Makes the repository reads of the project fail like a forge that can't be reached.
    pub fn set_repo_reads_unreachable(&self, p: &ProjectId) {
        self.with_repo(p, |repo| repo.unreachable = true);
    }

    /// Makes branch `name` of the project's repository point at `commit`.
    pub fn set_repo_branch(&self, p: &ProjectId, name: &str, commit: &str) {
        self.with_repo(p, |repo| {
            repo.branches.insert(name.into(), commit.into());
        });
    }

    /// Makes tag `name` of the project's repository point at `commit`.
    pub fn set_repo_tag(&self, p: &ProjectId, name: &str, commit: &str) {
        self.with_repo(p, |repo| {
            repo.tags.insert(name.into(), commit.into());
        });
    }

    /// Adds a file at `path` to `commit` of the project's repository.
    pub fn add_repo_file(&self, p: &ProjectId, commit: &str, path: &str, bytes: &[u8]) {
        self.add_repo_node(p, commit, path, RepoContent::File(bytes.to_vec()));
    }

    /// Adds a symlink at `path` pointing at `target` to `commit` of the project's repository.
    pub fn add_repo_symlink(&self, p: &ProjectId, commit: &str, path: &str, target: &str) {
        self.add_repo_node(p, commit, path, RepoContent::Symlink(target.into()));
    }

    /// Adds a submodule at `path` to `commit` of the project's repository.
    pub fn add_repo_submodule(&self, p: &ProjectId, commit: &str, path: &str) {
        self.add_repo_node(p, commit, path, RepoContent::Submodule);
    }

    fn add_repo_node(&self, p: &ProjectId, commit: &str, path: &str, content: RepoContent) {
        self.with_repo(p, |repo| {
            repo.nodes.insert((commit.into(), path.into()), content);
        });
    }

    fn with_repo<R>(&self, p: &ProjectId, f: impl FnOnce(&mut FakeRepo) -> R) -> R {
        let mut state = self.state.lock().expect("lock poisoned");
        f(state.repos.entry(*p).or_default())
    }

    pub(super) fn list_repo(
        &self,
        p: &ProjectId,
        rev: &Revision,
        path: &str,
    ) -> Result<RepoListing, IntegrationError> {
        self.with_repo(p, |repo| repo.list(rev, path))
    }

    pub(super) fn read_repo(
        &self,
        p: &ProjectId,
        rev: &Revision,
        path: &str,
    ) -> Result<RepoFile, IntegrationError> {
        self.with_repo(p, |repo| repo.read(rev, path))
    }
}

fn digest(value: &impl Hash) -> String {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.into()
    } else {
        format!("{dir}/{name}")
    }
}

impl FakeRepo {
    fn resolve(&self, rev: &Revision) -> Result<String, IntegrationError> {
        if self.unsupported {
            return Err(IntegrationError::Unsupported(
                "the plugin has no `contents` capability".into(),
            ));
        }
        if self.unreachable {
            return Err(IntegrationError::Transport("connection refused".into()));
        }
        let found = match rev {
            Revision::Branch(name) => self.branches.get(name).cloned(),
            Revision::Tag(name) => self.tags.get(name).cloned(),
            Revision::Commit(sha) => self
                .nodes
                .keys()
                .any(|(commit, _)| commit == sha)
                .then(|| sha.clone()),
        };
        found.ok_or_else(|| IntegrationError::NotFound(format!("revision {rev:?}")))
    }

    /// The nodes of `commit` below `dir`, with their path relative to `dir`.
    fn below<'a>(
        &'a self,
        commit: &'a str,
        dir: &'a str,
    ) -> impl Iterator<Item = (&'a str, &'a RepoContent)> {
        self.nodes.iter().filter_map(move |((c, path), content)| {
            let relative = if dir.is_empty() {
                Some(path.as_str())
            } else {
                path.strip_prefix(dir)?.strip_prefix('/')
            };
            (c == commit).then_some((relative?, content))
        })
    }

    fn list(&self, rev: &Revision, path: &str) -> Result<RepoListing, IntegrationError> {
        let commit = self.resolve(rev)?;
        if self.nodes.contains_key(&(commit.clone(), path.to_string())) {
            return Err(IntegrationError::InvalidInput(format!(
                "`{path}` is a file"
            )));
        }
        // Name to (kind, size, sha); a directory's sha covers everything below it.
        let mut entries: BTreeMap<&str, RepoEntry> = BTreeMap::new();
        let mut dirs: BTreeMap<&str, Vec<(&str, &RepoContent)>> = BTreeMap::new();
        for (relative, content) in self.below(&commit, path) {
            match relative.split_once('/') {
                Some((dir, rest)) => dirs.entry(dir).or_default().push((rest, content)),
                None => {
                    entries.insert(relative, entry(&join(path, relative), relative, content));
                }
            }
        }
        if entries.is_empty() && dirs.is_empty() && !path.is_empty() {
            return Err(IntegrationError::NotFound(format!("path `{path}`")));
        }
        for (name, below) in dirs {
            entries.insert(
                name,
                RepoEntry {
                    name: name.into(),
                    path: join(path, name),
                    kind: RepoEntryKind::Dir,
                    size: None,
                    sha: digest(
                        &below
                            .iter()
                            .map(|(p, c)| (*p, digest(c)))
                            .collect::<Vec<_>>(),
                    ),
                },
            );
        }
        let mut entries: Vec<RepoEntry> = entries.into_values().collect();
        let truncated = entries.len() > MAX_REPO_LISTING_ENTRIES;
        entries.truncate(MAX_REPO_LISTING_ENTRIES);
        Ok(RepoListing {
            commit,
            entries,
            truncated,
        })
    }

    fn read(&self, rev: &Revision, path: &str) -> Result<RepoFile, IntegrationError> {
        let commit = self.resolve(rev)?;
        let Some(content) = self.nodes.get(&(commit.clone(), path.to_string())) else {
            let is_dir = path.is_empty() || self.below(&commit, path).next().is_some();
            return Err(if is_dir {
                IntegrationError::InvalidInput(format!("`{path}` is a directory"))
            } else {
                IntegrationError::NotFound(format!("path `{path}`"))
            });
        };
        let size = content_size(content);
        if size > MAX_REPO_FILE_BYTES {
            return Err(IntegrationError::TooLarge(size));
        }
        Ok(RepoFile {
            commit,
            sha: digest(content),
            size,
            content: content.clone(),
        })
    }
}

fn content_size(content: &RepoContent) -> u64 {
    match content {
        RepoContent::File(bytes) => bytes.len() as u64,
        RepoContent::Symlink(target) => target.len() as u64,
        RepoContent::Submodule => 0,
    }
}

fn entry(path: &str, name: &str, content: &RepoContent) -> RepoEntry {
    let kind = match content {
        RepoContent::File(_) => RepoEntryKind::File,
        RepoContent::Symlink(_) => RepoEntryKind::Symlink,
        RepoContent::Submodule => RepoEntryKind::Submodule,
    };
    RepoEntry {
        name: name.into(),
        path: path.into(),
        kind,
        size: (kind == RepoEntryKind::File).then(|| content_size(content)),
        sha: digest(content),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seams::ForgeClient;

    const MAIN: &str = "c1";

    fn forge() -> (FakeForgeClient, ProjectId) {
        let (forge, p) = (FakeForgeClient::new(), ProjectId::new());
        forge.set_repo_branch(&p, "main", MAIN);
        forge.add_repo_file(&p, MAIN, "README.md", b"hello");
        forge.add_repo_file(&p, MAIN, "src/main.rs", b"fn main() {}");
        forge.add_repo_symlink(&p, MAIN, "link", "../secret");
        forge.add_repo_submodule(&p, MAIN, "vendor");
        (forge, p)
    }

    fn main_branch() -> Revision {
        Revision::Branch("main".into())
    }

    #[tokio::test]
    async fn listing_the_root_names_direct_entries_and_their_commit() {
        let (forge, p) = forge();

        let listing = forge.list_repo_dir(&p, &main_branch(), "").await.unwrap();

        assert_eq!(listing.commit, MAIN);
        assert!(!listing.truncated);
        let entries: Vec<_> = listing
            .entries
            .iter()
            .map(|e| (e.name.as_str(), e.path.as_str(), e.kind, e.size))
            .collect();
        assert_eq!(
            entries,
            [
                ("README.md", "README.md", RepoEntryKind::File, Some(5)),
                ("link", "link", RepoEntryKind::Symlink, None),
                ("src", "src", RepoEntryKind::Dir, None),
                ("vendor", "vendor", RepoEntryKind::Submodule, None),
            ]
        );
    }

    #[tokio::test]
    async fn a_listing_of_a_subdirectory_has_repository_relative_paths() {
        let (forge, p) = forge();

        let listing = forge
            .list_repo_dir(&p, &main_branch(), "src")
            .await
            .unwrap();

        assert_eq!(listing.entries.len(), 1);
        assert_eq!(listing.entries[0].path, "src/main.rs");
    }

    #[tokio::test]
    async fn changed_content_changes_only_the_sha_of_that_entry() {
        let (forge, p) = forge();
        let before = forge.list_repo_dir(&p, &main_branch(), "").await.unwrap();
        forge.add_repo_file(&p, "c2", "README.md", b"changed");
        forge.add_repo_file(&p, "c2", "src/main.rs", b"fn main() {}");
        forge.add_repo_symlink(&p, "c2", "link", "../secret");
        forge.add_repo_submodule(&p, "c2", "vendor");

        let after = forge
            .list_repo_dir(&p, &Revision::Commit("c2".into()), "")
            .await
            .unwrap();

        let changed: Vec<_> = before
            .entries
            .iter()
            .zip(&after.entries)
            .filter(|(b, a)| b.sha != a.sha)
            .map(|(b, _)| b.name.as_str())
            .collect();
        assert_eq!(changed, ["README.md"]);
    }

    #[tokio::test]
    async fn a_listing_over_the_limit_is_cut_and_marked_truncated() {
        let (forge, p) = (FakeForgeClient::new(), ProjectId::new());
        forge.set_repo_branch(&p, "main", MAIN);
        for i in 0..=MAX_REPO_LISTING_ENTRIES {
            forge.add_repo_file(&p, MAIN, &format!("f{i:04}"), b"x");
        }

        let listing = forge.list_repo_dir(&p, &main_branch(), "").await.unwrap();

        assert_eq!(listing.entries.len(), MAX_REPO_LISTING_ENTRIES);
        assert!(listing.truncated);
    }

    #[tokio::test]
    async fn a_pinned_commit_keeps_its_content_when_the_branch_moves() {
        let (forge, p) = forge();
        forge.add_repo_file(&p, "c2", "README.md", b"newer");
        forge.set_repo_branch(&p, "main", "c2");

        let pinned = forge
            .read_repo_file(&p, &Revision::Commit(MAIN.into()), "README.md")
            .await
            .unwrap();
        let moved = forge
            .read_repo_file(&p, &main_branch(), "README.md")
            .await
            .unwrap();

        assert_eq!(pinned.content, RepoContent::File(b"hello".to_vec()));
        assert_eq!(
            (moved.commit.as_str(), moved.content),
            ("c2", RepoContent::File(b"newer".to_vec()))
        );
    }

    #[tokio::test]
    async fn reading_a_file_returns_bytes_size_and_blob_sha() {
        let (forge, p) = forge();

        let file = forge
            .read_repo_file(&p, &main_branch(), "README.md")
            .await
            .unwrap();
        let entry = forge
            .list_repo_dir(&p, &main_branch(), "")
            .await
            .unwrap()
            .entries[0]
            .clone();

        assert_eq!(file.content, RepoContent::File(b"hello".to_vec()));
        assert_eq!((file.size, file.commit.as_str()), (5, MAIN));
        assert_eq!(file.sha, entry.sha);
    }

    #[tokio::test]
    async fn reading_a_symlink_returns_its_target_and_a_submodule_a_marker() {
        let (forge, p) = forge();

        let link = forge
            .read_repo_file(&p, &main_branch(), "link")
            .await
            .unwrap();
        let sub = forge
            .read_repo_file(&p, &main_branch(), "vendor")
            .await
            .unwrap();

        assert_eq!(link.content, RepoContent::Symlink("../secret".into()));
        assert_eq!(sub.content, RepoContent::Submodule);
    }

    #[tokio::test]
    async fn a_file_over_one_mib_is_too_large_and_one_mib_is_not() {
        let (forge, p) = forge();
        let limit = usize::try_from(MAX_REPO_FILE_BYTES).unwrap();
        forge.add_repo_file(&p, MAIN, "at-limit", &vec![0; limit]);
        forge.add_repo_file(&p, MAIN, "over-limit", &vec![0; limit + 1]);

        let at = forge.read_repo_file(&p, &main_branch(), "at-limit").await;
        let over = forge.read_repo_file(&p, &main_branch(), "over-limit").await;

        assert_eq!(at.unwrap().size, MAX_REPO_FILE_BYTES);
        assert_eq!(
            over,
            Err(IntegrationError::TooLarge(MAX_REPO_FILE_BYTES + 1))
        );
    }

    #[tokio::test]
    async fn missing_paths_and_revisions_are_not_found() {
        let (forge, p) = forge();

        let file = forge.read_repo_file(&p, &main_branch(), "nope").await;
        let dir = forge.list_repo_dir(&p, &main_branch(), "nope").await;
        let branch = forge
            .read_repo_file(&p, &Revision::Branch("gone".into()), "README.md")
            .await;
        let commit = forge
            .list_repo_dir(&p, &Revision::Commit("deadbeef".into()), "")
            .await;

        for result in [
            file.map(drop),
            dir.map(drop),
            branch.map(drop),
            commit.map(drop),
        ] {
            assert!(
                matches!(result, Err(IntegrationError::NotFound(_))),
                "{result:?}"
            );
        }
    }

    #[tokio::test]
    async fn a_file_listed_or_a_directory_read_is_invalid_input() {
        let (forge, p) = forge();

        let listed = forge.list_repo_dir(&p, &main_branch(), "README.md").await;
        let read = forge.read_repo_file(&p, &main_branch(), "src").await;

        assert!(matches!(listed, Err(IntegrationError::InvalidInput(_))));
        assert!(matches!(read, Err(IntegrationError::InvalidInput(_))));
    }

    #[tokio::test]
    async fn a_tag_resolves_to_its_commit() {
        let (forge, p) = forge();
        forge.set_repo_tag(&p, "v1", MAIN);

        let file = forge
            .read_repo_file(&p, &Revision::Tag("v1".into()), "README.md")
            .await
            .unwrap();

        assert_eq!(file.commit, MAIN);
    }
}
