//! Tests of the build preparation against the fake forge (`specs/image-builds`).

use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use df_core::testing::FakeForgeClient;

use super::*;

const COMMIT: &str = "9e3d1aa0123456789abcdef0123456789abcdef0";

#[derive(Default)]
struct Beats(AtomicUsize);

#[async_trait]
impl Heartbeat for Beats {
    async fn beat(&self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

fn forge_with(files: &[(&str, &str)]) -> (FakeForgeClient, ProjectId) {
    let forge = FakeForgeClient::new();
    let project = ProjectId::new();
    forge.set_repo_branch(&project, "main", COMMIT);
    forge.add_repo_file(&project, COMMIT, "README.md", b"hello");
    for (path, content) in files {
        forge.add_repo_file(&project, COMMIT, path, content.as_bytes());
    }
    (forge, project)
}

async fn prepare(
    forge: &FakeForgeClient,
    project: ProjectId,
) -> Result<PreparedContext, PrepareFailure> {
    prepare_context(forge, project, "main", &Beats::default()).await
}

#[tokio::test]
async fn the_context_holds_the_files_relative_to_the_directory_and_a_hash_over_paths_and_blobs() {
    let (forge, project) = forge_with(&[
        (".dark-factory/Containerfile", "FROM debian:12\n"),
        (".dark-factory/scripts/setup.sh", "echo hi\n"),
    ]);

    let context = prepare(&forge, project).await.unwrap();

    assert_eq!(context.commit, COMMIT);
    let paths: Vec<&str> = context.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["Containerfile", "scripts/setup.sh"]);
    assert_eq!(context.files[1].bytes, b"echo hi\n");
    assert_eq!(context.context_hash.len(), 64);
}

#[tokio::test]
async fn a_forge_call_after_each_step_signals_that_the_worker_lives() {
    let (forge, project) = forge_with(&[(".dark-factory/Containerfile", "FROM x\n")]);
    let beats = Beats::default();

    prepare_context(&forge, project, "main", &beats)
        .await
        .unwrap();

    // The root listing, the directory listing and one file read.
    assert_eq!(beats.0.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn a_changed_file_changes_the_hash_and_equal_files_keep_it() {
    let (before, project) =
        forge_with(&[(".dark-factory/Containerfile", "RUN pip install a==1\n")]);
    let (same, same_project) =
        forge_with(&[(".dark-factory/Containerfile", "RUN pip install a==1\n")]);
    let (changed, changed_project) =
        forge_with(&[(".dark-factory/Containerfile", "RUN pip install a==2\n")]);

    let first = prepare(&before, project).await.unwrap().context_hash;
    let again = prepare(&same, same_project).await.unwrap().context_hash;
    let second = prepare(&changed, changed_project)
        .await
        .unwrap()
        .context_hash;

    assert_eq!(first, again);
    assert_ne!(first, second);
}

#[tokio::test]
async fn a_renamed_file_changes_the_hash() {
    let (a, pa) = forge_with(&[
        (".dark-factory/Containerfile", "FROM x\n"),
        (".dark-factory/a.sh", "echo\n"),
    ]);
    let (b, pb) = forge_with(&[
        (".dark-factory/Containerfile", "FROM x\n"),
        (".dark-factory/b.sh", "echo\n"),
    ]);

    assert_ne!(
        prepare(&a, pa).await.unwrap().context_hash,
        prepare(&b, pb).await.unwrap().context_hash
    );
}

#[tokio::test]
async fn a_missing_containerfile_fails_naming_the_short_commit() {
    let (forge, project) = forge_with(&[(".dark-factory/config.toml", "x")]);

    let failure = prepare(&forge, project).await.unwrap_err();

    assert_eq!(
        failure.reason,
        ".dark-factory/Containerfile is missing at commit 9e3d1aa."
    );
    assert_eq!(failure.commit.as_deref(), Some(COMMIT));
}

#[tokio::test]
async fn a_missing_directory_is_a_missing_containerfile() {
    let (forge, project) = forge_with(&[]);

    let failure = prepare(&forge, project).await.unwrap_err();

    assert_eq!(
        failure.reason,
        ".dark-factory/Containerfile is missing at commit 9e3d1aa."
    );
}

#[tokio::test]
async fn a_symlink_in_the_context_fails_naming_its_path() {
    let (forge, project) = forge_with(&[(".dark-factory/Containerfile", "FROM x\n")]);
    forge.add_repo_symlink(&project, COMMIT, ".dark-factory/link", "/etc/passwd");

    let failure = prepare(&forge, project).await.unwrap_err();

    assert!(
        failure.reason.contains(".dark-factory/link is a symlink"),
        "{failure:?}"
    );
}

#[tokio::test]
async fn a_submodule_in_the_context_fails_naming_its_path() {
    let (forge, project) = forge_with(&[(".dark-factory/Containerfile", "FROM x\n")]);
    forge.add_repo_submodule(&project, COMMIT, ".dark-factory/vendor");

    let failure = prepare(&forge, project).await.unwrap_err();

    assert!(
        failure
            .reason
            .contains(".dark-factory/vendor is a submodule"),
        "{failure:?}"
    );
}

#[tokio::test]
async fn a_context_over_900_kib_fails_naming_the_limit() {
    let (forge, project) = forge_with(&[(".dark-factory/Containerfile", "FROM x\n")]);
    for n in 0..3 {
        forge.add_repo_file(
            &project,
            COMMIT,
            &format!(".dark-factory/blob{n}.bin"),
            &vec![0_u8; 700 * 1024],
        );
    }

    let failure = prepare(&forge, project).await.unwrap_err();

    assert!(failure.reason.contains("900 KiB"), "{failure:?}");
    assert_eq!(failure.commit.as_deref(), Some(COMMIT));
}

#[tokio::test]
async fn a_context_with_more_than_200_entries_fails() {
    let (forge, project) = forge_with(&[(".dark-factory/Containerfile", "FROM x\n")]);
    for n in 0..200 {
        forge.add_repo_file(&project, COMMIT, &format!(".dark-factory/f{n}"), b"x");
    }

    let failure = prepare(&forge, project).await.unwrap_err();

    assert!(
        failure.reason.contains("more than 200 entries"),
        "{failure:?}"
    );
}

#[tokio::test]
async fn a_forge_without_repository_reads_fails_with_that_reason() {
    let (forge, project) = forge_with(&[(".dark-factory/Containerfile", "FROM x\n")]);
    forge.set_repo_reads_unsupported(&project);

    let failure = prepare(&forge, project).await.unwrap_err();

    assert!(
        failure
            .reason
            .starts_with("The forge of this project does not support repository reads"),
        "{failure:?}"
    );
    assert_eq!(failure.commit, None);
}

#[tokio::test]
async fn a_missing_base_branch_fails_naming_it() {
    let (forge, project) = forge_with(&[]);

    let failure = prepare_context(&forge, project, "develop", &Beats::default())
        .await
        .unwrap_err();

    assert_eq!(failure.reason, "The base branch develop does not exist.");
}

#[test]
fn the_image_name_carries_the_lower_case_key_the_hash_and_the_build_number() {
    assert_eq!(
        image_ref("registry.example.org/df", "DF", "ab12", 5),
        "registry.example.org/df/df:ab12-5"
    );
}
