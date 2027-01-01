//! Tests of `cancel_subtask` (`factory-tools` "`cancel_subtask`", `task-delegation` "Parent
//! cancels its own subtask" and "No wake-up for the parent's own cancel", `chats` "Cancel tool in
//! a chat run"), all through the tool call.

use df_core::RunOutcome;
use df_core::run_transition::RunEnd;
use df_orchestrator::run_context::RunContext;
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::testing::Env;
use crate::tools::chat_tests::chat_run;
use crate::tools::execute;
use crate::tools::tests::{call, message, setup};

async fn pool() -> PgPool {
    df_test_postgres::migrated_pool(&df_db::MIGRATOR).await
}

/// Creates a task below the run's task with `create_task`; returns its key.
async fn create(env: &Env, rc: &RunContext, extra: Value) -> String {
    let mut args = json!({"persona": "linus", "title": "Work", "prompt": "Do it."});
    args.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    let created = execute(&env.ctx, rc, call("create_task", args)).await;
    assert!(!created.is_error, "{}", message(&created));
    key_of(&created)
}

fn key_of(created: &df_proto::agent::v1::ToolCallResult) -> String {
    let structured: Value = serde_json::from_str(&created.structured_content_json).unwrap();
    structured["key"].as_str().unwrap().to_owned()
}

async fn scalar<
    T: Send + Unpin + for<'r> sqlx::Decode<'r, sqlx::Postgres> + sqlx::Type<sqlx::Postgres>,
>(
    env: &Env,
    sql: &'static str,
    key: &str,
) -> T {
    sqlx::query_scalar(sql)
        .bind(key)
        .fetch_one(&env.ctx.pool)
        .await
        .unwrap()
}

async fn status(env: &Env, key: &str) -> String {
    scalar(env, "SELECT status FROM tasks WHERE key = $1", key).await
}

async fn cancel_entries(env: &Env, key: &str) -> Vec<Value> {
    sqlx::query_scalar(
        "SELECT details FROM audit_log WHERE action = 'task.cancel'
         AND resource_id = (SELECT id::text FROM tasks WHERE key = $1)",
    )
    .bind(key)
    .fetch_all(&env.ctx.pool)
    .await
    .unwrap()
}

/// The messages on `key` that tell of a cancel.
async fn cancel_messages(env: &Env, key: &str) -> i64 {
    scalar(
        env,
        "SELECT count(*) FROM task_messages
         WHERE task_id = (SELECT id FROM tasks WHERE key = $1)
           AND content::text LIKE '%was cancelled%'",
        key,
    )
    .await
}

fn cancel(task: &str, reason: &str) -> df_proto::agent::v1::ToolCallRequest {
    call("cancel_subtask", json!({"task": task, "reason": reason}))
}

// Scenario "Result names what is left" (`factory-tools`) and "Dependent task does not start".
#[tokio::test]
async fn the_result_links_the_pull_request_and_names_the_tasks_that_still_wait() {
    let (env, rc) = setup(pool().await).await;
    let subtask = create(&env, &rc, json!({})).await;
    let waiting = create(
        &env,
        &rc,
        json!({"depends_on": [{"task": subtask, "kind": "done"}]}),
    )
    .await;
    sqlx::query(
        "UPDATE tasks SET pr_number = 14, pr_url = 'https://forge/pulls/14' WHERE key = $1",
    )
    .bind(&subtask)
    .execute(&env.ctx.pool)
    .await
    .unwrap();

    let result = execute(&env.ctx, &rc, cancel(&subtask, "DF-4 covers this")).await;

    assert!(!result.is_error, "{}", message(&result));
    let text = message(&result);
    assert!(
        text.contains(&format!("{subtask} \"Work\" was cancelled"))
            && text.contains("https://forge/pulls/14")
            && text.contains(&format!("Still waiting on {subtask}: {waiting}")),
        "{text}"
    );
    assert_eq!(status(&env, &subtask).await, "cancelled");
    assert_eq!(status(&env, &waiting).await, "awaiting_dependencies");
    let [entry] = &cancel_entries(&env, &subtask).await[..] else {
        panic!("one entry");
    };
    assert_eq!(entry["reason"], "DF-4 covers this");
}

// Scenarios "Not a subtask" (`factory-tools`) and "Not an own subtask" (`task-delegation`): a
// task that is no child, the parent, a grandchild and keys that name nothing.
#[tokio::test]
async fn a_task_that_is_not_an_own_subtask_is_refused_and_nothing_changes() {
    let (env, rc) = setup(pool().await).await;
    let other = "DF-2";
    env.second_task().await;
    let own = create(&env, &rc, json!({})).await;
    let own_id: uuid::Uuid = scalar(&env, "SELECT id FROM tasks WHERE key = $1", &own).await;
    let own_row = df_db::get_task(&env.ctx.pool, df_core::TaskId::from_uuid(own_id))
        .await
        .unwrap()
        .unwrap();
    let grandchild = env.subtask_of(&own_row).await.key.to_string();

    for key in [other, "DF-1", grandchild.as_str(), "DF-999", "not a key"] {
        let result = execute(&env.ctx, &rc, cancel(key, "why")).await;
        assert!(
            result.is_error && message(&result).contains(key),
            "{key}: {}",
            message(&result)
        );
    }

    for key in [other, "DF-1", own.as_str(), grandchild.as_str()] {
        assert_ne!(status(&env, key).await, "cancelled", "{key}");
    }
    let entries: i64 =
        sqlx::query_scalar("SELECT count(*) FROM audit_log WHERE action = 'task.cancel'")
            .fetch_one(&env.ctx.pool)
            .await
            .unwrap();
    assert_eq!(entries, 0);
}

// Scenarios "Already cancelled" and "Subtask already ended": a completed and a cancelled subtask,
// and one that was deleted, which is answered like a cancelled one.
#[tokio::test]
async fn a_completed_cancelled_or_deleted_subtask_is_refused_with_its_status() {
    let (env, rc) = setup(pool().await).await;
    let completed = create(&env, &rc, json!({})).await;
    let cancelled = create(&env, &rc, json!({})).await;
    let deleted = create(&env, &rc, json!({})).await;
    sqlx::query("UPDATE tasks SET status = 'completed' WHERE key = $1")
        .bind(&completed)
        .execute(&env.ctx.pool)
        .await
        .unwrap();
    let first = execute(&env.ctx, &rc, cancel(&cancelled, "first")).await;
    assert!(!first.is_error, "{}", message(&first));
    sqlx::query("UPDATE tasks SET deleted_at = now(), deleted_by = '{}' WHERE key = $1")
        .bind(&deleted)
        .execute(&env.ctx.pool)
        .await
        .unwrap();

    for (key, said) in [
        (&completed, "a completed task cannot be cancelled"),
        (&cancelled, "a cancelled task cannot be cancelled"),
        (&deleted, "deleted"),
    ] {
        let result = execute(&env.ctx, &rc, cancel(key, "again")).await;
        assert!(
            result.is_error && message(&result).contains(key) && message(&result).contains(said),
            "{key}: {}",
            message(&result)
        );
    }
    assert_eq!(status(&env, &completed).await, "completed");
    assert!(cancel_entries(&env, &completed).await.is_empty());
    assert_eq!(cancel_entries(&env, &cancelled).await.len(), 1);
    assert!(cancel_entries(&env, &deleted).await.is_empty());
}

// Scenario "Missing reason".
#[tokio::test]
async fn a_call_without_a_reason_is_refused_naming_the_field() {
    let (env, rc) = setup(pool().await).await;
    let subtask = create(&env, &rc, json!({})).await;

    let result = execute(
        &env.ctx,
        &rc,
        call("cancel_subtask", json!({"task": subtask})),
    )
    .await;

    assert!(
        result.is_error && message(&result).contains("reason"),
        "{}",
        message(&result)
    );
    assert_eq!(status(&env, &subtask).await, "queued");
}

// Scenario "Secret in the reason".
#[tokio::test]
async fn a_secret_in_the_reason_is_masked_in_the_audit_entry() {
    let (env, rc) = setup(pool().await).await;
    let subtask = create(&env, &rc, json!({})).await;
    let token = "ghp_0123456789abcdefghijklmnopqrstuvwxyz";

    let result = execute(
        &env.ctx,
        &rc,
        cancel(&subtask, &format!("token {token} leaked")),
    )
    .await;

    assert!(!result.is_error, "{}", message(&result));
    assert_eq!(status(&env, &subtask).await, "cancelled");
    let [entry] = &cancel_entries(&env, &subtask).await[..] else {
        panic!("one entry");
    };
    let reason = entry["reason"].as_str().unwrap();
    assert!(
        !reason.contains(token) && reason.contains("leaked"),
        "{reason}"
    );
}

// Scenario "Cancel, then complete": both calls, then the end of the run.
#[tokio::test]
async fn cancel_then_complete_ends_in_review_without_a_message() {
    let (env, rc) = setup(pool().await).await;
    let subtask = create(&env, &rc, json!({})).await;
    // The seeded prompt is delivered, so only a message about the cancel could requeue the task.
    sqlx::query("UPDATE task_messages SET delivered_at = now() WHERE delivered_at IS NULL")
        .execute(&env.ctx.pool)
        .await
        .unwrap();

    let cancelled = execute(&env.ctx, &rc, cancel(&subtask, "not needed")).await;
    assert!(!cancelled.is_error, "{}", message(&cancelled));
    let completed = execute(
        &env.ctx,
        &rc,
        call("complete_task", json!({"summary": "Done without it."})),
    )
    .await;
    assert!(!completed.is_error, "{}", message(&completed));
    let end = RunEnd::failure(rc.run.id, RunOutcome::Completed, "");
    df_orchestrator::runs::finish_run(&env.ctx.orch, &end)
        .await
        .unwrap();

    assert_eq!(status(&env, "DF-1").await, "in_review");
    assert_eq!(cancel_messages(&env, "DF-1").await, 0);
    let undelivered: i64 = scalar(
        &env,
        "SELECT count(*) FROM task_messages WHERE task_id = (SELECT id FROM tasks WHERE key = $1)
           AND delivered_at IS NULL AND author->>'kind' = 'system'",
        "DF-1",
    )
    .await;
    assert_eq!(undelivered, 0);
}

// Scenarios "Cancel from a chat" (`chats`) and "Chat cancels a task" (`task-delegation`).
#[tokio::test]
async fn a_chat_cancels_a_task_it_created_and_gets_no_message() {
    let (env, rc) = chat_run().await;
    let created = execute(
        &env.ctx,
        &rc,
        call(
            "create_task",
            json!({"persona": "linus", "title": "Implement", "prompt": "Do it."}),
        ),
    )
    .await;
    let key = key_of(&created);

    let result = execute(&env.ctx, &rc, cancel(&key, "not needed")).await;

    assert!(!result.is_error, "{}", message(&result));
    assert_eq!(status(&env, &key).await, "cancelled");
    let chat: String = scalar(
        &env,
        "SELECT key FROM tasks WHERE id = $1::uuid",
        &rc.task.id.to_string(),
    )
    .await;
    assert_eq!(cancel_messages(&env, &chat).await, 0);
    assert!(crate::assign::ToolSet::of_run(&rc).offers("cancel_subtask"));
}
