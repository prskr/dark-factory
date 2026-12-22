//! Tests of the migration `20261222000002_artifact_blob_keys` (change `task-retention`, design
//! D13, expand step): every existing content is copied into `stored_blobs` under a fresh key and
//! the row gets that key; `content` stays in place for the replicas of the previous release.

use sqlx::PgPool;

use super::*;
use crate::tasks::tests::seed_project_and_persona;

/// A database at the schema before the migration, with project `DF`, persona "Linus" and a task.
async fn before_the_migration() -> (PgPool, TaskId) {
    let pool = df_test_postgres::empty_pool().await;
    let versions: Vec<_> = crate::MIGRATOR.iter().collect();
    let at = versions
        .iter()
        .position(|m| m.description.contains("artifact blob keys"))
        .expect("the artifact blob keys migration exists");
    crate::MIGRATOR
        .run_to(versions[at - 1].version, &pool)
        .await
        .unwrap();
    let (project, persona) = seed_project_and_persona(&pool, &"DF".parse().unwrap(), "Linus")
        .await
        .unwrap();
    let task = TaskId::new();
    sqlx::query(
        "INSERT INTO tasks (id, project_id, number, key, title, title_source, persona_id,\n         created_by, status, updated_at)\n         VALUES ($1, $2, 1, 'DF-1', 'T', 'user', $3,\n                 '{\"kind\":\"system\",\"reason\":\"test\"}', 'completed', now())",
    )
    .bind(task.as_uuid())
    .bind(project.as_uuid())
    .bind(persona.as_uuid())
    .execute(&pool)
    .await
    .unwrap();
    (pool, task)
}

/// An artifact row of the previous release: content in the row, no blob key.
async fn insert_artifact(pool: &PgPool, task: TaskId, name: &str, content: &[u8]) {
    sqlx::query(
        "INSERT INTO task_artifacts (task_id, name, kind, mime_type, size, content, sha256)\n         VALUES ($1, $2, 'text', 'text/markdown', $3, $4, $5)",
    )
    .bind(task.as_uuid())
    .bind(name)
    .bind(i64::try_from(content.len()).unwrap())
    .bind(content)
    .bind(sha256_hex(content))
    .execute(pool)
    .await
    .unwrap();
}

#[tokio::test]
async fn the_migration_copies_every_content_into_stored_blobs_and_sets_its_key() {
    let (pool, task) = before_the_migration().await;
    insert_artifact(&pool, task, "findings.md", b"# Findings").await;
    insert_artifact(&pool, task, "raw.md", b"raw").await;

    crate::MIGRATOR.run(&pool).await.unwrap();

    for (name, content) in [("findings.md", &b"# Findings"[..]), ("raw.md", b"raw")] {
        let (blob_key, kept): (Option<String>, Option<Vec<u8>>) = sqlx::query_as(
            "SELECT blob_key, content FROM task_artifacts WHERE task_id = $1 AND name = $2",
        )
        .bind(task.as_uuid())
        .bind(name)
        .fetch_one(&pool)
        .await
        .unwrap();
        let key = blob_key.expect("the migration sets a blob_key");
        assert!(kept.is_some(), "content stays for the previous release");
        assert!(
            key.starts_with(&format!("tasks/{task}/artifacts/{name}/")),
            "the key scheme of BlobKey::artifact: {key}"
        );
        let stored: Option<Vec<u8>> =
            sqlx::query_scalar("SELECT data FROM stored_blobs WHERE key = $1")
                .bind(&key)
                .fetch_optional(&pool)
                .await
                .unwrap();
        assert_eq!(stored.as_deref(), Some(content));

        // The read path serves the backfilled row through the seam (the key parses).
        let read = read_artifact_content(&pool, task, name)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(read.content, content);
    }
}
