//! Tests of `create_task` for read-only subtasks (`factory-tools` "`create_task` for a read-only
//! subtask", `task-tree` "Children of a read-only subtask").

use serde_json::{Value, json};
use sqlx::PgPool;

use crate::testing::Env;
use crate::tools::execute;
use crate::tools::tests::{call, message, read_only_setup, setup};

async fn pool() -> PgPool {
    df_test_postgres::migrated_pool(&df_db::MIGRATOR).await
}

fn create(prompt: &str, extra: Value) -> Value {
    let mut args = json!({"persona": "linus", "title": "Look", "prompt": prompt});
    if let (Some(args), Some(extra)) = (args.as_object_mut(), extra.as_object()) {
        args.extend(extra.clone());
    }
    args
}

/// Kind, read-only property, parent, base task and branch of task `key`.
async fn stored(env: &Env, key: &str) -> (String, bool, String, String, String) {
    sqlx::query_as(
        "SELECT t.kind, t.read_only_workspace, p.key, COALESCE(b.key, ''), t.branch
         FROM tasks t JOIN tasks p ON p.id = t.parent_id
         LEFT JOIN tasks b ON b.id = t.base_task_id WHERE t.key = $1",
    )
    .bind(key)
    .fetch_one(&env.ctx.pool)
    .await
    .unwrap()
}

async fn task_count(env: &Env) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM tasks")
        .fetch_one(&env.ctx.pool)
        .await
        .unwrap()
}

/// The seeded run's task `DF-1` has created `DF-2`, which later subtasks are based on.
async fn with_base_task() -> (Env, df_orchestrator::run_context::RunContext) {
    let (env, rc) = setup(pool().await).await;
    let created = execute(
        &env.ctx,
        &rc,
        call("create_task", create("Implement it.", json!({}))),
    )
    .await;
    assert!(!created.is_error, "{}", message(&created));
    (env, rc)
}

// Scenarios "Review subtask" and "Research subtask": the same call, whatever the prompt asks.
#[tokio::test]
async fn read_only_with_a_base_task_creates_a_read_only_subtask_whatever_the_prompt_asks() {
    for prompt in [
        "Review the changes of DF-2 and report your findings.",
        "Analyze the performance of the branch of DF-2.",
    ] {
        let (env, rc) = with_base_task().await;

        let created = execute(
            &env.ctx,
            &rc,
            call(
                "create_task",
                create(prompt, json!({"base_task": "DF-2", "read_only": true})),
            ),
        )
        .await;

        assert!(!created.is_error, "{}", message(&created));
        assert_eq!(
            stored(&env, "DF-3").await,
            (
                "task".into(),
                true,
                "DF-1".into(),
                "DF-2".into(),
                String::new()
            )
        );
    }
}

// Scenario "Without a base task".
#[tokio::test]
async fn read_only_without_a_base_task_is_an_error_and_creates_nothing() {
    let (env, rc) = setup(pool().await).await;

    let result = execute(
        &env.ctx,
        &rc,
        call("create_task", create("Look.", json!({"read_only": true}))),
    )
    .await;

    assert!(result.is_error);
    assert!(
        message(&result).contains("`read_only` needs `base_task`"),
        "{}",
        message(&result)
    );
    assert_eq!(task_count(&env).await, 1);
}

// Scenario "Default".
#[tokio::test]
async fn a_base_task_without_read_only_creates_a_writable_task_with_its_own_branch() {
    let (env, rc) = with_base_task().await;

    let created = execute(
        &env.ctx,
        &rc,
        call(
            "create_task",
            create("Continue.", json!({"base_task": "DF-2"})),
        ),
    )
    .await;

    assert!(!created.is_error, "{}", message(&created));
    assert_eq!(
        stored(&env, "DF-3").await,
        (
            "task".into(),
            false,
            "DF-1".into(),
            "DF-2".into(),
            "factory/task/DF-3".into()
        )
    );
}

#[tokio::test]
async fn read_only_cannot_be_combined_with_a_branch() {
    let (env, rc) = with_base_task().await;

    let result = execute(
        &env.ctx,
        &rc,
        call(
            "create_task",
            create(
                "Look.",
                json!({"base_task": "DF-2", "branch": "renovate/serde-1.x", "read_only": true}),
            ),
        ),
    )
    .await;

    assert!(result.is_error);
    assert!(
        message(&result).contains("`branch` can't be combined with `base_task`"),
        "{}",
        message(&result)
    );
    assert_eq!(task_count(&env).await, 2);
}

// Scenario "Read-only subtask as base task" (`task-tree`).
#[tokio::test]
async fn a_read_only_subtask_is_refused_as_base_task_naming_the_read_only_workspace() {
    let (env, rc, _base) = read_only_setup(pool().await).await;
    let before = task_count(&env).await;

    let result = execute(
        &env.ctx,
        &rc,
        call(
            "create_task",
            create("Continue.", json!({"base_task": "DF-3"})),
        ),
    )
    .await;

    assert!(result.is_error);
    assert!(
        message(&result).contains("invalid base_task `DF-3`")
            && message(&result).contains("or it has a read-only workspace"),
        "{}",
        message(&result)
    );
    assert_eq!(task_count(&env).await, before);
}

// Scenario "Read-only subtask on the caller's own branch" (`task-tree`).
#[tokio::test]
async fn a_task_may_base_a_read_only_subtask_on_its_own_branch() {
    let (env, rc) = setup(pool().await).await;

    let created = execute(
        &env.ctx,
        &rc,
        call(
            "create_task",
            create(
                "Look at my work.",
                json!({"base_task": "DF-1", "read_only": true}),
            ),
        ),
    )
    .await;

    assert!(!created.is_error, "{}", message(&created));
    assert_eq!(
        stored(&env, "DF-2").await,
        (
            "task".into(),
            true,
            "DF-1".into(),
            "DF-1".into(),
            String::new()
        )
    );
}

// Scenario "Writable child" (`task-tree`).
#[tokio::test]
async fn a_read_only_subtask_creates_writable_children_with_their_own_branch() {
    let (env, rc, _base) = read_only_setup(pool().await).await;

    let created = execute(
        &env.ctx,
        &rc,
        call("create_task", create("Fix it.", json!({}))),
    )
    .await;

    assert!(!created.is_error, "{}", message(&created));
    assert_eq!(
        stored(&env, "DF-4").await,
        (
            "task".into(),
            false,
            "DF-3".into(),
            String::new(),
            "factory/task/DF-4".into()
        )
    );
    let child: uuid::Uuid = sqlx::query_scalar("SELECT id FROM tasks WHERE key = 'DF-4'")
        .fetch_one(&env.ctx.pool)
        .await
        .unwrap();
    let base_branch = df_db::base_branch(&env.ctx.pool, df_core::TaskId::from_uuid(child))
        .await
        .unwrap();
    assert_eq!(base_branch, "main");
}
