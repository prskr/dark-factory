//! Tools a read-only subtask may not call (`factory-tools` "Tools of a read-only subtask").

use df_core::testing::ForgeCall;
use serde_json::json;

use crate::tools::execute;
use crate::tools::tests::{call, message, read_only_setup};

// Scenario "Update a PR".
#[tokio::test]
async fn update_pull_request_is_not_available_and_stores_nothing() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let (env, rc, _base) = read_only_setup(pool.clone()).await;

    let result = execute(
        &env.ctx,
        &rc,
        call(
            "update_pull_request",
            json!({"title": "A title", "body": "A body"}),
        ),
    )
    .await;

    assert!(result.is_error);
    assert!(
        message(&result).contains("`update_pull_request` is not available in a read-only subtask"),
        "{}",
        message(&result)
    );
    let stored: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM tasks WHERE pr_title IS NOT NULL OR pr_body IS NOT NULL",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(stored, 0);
    assert!(env.forge.calls().is_empty());
}

// Scenario "Merge a subtask PR".
#[tokio::test]
async fn merge_subtask_pr_is_not_available_and_merges_nothing() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let (env, rc, _base) = read_only_setup(pool).await;

    let result = execute(
        &env.ctx,
        &rc,
        call("merge_subtask_pr", json!({"task": "DF-2"})),
    )
    .await;

    assert!(result.is_error);
    assert!(
        message(&result).contains("`merge_subtask_pr` is not available in a read-only subtask"),
        "{}",
        message(&result)
    );
    assert!(
        !env.forge
            .calls()
            .iter()
            .any(|c| matches!(c, ForgeCall::MergePullRequest { .. })),
    );
}

#[tokio::test]
async fn the_issue_tools_stay_chat_only_for_a_read_only_subtask() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let (env, rc, _base) = read_only_setup(pool).await;

    let result = execute(&env.ctx, &rc, call("list_issues", json!({}))).await;

    assert!(result.is_error);
    assert!(
        message(&result).contains("only available in a chat"),
        "{}",
        message(&result)
    );
}
