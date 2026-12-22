//! Tests of the storage size queries (change `task-retention`, task 8.1, design D12): the sums
//! equal the inserted sizes, a blob shared by two tasks of one project counts once and one shared
//! by two projects counts in both, and every content table reports its on-disk size.

use df_core::{PersonaId, ProjectId, ProjectKey, TaskId};
use sqlx::PgPool;

use super::*;
use crate::blobs::sha256_hex;
use crate::tasks::create_task;
use crate::tasks::tests::{insert_run, new_task, seed_project_and_persona};

/// A seeded project with its persona.
struct Seeded {
    project: ProjectId,
    persona: PersonaId,
}

async fn seeded(pool: &PgPool, key: &str, persona_name: &str) -> Seeded {
    let key: ProjectKey = key.parse().unwrap();
    let (project, persona) = seed_project_and_persona(pool, &key, persona_name)
        .await
        .unwrap();
    Seeded { project, persona }
}

async fn task(pool: &PgPool, seeded: &Seeded) -> TaskId {
    create_task(pool, new_task(seeded.project, seeded.persona, Some("T")))
        .await
        .unwrap()
        .0
        .id
}

/// An artifact of `size` bytes on `task`, written through the seam (no `content`).
async fn artifact(pool: &PgPool, task: TaskId, name: &str, size: i64) {
    sqlx::query(
        "INSERT INTO task_artifacts (task_id, name, kind, mime_type, size, content, sha256)
         VALUES ($1, $2, 'text', 'text/markdown', $3, NULL, $4)",
    )
    .bind(task.as_uuid())
    .bind(name)
    .bind(size)
    .bind(sha256_hex(name.as_bytes()))
    .execute(pool)
    .await
    .unwrap();
}

/// A session snapshot of `size_bytes` on `task`, written through the seam (no `data`).
async fn session_state(pool: &PgPool, task: TaskId, size_bytes: i32) {
    let run = insert_run(pool, task).await;
    sqlx::query(
        "INSERT INTO task_session_states
             (task_id, run_id, harness_session_id, data, size_bytes, updated_at)
         VALUES ($1, $2, 's1', NULL, $3, now())",
    )
    .bind(task.as_uuid())
    .bind(run.as_uuid())
    .bind(size_bytes)
    .execute(pool)
    .await
    .unwrap();
}

/// A blob of `size` bytes that `tasks` refer to through `blob_refs`.
async fn blob(pool: &PgPool, size: usize, tasks: &[TaskId]) {
    let data = vec![0xAB; size];
    let sha256 = sha256_hex(&data);
    sqlx::query(
        "INSERT INTO blobs (sha256, mime_type, size, data)
         VALUES ($1, 'application/octet-stream', $2, $3)",
    )
    .bind(&sha256)
    .bind(i64::try_from(size).unwrap())
    .bind(&data)
    .execute(pool)
    .await
    .unwrap();
    for task in tasks {
        sqlx::query("INSERT INTO blob_refs (task_id, sha256) VALUES ($1, $2)")
            .bind(task.as_uuid())
            .bind(&sha256)
            .execute(pool)
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn sums_equal_the_inserted_sizes_per_kind_and_project() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df = seeded(&pool, "DF", "Linus").await;
    let zy = seeded(&pool, "ZY", "Ada").await;
    let (df1, df2, zy1) = (
        task(&pool, &df).await,
        task(&pool, &df).await,
        task(&pool, &zy).await,
    );
    artifact(&pool, df1, "a.md", 100).await;
    artifact(&pool, df2, "b.md", 200).await;
    artifact(&pool, zy1, "c.md", 50).await;
    session_state(&pool, df1, 1_000).await;
    session_state(&pool, zy1, 400).await;
    // A blob two tasks of one project share counts once, one shared by two projects counts in
    // both, and an unreferenced blob counts nowhere (D12).
    blob(&pool, 10, &[df1, df2]).await;
    blob(&pool, 20, &[df1, zy1]).await;
    blob(&pool, 30, &[]).await;

    let sizes = storage_sizes(&pool).await.unwrap();

    let found: Vec<(&str, &str, i64)> = sizes
        .iter()
        .map(|s| (s.kind.as_str(), s.project.as_str(), s.bytes))
        .collect();
    assert_eq!(
        found,
        [
            ("artifact", "DF", 300),
            ("artifact", "ZY", 50),
            ("session_snapshot", "DF", 1_000),
            ("session_snapshot", "ZY", 400),
            ("transcript_blob", "DF", 30),
            ("transcript_blob", "ZY", 20),
        ]
    );
}

#[tokio::test]
async fn no_stored_content_gives_no_sums() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    assert!(storage_sizes(&pool).await.unwrap().is_empty());
}

#[tokio::test]
async fn every_content_table_reports_its_on_disk_size() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;

    let tables = table_sizes(&pool).await.unwrap();

    let names: Vec<&str> = tables.iter().map(|t| t.table.as_str()).collect();
    assert_eq!(names, CONTENT_TABLES);
    assert!(
        tables.iter().all(|t| t.bytes > 0),
        "every content table occupies at least one page: {tables:?}"
    );
}
