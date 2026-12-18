//! Tests of the stored minion summary (container-backed).

use df_core::{Principal, ProjectKey, TaskId};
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

    assert!(upsert(&pool, task, 499, "first").await.unwrap());
    assert!(upsert(&pool, task, 900, "second").await.unwrap());

    assert_eq!(
        get(&pool, task).await.unwrap(),
        Some(summary(900, "second"))
    );
}

#[tokio::test]
async fn an_older_attempt_finishing_last_keeps_the_higher_cover_id() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let task = task(&pool).await;
    upsert(&pool, task, 1200, "newer").await.unwrap();

    let stored = upsert(&pool, task, 900, "older").await.unwrap();
    let same = upsert(&pool, task, 1200, "again").await.unwrap();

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
    upsert(&pool, task, 10, "text").await.unwrap();

    sqlx::query("DELETE FROM tasks WHERE id = $1")
        .bind(task.as_uuid())
        .execute(&pool)
        .await
        .unwrap();

    assert_eq!(get(&pool, task).await.unwrap(), None);
}
