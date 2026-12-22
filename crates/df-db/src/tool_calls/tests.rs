//! Tests of the tool call claims (container-backed).

use df_core::TaskId;
use serde_json::json;
use sqlx::PgPool;

use super::*;
use crate::tasks::tests::{insert_run, seed_project_and_persona};

async fn run_of_a_new_task(pool: &PgPool) -> (TaskId, RunId) {
    let (project_id, persona_id) = seed_project_and_persona(pool, &"DF".parse().unwrap(), "Linus")
        .await
        .unwrap();
    let (task, _) = crate::create_task(
        pool,
        crate::NewTask {
            project_id,
            persona_id,
            title: Some("T".into()),
            description: String::new(),
            issue_number: None,
            created_by: df_core::Principal::system("test"),
            parent_id: None,
            depends_on: Vec::new(),
        },
    )
    .await
    .unwrap();
    let run = insert_run(pool, task.id).await;
    (task.id, run)
}

/// `claim` in its own transaction, like the tool executor does.
async fn claim_tx(pool: &PgPool, call: Uuid, run: RunId, task: TaskId) -> Result<bool, DbError> {
    let mut tx = pool.begin().await?;
    let claimed = claim(
        &mut tx,
        call,
        run,
        task,
        "report_progress",
        &json!({"a": 1}),
    )
    .await?;
    tx.commit().await?;
    Ok(claimed)
}

#[tokio::test]
async fn the_first_claim_wins_and_a_repeat_is_refused() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (task, run) = run_of_a_new_task(&pool).await;
    let call = Uuid::now_v7();

    assert!(claim_tx(&pool, call, run, task).await.unwrap());
    assert!(!claim_tx(&pool, call, run, task).await.unwrap());

    let stored = get(&pool, call).await.unwrap();
    assert_eq!(stored.run_id, run);
    assert_eq!(stored.result, None);
    assert!(!stored.abandoned);
}

#[tokio::test]
async fn the_first_result_is_kept() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (task, run) = run_of_a_new_task(&pool).await;
    let call = Uuid::now_v7();
    claim_tx(&pool, call, run, task).await.unwrap();

    for answer in [1, 2] {
        let mut tx = pool.begin().await.unwrap();
        store_result(&mut tx, call, task, &json!({"answer": answer}))
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }

    assert_eq!(
        get(&pool, call).await.unwrap().result,
        Some(json!({"answer": 1}))
    );
}

#[tokio::test]
async fn an_old_unanswered_claim_is_abandoned() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (task, run) = run_of_a_new_task(&pool).await;
    let call = Uuid::now_v7();
    claim_tx(&pool, call, run, task).await.unwrap();
    sqlx::query("UPDATE tool_calls SET created_at = now() - interval '1 hour'")
        .execute(&pool)
        .await
        .unwrap();

    assert!(get(&pool, call).await.unwrap().abandoned);
}

#[tokio::test]
async fn an_unclaimed_call_is_an_error() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    assert!(get(&pool, Uuid::now_v7()).await.is_err());
}

// Scenario "No new content for deleted tasks" (`task-retention`, D9): a tool call claimed after
// the deletion is refused, and so is its result.
#[tokio::test]
async fn a_claim_and_a_result_are_refused_for_a_deleted_task() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (task, run) = run_of_a_new_task(&pool).await;
    // Delete the task: completed, its run terminal.
    sqlx::query("UPDATE tasks SET status = 'completed' WHERE id = $1")
        .bind(task.as_uuid())
        .execute(&pool)
        .await
        .unwrap();
    let key: String = sqlx::query_scalar("SELECT key FROM tasks WHERE id = $1")
        .bind(task.as_uuid())
        .fetch_one(&pool)
        .await
        .unwrap();
    let key: df_core::TaskKey = key.parse().unwrap();
    let mut tx = pool.begin().await.unwrap();
    crate::task_retention::delete_task(
        &mut tx,
        &key,
        &df_core::Principal::system("test"),
        crate::task_retention::DeletePolicy::Manual,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let call = Uuid::now_v7();
    let error = claim_tx(&pool, call, run, task).await.unwrap_err();
    assert!(
        matches!(&error, DbError::TaskDeleted(k) if *k == key),
        "{error}"
    );

    let mut tx = pool.begin().await.unwrap();
    let error = store_result(&mut tx, call, task, &json!({"answer": 1}))
        .await
        .unwrap_err();
    assert!(
        matches!(&error, DbError::TaskDeleted(k) if *k == key),
        "{error}"
    );
}
