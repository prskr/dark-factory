use std::collections::HashMap;

use super::*;
use crate::chats::unarchive_chat;
use crate::tasks::tests::status_of;
use crate::tasks::{cancel_task, mark_task_done, queue_message, rename_task, set_task_title};

// --- Section 3.3: deleted tasks are final (spec "Deleted tasks are final", D9) — every command
// path refuses a deleted task under the task row lock ---

// Scenario "Message to a deleted task": queueing a message is refused, nothing is queued.
#[tokio::test]
async fn a_message_to_a_deleted_task_is_refused() {
    let env = env().await;
    let task = deleted_task(&env).await;

    let error = queue_message(
        &env.pool,
        task.id,
        manual(),
        vec![df_proto::transcript::v1::ContentBlock::text("again")],
    )
    .await
    .unwrap_err();

    assert_deleted(&error, &task.key);
    let messages: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM task_messages WHERE task_id = $1 AND author->>'kind' = 'human'",
    )
    .bind(task.id.as_uuid())
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(messages, 0, "nothing is queued");
}

// Scenario "Reopen a deleted subtask": the reopen (a message on a final task) is refused.
#[tokio::test]
async fn a_deleted_task_is_not_reopened() {
    let env = env().await;
    let task = deleted_task(&env).await;

    let error = queue_message(
        &env.pool,
        task.id,
        manual(),
        vec![df_proto::transcript::v1::ContentBlock::text("again")],
    )
    .await
    .unwrap_err();

    assert_deleted(&error, &task.key);
    assert_eq!(status_of(&env.pool, task.id).await, TaskStatus::Completed);
}

// A deleted chat is not unarchived.
#[tokio::test]
async fn a_deleted_chat_is_not_unarchived() {
    let env = env().await;
    let chat = env.archived_chat().await;
    let mut tx = env.pool.begin().await.unwrap();
    delete_task(&mut tx, &chat.key, &manual(), DeletePolicy::Manual)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let error = unarchive_chat(&env.pool, chat.id, manual())
        .await
        .unwrap_err();

    assert_deleted(&error, &chat.key);
}

// A deleted task is not renamed, by a board member or by the agent's title tool.
#[tokio::test]
async fn a_deleted_task_is_not_renamed() {
    let env = env().await;
    let task = deleted_task(&env).await;

    let error = rename_task(&env.pool, task.id, manual(), "New title")
        .await
        .unwrap_err();
    assert_deleted(&error, &task.key);

    let error = set_task_title(&env.pool, task.id, "New title", df_core::TitleSource::Agent)
        .await
        .unwrap_err();
    assert_deleted(&error, &task.key);

    let title: String = sqlx::query_scalar("SELECT title FROM tasks WHERE id = $1")
        .bind(task.id.as_uuid())
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(title, "T", "the title is unchanged");
}

// A deleted task is not marked done.
#[tokio::test]
async fn a_deleted_task_is_not_marked_done() {
    let env = env().await;
    let task = env.task_in(None, TaskStatus::Waiting).await;
    // Mark done first (waiting -> completed), then delete.
    mark_task_done(&env.pool, task.id, &HashMap::new(), true, manual())
        .await
        .unwrap();
    let mut tx = env.pool.begin().await.unwrap();
    delete_task(&mut tx, &task.key, &manual(), DeletePolicy::Manual)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let error = mark_task_done(&env.pool, task.id, &HashMap::new(), true, manual())
        .await
        .unwrap_err();
    assert_deleted(&error, &task.key);
}

// A deleted task is not cancelled.
#[tokio::test]
async fn a_deleted_task_is_not_cancelled() {
    let env = env().await;
    let task = deleted_task(&env).await;

    let error = cancel_task(&env.pool, task.id, manual()).await.unwrap_err();

    assert_deleted(&error, &task.key);
    assert_eq!(status_of(&env.pool, task.id).await, TaskStatus::Completed);
}

// The scheduler pick leaves a deleted task out, even one whose status was forced back to
// `queued` (the status paths refuse it; the pick filters deleted tasks regardless).
#[tokio::test]
async fn the_scheduler_pick_leaves_a_deleted_task_out() {
    let env = env().await;
    let task = deleted_task(&env).await;
    // Simulate a status write that slipped past the guards.
    sqlx::query("UPDATE tasks SET status = 'queued' WHERE id = $1")
        .bind(task.id.as_uuid())
        .execute(&env.pool)
        .await
        .unwrap();

    let started = crate::runs::start_queued_runs(
        &env.pool,
        10,
        4,
        2,
        &df_core::image_build::ImageSources::default(),
    )
    .await
    .unwrap();

    assert!(
        started.iter().all(|run| run.task_id != task.id),
        "a deleted task is never picked"
    );
}

// D9: a subtask creation under a deleted parent is refused, also for a create_task call claimed
// before the deletion (the check is in the insert transaction).
#[tokio::test]
async fn a_subtask_creation_under_a_deleted_parent_is_refused() {
    let env = env().await;
    let parent = deleted_task(&env).await;

    let mut input = new_task(env.project, env.persona, Some("sub"));
    input.parent_id = Some(parent.id);
    let error = create_task(&env.pool, input).await.unwrap_err();

    assert_deleted(&error, &parent.key);
    let children: i64 = sqlx::query_scalar("SELECT count(*) FROM tasks WHERE parent_id = $1")
        .bind(parent.id.as_uuid())
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(children, 0, "no subtask is created");
}
