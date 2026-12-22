//! Tests of the migration `20261221000001_task_retention` (change `task-retention`, design D1,
//! D3, D6): the backfill of `tasks.closed_at` and of `blob_refs` on a seeded database, the new
//! tables and the new checks.

use df_core::{PersonaId, ProjectId, RunId, TaskId};
use sqlx::PgPool;

use super::*;

/// A database at the schema before the migration, with project `DF` and persona "Linus".
async fn before_the_migration() -> (PgPool, ProjectId, PersonaId) {
    let pool = df_test_postgres::empty_pool().await;
    let versions: Vec<_> = crate::MIGRATOR.iter().collect();
    let at = versions
        .iter()
        .position(|m| m.description.contains("task retention"))
        .expect("the task retention migration exists");
    crate::MIGRATOR
        .run_to(versions[at - 1].version, &pool)
        .await
        .unwrap();
    let (project, persona) = seed_project_and_persona(&pool, &"DF".parse().unwrap(), "Linus")
        .await
        .unwrap();
    (pool, project, persona)
}

/// A task of kind `task` in `status`, last updated at `updated_at`.
async fn insert_task(
    pool: &PgPool,
    project: ProjectId,
    persona: PersonaId,
    number: i64,
    key: &str,
    status: &str,
    updated_at: &str,
) -> TaskId {
    let id = TaskId::new();
    sqlx::query(
        "INSERT INTO tasks (id, project_id, number, key, title, title_source, persona_id,\n         created_by, status, updated_at)\n         VALUES ($1, $2, $3, $4, 'T', 'user', $5,\n                 '{\"kind\":\"system\",\"reason\":\"test\"}', $6, $7::timestamptz)",
    )
    .bind(id.as_uuid())
    .bind(project.as_uuid())
    .bind(number)
    .bind(key)
    .bind(persona.as_uuid())
    .bind(status)
    .bind(updated_at)
    .execute(pool)
    .await
    .unwrap();
    id
}

/// An archived chat (read-only, no branch), archived at `archived_at`.
async fn insert_archived_chat(
    pool: &PgPool,
    project: ProjectId,
    persona: PersonaId,
    archived_at: &str,
) -> TaskId {
    let id = TaskId::new();
    sqlx::query(
        "INSERT INTO tasks (id, project_id, number, key, title, title_source, persona_id,\n         created_by, kind, status, branch, read_only_workspace, archived_at, archived_by)\n         VALUES ($1, $2, 90, 'DF-90-CHAT', 'Chat', 'user', $3,\n                 '{\"kind\":\"system\",\"reason\":\"test\"}', 'chat', 'waiting', '', true,\n                 $4::timestamptz, '{\"kind\":\"system\",\"reason\":\"test\"}')",
    )
    .bind(id.as_uuid())
    .bind(project.as_uuid())
    .bind(persona.as_uuid())
    .bind(archived_at)
    .execute(pool)
    .await
    .unwrap();
    id
}

/// A run of `task` in `state`, ended at `ended_at` when given.
async fn insert_run(pool: &PgPool, task: TaskId, state: &str, ended_at: Option<&str>) -> RunId {
    let id = RunId::new();
    sqlx::query(
        "INSERT INTO runs (id, task_id, number, state, ended_at)\n         VALUES ($1, $2, 1, $3, $4::timestamptz)",
    )
    .bind(id.as_uuid())
    .bind(task.as_uuid())
    .bind(state)
    .bind(ended_at)
    .execute(pool)
    .await
    .unwrap();
    id
}

async fn insert_blob(pool: &PgPool, sha256: &str) {
    sqlx::query(
        "INSERT INTO blobs (sha256, mime_type, size, data) VALUES ($1, 'image/png', 4, $2)",
    )
    .bind(sha256)
    .bind(&b"\x89PNG"[..])
    .execute(pool)
    .await
    .unwrap();
}

/// A transcript item of `run` whose payload refers to `sha256` (any nesting: the backfill
/// searches `$.**.sha256`).
async fn insert_item_with_blob(pool: &PgPool, task: TaskId, run: RunId, seq: i64, sha256: &str) {
    let payload = serde_json::json!({
        "agentMessage": { "content": [{ "image": { "source": { "sha256": sha256 } } }] }
    });
    sqlx::query(
        "INSERT INTO transcript_items (task_id, run_id, revision, kind, state, turn_id,\n         first_seq, schema_version, occurred_at, updated_at, payload)\n         VALUES ($1, $2, 1, 'agent_message', 'complete', 't1', $3, 1, now(), now(), $4)",
    )
    .bind(task.as_uuid())
    .bind(run.as_uuid())
    .bind(seq)
    .bind(payload)
    .execute(pool)
    .await
    .unwrap();
}

/// A stored tool result of `run` that refers to `sha256`.
async fn insert_tool_result_with_blob(pool: &PgPool, run: RunId, sha256: &str) {
    let result = serde_json::json!({ "content": [{ "image": { "sha256": sha256 } }] });
    sqlx::query(
        "INSERT INTO tool_calls (call_id, run_id, tool_name, arguments, result)\n         VALUES (gen_random_uuid(), $1, 'read', '{}'::jsonb, $2)",
    )
    .bind(run.as_uuid())
    .bind(result)
    .execute(pool)
    .await
    .unwrap();
}

async fn closed_at(pool: &PgPool, key: &str) -> Option<Timestamp> {
    sqlx::query_scalar::<_, Option<jiff_sqlx::Timestamp>>(
        "SELECT closed_at FROM tasks WHERE key = $1",
    )
    .bind(key)
    .fetch_one(pool)
    .await
    .unwrap()
    .map(Into::into)
}

fn at(text: &str) -> Timestamp {
    text.parse().unwrap()
}

/// The name of the constraint that rejected `result`, `None` if it succeeded.
fn violated(result: Result<sqlx::postgres::PgQueryResult, sqlx::Error>) -> Option<String> {
    let error = result.err()?;
    error
        .as_database_error()
        .and_then(|e| e.constraint().map(str::to_owned))
}

/// Runs `sql` with the task id as `$1`.
async fn update_task(
    pool: &PgPool,
    task: TaskId,
    sql: &'static str,
) -> Result<sqlx::postgres::PgQueryResult, sqlx::Error> {
    sqlx::query(sql).bind(task.as_uuid()).execute(pool).await
}

// Scenario "Closed time" (`task-retention`), the backfill side: a task counts from the later of
// its `updated_at` and its last run's `ended_at`, a chat from `archived_at`, an open task not at
// all.
#[tokio::test]
async fn the_migration_backfills_closed_at() {
    let (pool, project, persona) = before_the_migration().await;
    let completed = insert_task(
        &pool,
        project,
        persona,
        1,
        "DF-1",
        "completed",
        "2026-12-01 10:00:00+00",
    )
    .await;
    insert_run(
        &pool,
        completed,
        "succeeded",
        Some("2026-12-05 10:00:00+00"),
    )
    .await;
    let failed = insert_task(
        &pool,
        project,
        persona,
        2,
        "DF-2",
        "failed",
        "2026-12-10 10:00:00+00",
    )
    .await;
    insert_run(&pool, failed, "failed", Some("2026-11-20 10:00:00+00")).await;
    insert_task(
        &pool,
        project,
        persona,
        3,
        "DF-3",
        "running",
        "2026-12-01 10:00:00+00",
    )
    .await;
    insert_archived_chat(&pool, project, persona, "2026-12-03 10:00:00+00").await;

    crate::MIGRATOR.run(&pool).await.unwrap();

    // The later of `updated_at` and the last run's `ended_at`.
    assert_eq!(
        closed_at(&pool, "DF-1").await,
        Some(at("2026-12-05T10:00:00Z"))
    );
    assert_eq!(
        closed_at(&pool, "DF-2").await,
        Some(at("2026-12-10T10:00:00Z"))
    );
    // An open task has no closed time.
    assert_eq!(closed_at(&pool, "DF-3").await, None);
    // A chat counts from its archive.
    assert_eq!(
        closed_at(&pool, "DF-90-CHAT").await,
        Some(at("2026-12-03T10:00:00Z"))
    );
}

// Design D6: the backfill joins the payload hashes to existing blobs; a hash without a blob row
// is skipped and counted in a notice, and does not fail the migration.
#[tokio::test]
async fn the_migration_backfills_blob_refs_and_skips_hashes_without_a_blob() {
    let (pool, project, persona) = before_the_migration().await;
    let task = insert_task(
        &pool,
        project,
        persona,
        1,
        "DF-1",
        "completed",
        "2026-12-01 10:00:00+00",
    )
    .await;
    let run = insert_run(&pool, task, "succeeded", Some("2026-12-01 11:00:00+00")).await;
    let other = insert_task(
        &pool,
        project,
        persona,
        2,
        "DF-2",
        "completed",
        "2026-12-01 10:00:00+00",
    )
    .await;
    let other_run = insert_run(&pool, other, "succeeded", Some("2026-12-01 11:00:00+00")).await;
    let existing = "ab".repeat(32);
    let from_tool_result = "cd".repeat(32);
    let missing = "ef".repeat(32);
    insert_blob(&pool, &existing).await;
    insert_blob(&pool, &from_tool_result).await;
    insert_item_with_blob(&pool, task, run, 1, &existing).await;
    insert_item_with_blob(&pool, task, run, 2, &missing).await;
    insert_tool_result_with_blob(&pool, run, &from_tool_result).await;
    // The same blob used by a second task gets a reference of its own.
    insert_item_with_blob(&pool, other, other_run, 1, &existing).await;

    crate::MIGRATOR.run(&pool).await.unwrap();

    let refs: Vec<(String, String)> = sqlx::query_as(
        "SELECT t.key, r.sha256 FROM blob_refs r JOIN tasks t ON t.id = r.task_id ORDER BY t.key, r.sha256",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        refs,
        vec![
            ("DF-1".to_owned(), existing.clone()),
            ("DF-1".to_owned(), from_tool_result.clone()),
            ("DF-2".to_owned(), existing.clone()),
        ]
    );
}

// Design D3: the one-row table of the instance period starts off, without a change time.
#[tokio::test]
async fn the_migration_seeds_the_instance_retention_row() {
    let (pool, _, _) = before_the_migration().await;

    crate::MIGRATOR.run(&pool).await.unwrap();

    let row: (i32, Option<jiff_sqlx::Timestamp>) =
        sqlx::query_as("SELECT delete_after_days, changed_at FROM instance_retention")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(row.0, 0);
    assert_eq!(row.1, None);
    let tables: Vec<Option<String>> = sqlx::query_scalar(
        "SELECT to_regclass(t)::text FROM (VALUES ('model_usage_totals'), ('task_export_leases'), ('blob_refs')) AS v(t)",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        tables,
        vec![
            Some("model_usage_totals".to_owned()),
            Some("task_export_leases".to_owned()),
            Some("blob_refs".to_owned())
        ]
    );
}

// Design D1: `deleted_at` and `deleted_by` are both null or both set, `purged_at` only with
// `deleted_at`.
#[tokio::test]
async fn the_migration_checks_the_tombstone_columns() {
    let (pool, project, persona) = before_the_migration().await;
    let task = insert_task(
        &pool,
        project,
        persona,
        1,
        "DF-1",
        "completed",
        "2026-12-01 10:00:00+00",
    )
    .await;
    crate::MIGRATOR.run(&pool).await.unwrap();

    assert_eq!(
        violated(
            update_task(
                &pool,
                task,
                "UPDATE tasks SET deleted_at = now() WHERE id = $1"
            )
            .await
        )
        .as_deref(),
        Some("tasks_deleted_check")
    );
    assert_eq!(
        violated(
            update_task(&pool, task, "UPDATE tasks SET deleted_by = '{\"kind\":\"system\",\"reason\":\"test\"}' WHERE id = $1").await
        )
        .as_deref(),
        Some("tasks_deleted_check")
    );
    assert_eq!(
        violated(
            update_task(
                &pool,
                task,
                "UPDATE tasks SET purged_at = now() WHERE id = $1"
            )
            .await
        )
        .as_deref(),
        Some("tasks_purged_check")
    );
    // Both set together are accepted, and `purged_at` with `deleted_at` too.
    assert_eq!(
        violated(
            update_task(&pool, task, "UPDATE tasks SET deleted_at = now(), deleted_by = '{\"kind\":\"system\",\"reason\":\"test\"}', purged_at = now() WHERE id = $1").await
        ),
        None
    );
}

// Design D3: the project period is NULL (instance default), 0 (never) or a positive day count.
#[tokio::test]
async fn the_migration_checks_the_project_period() {
    let (pool, project, _) = before_the_migration().await;
    crate::MIGRATOR.run(&pool).await.unwrap();

    let set = |value: Option<i32>| {
        let pool = pool.clone();
        async move {
            sqlx::query("UPDATE projects SET task_retention_days = $2 WHERE id = $1")
                .bind(project.as_uuid())
                .bind(value)
                .execute(&pool)
                .await
        }
    };
    assert_eq!(
        violated(set(Some(-1)).await).as_deref(),
        Some("projects_task_retention_days_check")
    );
    assert_eq!(violated(set(None).await), None);
    assert_eq!(violated(set(Some(0)).await), None);
    assert_eq!(violated(set(Some(30)).await), None);
}

// Design D8: the Keep exemption is off by default.
#[tokio::test]
async fn the_migration_defaults_retention_hold_to_false() {
    let (pool, project, persona) = before_the_migration().await;
    insert_task(
        &pool,
        project,
        persona,
        1,
        "DF-1",
        "completed",
        "2026-12-01 10:00:00+00",
    )
    .await;
    crate::MIGRATOR.run(&pool).await.unwrap();

    let hold: bool = sqlx::query_scalar("SELECT retention_hold FROM tasks WHERE key = 'DF-1'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(!hold);
}
