//! Tests of the repository files a run's sidecars get (`specs/sidecar-services`, "Sidecar files
//! from the base branch" and "Sidecar file failures"; `specs/run-orchestration`, "Commit of the
//! sidecar files").

use super::*;
use crate::testing::Env;
use df_core::sidecar::{SidecarFile, SidecarFileEntry, SidecarSpec};
use df_core::testing::{ForgeCall, SandboxCall};
use df_core::{Revision, UserId};
use df_db::catalog::Actor;
use df_db::projects::sidecars;
use df_db::runs::{get_run, run_sidecars};

const TIP: &str = "a1b2c3d";

fn entry(path: &str) -> SidecarFileEntry {
    SidecarFileEntry {
        path: path.to_string(),
        mount: format!("/etc/{path}"),
        executable: false,
    }
}

/// An `Env` whose sidecar `dex` has the file entries `paths`, with `files` in the repository at
/// the tip of `main`.
async fn env_with(paths: &[&str], files: &[(&str, &[u8])]) -> Env {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    let principal = df_core::Principal::human(UserId::new(), "Jane Doe");
    let actor = Actor {
        principal: &principal,
        roles: &[],
    };
    let sidecar = SidecarSpec {
        files: paths.iter().map(|path| entry(path)).collect(),
        ..SidecarSpec::new("dex", "registry.example.org/dex:1")
    };
    sidecars::insert(&env.ctx.pool, actor, env.project_id, &sidecar)
        .await
        .unwrap();
    env.forge.set_repo_branch(&env.project_id, "main", TIP);
    commit(&env, TIP, files);
    env
}

fn commit(env: &Env, sha: &str, files: &[(&str, &[u8])]) {
    for (path, bytes) in files {
        env.forge.add_repo_file(&env.project_id, sha, path, bytes);
    }
}

async fn tick(env: &Env) {
    let mut provisions = JoinSet::new();
    Scheduler::new(env.ctx.clone())
        .tick(&mut provisions, Timestamp::now())
        .await
        .unwrap();
    while provisions.join_next().await.is_some() {}
}

async fn provision_again(env: &Env) {
    let mut background = JoinSet::new();
    let later = Timestamp::now() + SignedDuration::from_secs(3600);
    Scheduler::new(env.ctx.clone())
        .reprovision_stale(&mut background, later)
        .await;
    while background.join_next().await.is_some() {}
}

fn provisioned(env: &Env) -> Vec<Vec<SidecarFile>> {
    env.provider
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            SandboxCall::Provision(spec) => Some(spec.sidecar_files),
            _ => None,
        })
        .collect()
}

fn file(path: &str, entry: usize, bytes: &[u8]) -> SidecarFile {
    SidecarFile {
        sidecar: "dex".to_string(),
        entry,
        path: path.to_string(),
        bytes: bytes.to_vec(),
    }
}

async fn only_run(env: &Env) -> RunRow {
    let id: uuid::Uuid = sqlx::query_scalar("SELECT id FROM runs")
        .fetch_one(&env.ctx.pool)
        .await
        .unwrap();
    get_run(&env.ctx.pool, RunId::from_uuid(id))
        .await
        .unwrap()
        .unwrap()
}

async fn stored_commit(env: &Env) -> Option<String> {
    let run = only_run(env).await.id;
    run_sidecars(&env.ctx.pool, run).await.unwrap().files_commit
}

/// The run failed before its pod, with a reason holding every one of `parts`.
async fn assert_refused(env: &Env, parts: &[&str]) {
    assert!(provisioned(env).is_empty(), "no pod is created");
    let run = only_run(env).await;
    assert_eq!(run.outcome, Some(RunOutcome::ProvisioningFailed));
    for part in parts {
        assert!(run.detail.contains(part), "{part}: {}", run.detail);
    }
}

#[tokio::test]
async fn the_commit_of_the_base_branch_is_stored_and_the_files_are_read_at_it() {
    let env = env_with(&["dev/dex.yaml"], &[("dev/dex.yaml", b"issuer: x")]).await;
    tick(&env).await;

    assert_eq!(stored_commit(&env).await.as_deref(), Some(TIP));
    assert_eq!(provisioned(&env), [[file("", 0, b"issuer: x")]]);
    let reads: Vec<Revision> = env
        .forge
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            ForgeCall::ReadRepoFile { rev, .. } => Some(rev),
            _ => None,
        })
        .collect();
    assert_eq!(reads, [Revision::Commit(TIP.to_string())]);
}

#[tokio::test]
async fn a_directory_entry_keeps_the_paths_below_it() {
    let env = env_with(
        &["dev/dex.yaml", "dev/init"],
        &[
            ("dev/dex.yaml", b"d"),
            ("dev/init/01.sql", b"one"),
            ("dev/init/more/02.sh", b"two"),
        ],
    )
    .await;
    tick(&env).await;

    assert_eq!(
        provisioned(&env),
        [[
            file("", 0, b"d"),
            file("01.sql", 1, b"one"),
            file("more/02.sh", 1, b"two"),
        ]]
    );
}

#[tokio::test]
async fn without_file_entries_the_forge_is_not_asked() {
    let env = env_with(&[], &[]).await;
    tick(&env).await;

    assert_eq!(provisioned(&env), [Vec::<SidecarFile>::new()]);
    assert_eq!(stored_commit(&env).await, None);
    assert!(!env.forge.calls().iter().any(|call| matches!(
        call,
        ForgeCall::ListRepoDir { .. } | ForgeCall::ReadRepoFile { .. }
    )));
}

#[tokio::test]
async fn a_change_on_another_branch_does_not_reach_the_sidecar() {
    let env = env_with(&["dev/dex.yaml"], &[("dev/dex.yaml", b"base")]).await;
    env.forge
        .set_repo_branch(&env.project_id, "df/DF-1", "beef000");
    commit(&env, "beef000", &[("dev/dex.yaml", b"agent")]);
    tick(&env).await;

    assert_eq!(provisioned(&env), [[file("", 0, b"base")]]);
}

#[tokio::test]
async fn a_later_attempt_reads_the_files_of_the_stored_commit() {
    let env = env_with(&["dev/dex.yaml"], &[("dev/dex.yaml", b"first")]).await;
    env.provider
        .push_provision_result(Err(ProviderError::Unavailable("down".into())));
    tick(&env).await;
    commit(&env, "e4f5a6b", &[("dev/dex.yaml", b"second")]);
    env.forge
        .set_repo_branch(&env.project_id, "main", "e4f5a6b");
    env.provider.push_exists_result(Ok(false));
    provision_again(&env).await;

    let attempts = provisioned(&env);
    assert_eq!(attempts.len(), 2);
    assert_eq!(attempts[1], [file("", 0, b"first")]);
}

#[tokio::test]
async fn a_hidden_path_is_not_given_to_a_sidecar() {
    let env = env_with(&["secrets/dex.yaml"], &[("secrets/dex.yaml", b"s")]).await;
    sqlx::query(
        "INSERT INTO project_push_policies (project_id, protected_globs, protected_mode, \
         hidden_globs, secret_mode, size_mode, max_blob_bytes, linear_history) \
         VALUES ($1, '{}', 'reject', ARRAY['secrets/**'], 'approval', 'reject', 1024, false)",
    )
    .bind(env.project_id.as_uuid())
    .execute(&env.ctx.pool)
    .await
    .unwrap();
    tick(&env).await;

    assert_refused(&env, &["dex", "secrets/dex.yaml", "secrets/**"]).await;
}

#[tokio::test]
async fn a_missing_file_ends_the_run_before_its_pod() {
    let env = env_with(&["dev/dex.yaml"], &[("README.md", b"r")]).await;
    tick(&env).await;

    assert_refused(&env, &["sidecar dex", "dev/dex.yaml", "doesn't exist"]).await;
}

#[tokio::test]
async fn a_missing_file_ends_a_run_that_is_provisioned_again() {
    let env = env_with(&["dev/dex.yaml"], &[("README.md", b"r")]).await;
    let config = &env.ctx.config;
    start_queued_runs(
        &env.ctx.pool,
        START_BATCH,
        config.runs.max_concurrent,
        config.runs.max_concurrent_chats,
        &config.image_sources,
    )
    .await
    .unwrap();
    provision_again(&env).await;

    assert_refused(&env, &["dev/dex.yaml"]).await;
}

#[tokio::test]
async fn files_above_900_kib_are_refused() {
    let half = vec![b'x'; 512 * 1024];
    let env = env_with(&["a", "b"], &[("a", &half), ("b", &half)]).await;
    tick(&env).await;

    assert_refused(&env, &["sidecar dex", "b", "900 KiB"]).await;
}

#[tokio::test]
async fn more_than_200_files_are_refused() {
    let paths: Vec<String> = (0..201).map(|n| format!("init/{n}")).collect();
    let files: Vec<(&str, &[u8])> = paths.iter().map(|p| (p.as_str(), &b""[..])).collect();
    let env = env_with(&["init"], &files).await;
    tick(&env).await;

    assert_refused(&env, &["sidecar dex", "init", "200 files"]).await;
}

#[tokio::test]
async fn a_symlink_is_refused() {
    let env = env_with(&["init"], &[("init/a", b"a")]).await;
    env.forge
        .add_repo_symlink(&env.project_id, TIP, "init/link", "../secret");
    tick(&env).await;

    assert_refused(&env, &["sidecar dex", "init/link is a symlink"]).await;
}

#[tokio::test]
async fn a_symlink_as_the_entry_itself_is_refused() {
    let env = env_with(&["link"], &[("a", b"a")]).await;
    env.forge
        .add_repo_symlink(&env.project_id, TIP, "link", "a");
    tick(&env).await;

    assert_refused(&env, &["sidecar dex", "link is a symlink"]).await;
}

#[tokio::test]
async fn a_forge_that_cannot_be_reached_fails_the_run_and_the_task_is_resumed() {
    let env = env_with(&["dev/dex.yaml"], &[("dev/dex.yaml", b"d")]).await;
    env.forge.set_repo_reads_unreachable(&env.project_id);
    tick(&env).await;

    assert_refused(&env, &["sidecar dex", "dev/dex.yaml", "forge"]).await;
    let resumes: bool = sqlx::query_scalar("SELECT resume_at IS NOT NULL FROM tasks")
        .fetch_one(&env.ctx.pool)
        .await
        .unwrap();
    assert!(resumes);
}

#[tokio::test]
async fn a_forge_without_file_reading_is_named() {
    let env = env_with(&["dev/dex.yaml"], &[("dev/dex.yaml", b"d")]).await;
    env.forge.set_repo_reads_unsupported(&env.project_id);
    tick(&env).await;

    assert_refused(&env, &["sidecar dex", "not supported by this forge"]).await;
}
