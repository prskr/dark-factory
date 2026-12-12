//! The migration `20261211000003_read_only_workspace` (design D1, D6, D10).

use sqlx::PgPool;
use uuid::Uuid;

const MIGRATION_VERSION: i64 = 20_261_211_000_003;

/// A schema from before the migration with a project, a task and a chat that both have a volume.
async fn schema_before_the_migration() -> (PgPool, Uuid, Uuid, Uuid) {
    let pool = df_test_postgres::empty_pool().await;
    for migration in crate::MIGRATOR
        .iter()
        .filter(|m| m.version < MIGRATION_VERSION && m.migration_type.is_up_migration())
    {
        sqlx::raw_sql(migration.sql.clone())
            .execute(&pool)
            .await
            .unwrap();
    }
    let project = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO projects (id, key, name, repo_url, image) \
         VALUES ($1, 'DF', 'DF', 'https://forge.example.test/df.git', 'img')",
    )
    .bind(project)
    .execute(&pool)
    .await
    .unwrap();
    let provider = crate::model_providers::tests::seed_provider(&pool).await;
    let persona = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO personas (id, display_name, handle, commit_email, system_prompt, model, model_provider_id) \
         VALUES ($1, 'Linus', 'linus', 'linus@example.org', '', 'test-model', $2)",
    )
    .bind(persona)
    .bind(provider)
    .execute(&pool)
    .await
    .unwrap();
    let mut ids = Vec::new();
    for (number, key, kind) in [(1, "DF-1", "task"), (2, "DF-2-CHAT", "chat")] {
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO tasks (id, project_id, number, key, title, title_source, persona_id, \
                 created_by, kind, volume_provisioned_at) \
             VALUES ($1, $2, $3, $4, 't', 'user', $5, '{\"kind\":\"system\",\"reason\":\"test\"}', \
                 $6, now())",
        )
        .bind(id)
        .bind(project)
        .bind(number)
        .bind(key)
        .bind(persona)
        .bind(kind)
        .execute(&pool)
        .await
        .unwrap();
        ids.push(id);
    }
    (pool, ids[0], ids[1], persona)
}

async fn apply_the_migration(pool: &PgPool) {
    let ours = crate::MIGRATOR
        .iter()
        .find(|m| m.version == MIGRATION_VERSION)
        .expect("the migration exists");
    sqlx::raw_sql(ours.sql.clone()).execute(pool).await.unwrap();
}

#[tokio::test]
async fn the_migration_marks_chats_read_only_and_their_volume_as_gone() {
    let (pool, task, chat, _) = schema_before_the_migration().await;
    apply_the_migration(&pool).await;

    for (id, read_only, volume_gone) in [(task, false, false), (chat, true, true)] {
        let (flag, provisioned, deleted): (
            bool,
            Option<jiff_sqlx::Timestamp>,
            Option<jiff_sqlx::Timestamp>,
        ) = sqlx::query_as(
            "SELECT read_only_workspace, volume_provisioned_at, volume_deleted_at \
             FROM tasks WHERE id = $1",
        )
        .bind(id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(flag, read_only);
        assert_eq!(provisioned.is_none(), volume_gone);
        assert_eq!(deleted.is_some(), volume_gone);
    }
}

#[tokio::test]
async fn the_read_only_property_must_match_the_kind() {
    let (pool, task, chat, _) = schema_before_the_migration().await;
    apply_the_migration(&pool).await;

    for (id, read_only) in [(task, true), (chat, false)] {
        let error = sqlx::query("UPDATE tasks SET read_only_workspace = $2 WHERE id = $1")
            .bind(id)
            .bind(read_only)
            .execute(&pool)
            .await
            .unwrap_err();
        assert_eq!(
            error
                .as_database_error()
                .and_then(|e| e.constraint().map(str::to_owned))
                .as_deref(),
            Some("tasks_read_only_workspace_check")
        );
    }
}

#[tokio::test]
async fn a_session_state_is_deleted_with_its_task() {
    let (pool, _, chat, _) = schema_before_the_migration().await;
    apply_the_migration(&pool).await;
    let run = Uuid::now_v7();
    sqlx::query("INSERT INTO runs (id, task_id, number) VALUES ($1, $2, 1)")
        .bind(run)
        .bind(chat)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO task_session_states (task_id, run_id, harness_session_id, data, size_bytes, \
             updated_at) VALUES ($1, $2, 's', '\\x01', 1, now())",
    )
    .bind(chat)
    .bind(run)
    .execute(&pool)
    .await
    .unwrap();

    sqlx::query("DELETE FROM tasks WHERE id = $1")
        .bind(chat)
        .execute(&pool)
        .await
        .unwrap();

    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM task_session_states")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(left, 0);
}
