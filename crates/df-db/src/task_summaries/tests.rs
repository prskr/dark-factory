//! Tests of the stored minion summary (container-backed).

use df_core::{Principal, ProjectKey, TaskId, UserId};
use sqlx::PgPool;

use super::*;
use crate::tasks::tests::seed_project_and_persona;
use crate::{NewTask, create_task};

async fn task(pool: &PgPool) -> TaskId {
    let key: ProjectKey = "DF".parse().unwrap();
    let (project_id, persona_id) = seed_project_and_persona(pool, &key, "Linus").await.unwrap();
    create_task(
        pool,
        NewTask {
            project_id,
            persona_id,
            title: Some("Fix login".into()),
            description: String::new(),
            issue_number: None,
            created_by: Principal::system("test"),
            parent_id: None,
            depends_on: Vec::new(),
        },
    )
    .await
    .unwrap()
    .0
    .id
}

fn summary(covers_through: i64, text: &str) -> TaskSummary {
    TaskSummary {
        covers_through,
        text: text.into(),
    }
}

/// [`upsert`] in its own transaction, committed on success.
async fn upsert_in(
    pool: &PgPool,
    task: TaskId,
    covers_through: i64,
    text: &str,
) -> Result<bool, DbError> {
    let mut tx = pool.begin().await?;
    let changed = upsert(&mut tx, task, covers_through, text).await?;
    tx.commit().await?;
    Ok(changed)
}

#[tokio::test]
async fn a_task_without_a_stored_summary_has_none() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let task = task(&pool).await;

    assert_eq!(get(&pool, task).await.unwrap(), None);
}

#[tokio::test]
async fn upsert_stores_the_text_and_the_id_it_covers() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let task = task(&pool).await;

    assert!(upsert_in(&pool, task, 499, "first").await.unwrap());
    assert!(upsert_in(&pool, task, 900, "second").await.unwrap());

    assert_eq!(
        get(&pool, task).await.unwrap(),
        Some(summary(900, "second"))
    );
}

#[tokio::test]
async fn an_older_attempt_finishing_last_keeps_the_higher_cover_id() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let task = task(&pool).await;
    upsert_in(&pool, task, 1200, "newer").await.unwrap();

    let stored = upsert_in(&pool, task, 900, "older").await.unwrap();
    let same = upsert_in(&pool, task, 1200, "again").await.unwrap();

    assert!(!stored && !same, "neither attempt changed the row");
    assert_eq!(
        get(&pool, task).await.unwrap(),
        Some(summary(1200, "newer"))
    );
}

#[tokio::test]
async fn the_summary_is_deleted_with_its_task() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let task = task(&pool).await;
    upsert_in(&pool, task, 10, "text").await.unwrap();

    sqlx::query("DELETE FROM tasks WHERE id = $1")
        .bind(task.as_uuid())
        .execute(&pool)
        .await
        .unwrap();

    assert_eq!(get(&pool, task).await.unwrap(), None);
}

// Spec "No new content for deleted tasks": a summary upsert for a deleted task is refused and
// stores nothing (`task-retention` D9).
#[tokio::test]
async fn a_summary_upsert_for_a_deleted_task_stores_nothing() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let task = task(&pool).await;
    let key: df_core::TaskKey =
        sqlx::query_scalar::<_, String>("SELECT key FROM tasks WHERE id = $1")
            .bind(task.as_uuid())
            .fetch_one(&pool)
            .await
            .unwrap()
            .parse()
            .unwrap();
    // A deletable task: completed, no runs.
    sqlx::query("UPDATE tasks SET status = 'completed' WHERE id = $1")
        .bind(task.as_uuid())
        .execute(&pool)
        .await
        .unwrap();
    let mut tx = pool.begin().await.unwrap();
    crate::task_retention::delete_task(
        &mut tx,
        &key,
        &Principal::human(UserId::new(), "Ada"),
        crate::task_retention::DeletePolicy::Manual,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let error = upsert_in(&pool, task, 10, "text").await.unwrap_err();

    assert!(
        matches!(&error, DbError::TaskDeleted(k) if *k == key),
        "{error}"
    );
    assert_eq!(get(&pool, task).await.unwrap(), None, "nothing is stored");
}
