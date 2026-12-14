//! Tests of creating a task inside the caller's transaction.

use super::*;

#[tokio::test]
async fn a_task_created_in_a_rolled_back_transaction_leaves_no_task_no_message_and_no_key_gap() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let key: ProjectKey = "DF".parse().unwrap();
    let (project_id, persona_id) = seed_project_and_persona(&pool, &key, "Linus")
        .await
        .unwrap();

    let mut tx = pool.begin().await.unwrap();
    let (rolled_back, _) = create_task_tx(&mut tx, new_task(project_id, persona_id, Some("Lost")))
        .await
        .unwrap();
    assert_eq!(rolled_back.key.to_string(), "DF-1");
    tx.rollback().await.unwrap();

    let tasks: i64 = sqlx::query_scalar("SELECT count(*) FROM tasks")
        .fetch_one(&pool)
        .await
        .unwrap();
    let messages: i64 = sqlx::query_scalar("SELECT count(*) FROM task_messages")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!((tasks, messages), (0, 0));
    let (next, _) = create_task(&pool, new_task(project_id, persona_id, Some("Kept")))
        .await
        .unwrap();
    assert_eq!(
        next.key.to_string(),
        "DF-1",
        "the rolled back key is reused"
    );
}
