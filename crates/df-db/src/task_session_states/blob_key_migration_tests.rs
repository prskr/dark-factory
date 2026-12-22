//! Tests of the migration `20261222000003_session_state_blob_keys` (change `task-retention`,
//! design D13, expand step): every existing archive is copied into `stored_blobs` under a fresh
//! key and the row gets that key; `data` stays in place for the replicas of the previous release.

use sqlx::PgPool;

use super::*;
use crate::tasks::tests::seed_project_and_persona;

/// A database at the schema before the migration, with a read-only chat, its run and a stored
/// session state of the previous release (the archive in `data`, no blob key).
async fn before_the_migration() -> (PgPool, TaskId) {
    let pool = df_test_postgres::empty_pool().await;
    let versions: Vec<_> = crate::MIGRATOR.iter().collect();
    let at = versions
        .iter()
        .position(|m| m.description.contains("session state blob keys"))
        .expect("the session state blob keys migration exists");
    crate::MIGRATOR
        .run_to(versions[at - 1].version, &pool)
        .await
        .unwrap();
    let (project, persona) = seed_project_and_persona(&pool, &"DF".parse().unwrap(), "Grace")
        .await
        .unwrap();
    let chat = TaskId::new();
    sqlx::query(
        "INSERT INTO tasks (id, project_id, number, key, title, title_source, persona_id,\n         created_by, kind, status, branch, read_only_workspace, updated_at)\n         VALUES ($1, $2, 1, 'DF-1-CHAT', 'Chat', 'user', $3,\n                 '{\"kind\":\"system\",\"reason\":\"test\"}', 'chat', 'waiting', '', true, now())",
    )
    .bind(chat.as_uuid())
    .bind(project.as_uuid())
    .bind(persona.as_uuid())
    .execute(&pool)
    .await
    .unwrap();
    let run = RunId::new();
    sqlx::query("INSERT INTO runs (id, task_id, number) VALUES ($1, $2, 1)")
        .bind(run.as_uuid())
        .bind(chat.as_uuid())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO task_session_states (task_id, run_id, harness_session_id, data, size_bytes, updated_at)\n         VALUES ($1, $2, 'session-1', $3, 7, now())",
    )
    .bind(chat.as_uuid())
    .bind(run.as_uuid())
    .bind(&b"archive"[..])
    .execute(&pool)
    .await
    .unwrap();
    (pool, chat)
}

#[tokio::test]
async fn the_migration_copies_every_archive_into_stored_blobs_and_sets_its_key() {
    let (pool, task) = before_the_migration().await;

    crate::MIGRATOR.run(&pool).await.unwrap();

    let (blob_key, kept): (Option<String>, Option<Vec<u8>>) =
        sqlx::query_as("SELECT blob_key, data FROM task_session_states WHERE task_id = $1")
            .bind(task.as_uuid())
            .fetch_one(&pool)
            .await
            .unwrap();
    let key = blob_key.expect("the migration sets a blob_key");
    assert!(kept.is_some(), "data stays for the previous release");
    assert!(
        key.starts_with(&format!("tasks/{task}/session-state/")),
        "the key scheme of BlobKey::session_state: {key}"
    );
    let stored: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT data FROM stored_blobs WHERE key = $1")
            .bind(&key)
            .fetch_optional(&pool)
            .await
            .unwrap();
    assert_eq!(stored.as_deref(), Some(&b"archive"[..]));

    // The read path serves the backfilled row through the seam (the key parses).
    let state = for_assign(&pool, task, 2)
        .await
        .unwrap()
        .expect("the state");
    assert_eq!(state.data, b"archive");
    assert_eq!(state.harness_session_id, "session-1");
}
