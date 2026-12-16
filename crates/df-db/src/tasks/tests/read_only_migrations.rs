//! The constraints of migration `20261216000001_read_only_subtasks` (design D1): a read-only
//! workspace has a base task and no branch, and every chat is read-only.

use super::tree::{Env, env};
use super::*;
use crate::chats::{NewChat, create_chat};

/// The name of the constraint that rejected `result`, `None` if it succeeded.
fn violated(result: Result<sqlx::postgres::PgQueryResult, sqlx::Error>) -> Option<String> {
    let error = result.err()?;
    error
        .as_database_error()
        .and_then(|e| e.constraint().map(str::to_owned))
}

async fn make_read_only(
    env: &Env,
    task: &TaskRow,
    base: Option<&TaskRow>,
    branch: &str,
) -> Result<sqlx::postgres::PgQueryResult, sqlx::Error> {
    sqlx::query(
        "UPDATE tasks SET read_only_workspace = true, base_task_id = $2, branch = $3 WHERE id = $1",
    )
    .bind(task.id.as_uuid())
    .bind(base.map(|b| b.id.as_uuid()))
    .bind(branch)
    .execute(&env.pool)
    .await
}

// Scenario "Read-only subtask" (`task-management`), the schema side.
#[tokio::test]
async fn a_read_only_subtask_with_a_base_task_and_no_branch_is_accepted() {
    let env = env().await;
    let base = env.task(None, None, None).await.unwrap();
    let subtask = env.task(None, Some(&base), None).await.unwrap();

    let result = make_read_only(&env, &subtask, Some(&base), "").await;

    assert_eq!(violated(result), None);
}

#[tokio::test]
async fn a_read_only_workspace_without_a_base_task_is_rejected() {
    let env = env().await;
    let task = env.task(None, None, None).await.unwrap();

    let result = make_read_only(&env, &task, None, "").await;

    assert_eq!(
        violated(result).as_deref(),
        Some("tasks_read_only_has_base_task")
    );
}

#[tokio::test]
async fn a_read_only_workspace_with_a_branch_is_rejected() {
    let env = env().await;
    let base = env.task(None, None, None).await.unwrap();
    let subtask = env.task(None, Some(&base), None).await.unwrap();

    let result = make_read_only(&env, &subtask, Some(&base), "factory/task/DF-2").await;

    assert_eq!(
        violated(result).as_deref(),
        Some("tasks_read_only_holds_no_branch")
    );
}

#[tokio::test]
async fn a_chat_with_a_writable_workspace_is_rejected() {
    let env = env().await;
    let (chat, _) = create_chat(
        &env.pool,
        NewChat {
            project_id: env.project,
            persona_id: env.persona,
            author: Principal::system("test"),
            text: "Plan it".into(),
        },
    )
    .await
    .unwrap();

    let result = sqlx::query("UPDATE tasks SET read_only_workspace = false WHERE id = $1")
        .bind(chat.id.as_uuid())
        .execute(&env.pool)
        .await;

    assert_eq!(violated(result).as_deref(), Some("tasks_chat_is_read_only"));
}
