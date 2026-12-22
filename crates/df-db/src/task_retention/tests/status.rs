//! Tests of `retention_status` (change `task-retention`, section 7.4): the due date of the
//! task's tree on its page, with the grace of a change, and the Keep exemption.

use super::*;

/// `Timestamp::now()` truncated to the microsecond precision the database stores.
fn now() -> Timestamp {
    let now = Timestamp::now();
    Timestamp::from_microsecond(now.as_microsecond()).unwrap()
}

// Without an effective period retention does not apply: no block on the page.
#[tokio::test]
async fn without_a_period_retention_does_not_apply() {
    let env = env().await;
    let task = env.task_in(None, TaskStatus::Completed).await;

    let status = retention_status(&env.pool, task.id).await.unwrap();

    assert!(!status.applies);
    assert_eq!(status.due_at, None);
    assert!(!status.held);
}

// An open task has no due date yet, whatever the period.
#[tokio::test]
async fn an_open_task_has_no_due_date() {
    let env = env().await;
    env.set_instance_period(30, None).await;
    let task = env.task_in(None, TaskStatus::Waiting).await;

    let status = retention_status(&env.pool, task.id).await.unwrap();

    assert!(!status.applies);
    assert_eq!(status.due_at, None);
}

// Scenario "Due in five days" (`task-retention`, "Deletion preview"): a closed task under a
// period shows the due date of its tree.
#[tokio::test]
async fn a_closed_task_shows_the_due_date_of_its_tree() {
    let env = env().await;
    env.set_instance_period(30, None).await;
    let task = env.task_in(None, TaskStatus::Completed).await;
    let closed_at = now() - jiff::SignedDuration::from_hours(24 * 25);
    env.set_closed_at(&task, closed_at).await;

    let status = retention_status(&env.pool, task.id).await.unwrap();

    assert!(status.applies);
    assert_eq!(
        status.due_at,
        Some(closed_at + jiff::SignedDuration::from_hours(24 * 30))
    );
    assert!(!status.held);
}

// Scenario "Retention turned on" (`task-retention`, "Grace after a period change"): the due
// date never lies earlier than 7 days after the change.
#[tokio::test]
async fn the_grace_of_a_change_moves_the_due_date() {
    let env = env().await;
    let changed_at = now() - jiff::SignedDuration::from_hours(24 * 2);
    env.set_instance_period(30, Some(changed_at)).await;
    let task = env.task_in(None, TaskStatus::Completed).await;
    env.set_closed_at(&task, now() - jiff::SignedDuration::from_hours(24 * 400))
        .await;

    let status = retention_status(&env.pool, task.id).await.unwrap();

    assert!(status.applies);
    assert_eq!(
        status.due_at,
        Some(changed_at + df_core::task_retention::GRACE)
    );
}

// A subtask shows the due date of its tree, computed from the parentless task (design D7, D8).
#[tokio::test]
async fn a_subtask_shows_the_due_date_of_its_tree() {
    let env = env().await;
    env.set_instance_period(30, None).await;
    let parentless = env.task_in(None, TaskStatus::Completed).await;
    let closed_at = now() - jiff::SignedDuration::from_hours(24 * 25);
    env.set_closed_at(&parentless, closed_at).await;
    let subtask = env
        .task_in(Some(parentless.id), TaskStatus::Completed)
        .await;
    env.set_closed_at(&subtask, now()).await;

    let status = retention_status(&env.pool, subtask.id).await.unwrap();

    assert!(status.applies);
    assert_eq!(
        status.due_at,
        Some(closed_at + jiff::SignedDuration::from_hours(24 * 30)),
        "the tree's due date, not the subtask's own"
    );
}

// Scenario "Kept task" (`task-retention`, "Keep a task"): a kept task holds itself; a kept
// subtask names itself as the holder on its own status and as the holder of the tree on the
// parent's status.
#[tokio::test]
async fn a_kept_task_in_the_tree_holds_it() {
    let env = env().await;
    env.set_instance_period(30, None).await;
    let parentless = env.task_in(None, TaskStatus::Completed).await;
    let subtask = env
        .task_in(Some(parentless.id), TaskStatus::Completed)
        .await;
    sqlx::query("UPDATE tasks SET retention_hold = true WHERE id = $1")
        .bind(subtask.id.as_uuid())
        .execute(&env.pool)
        .await
        .unwrap();

    let status = retention_status(&env.pool, parentless.id).await.unwrap();
    assert!(status.applies);
    assert!(
        !status.held,
        "the parent does not hold the exemption itself"
    );
    assert_eq!(
        status.held_by,
        Some(subtask.key.clone()),
        "the kept subtask is named as the holder of the tree"
    );

    let status = retention_status(&env.pool, subtask.id).await.unwrap();
    assert!(status.held, "the kept subtask holds the exemption itself");
    assert_eq!(status.held_by, None);
}

// A tree with an open subtask shows no due date (spec "Automatic deletion": a tree is due only
// when every task in it is closed); once the subtask is closed, the date shows again.
#[tokio::test]
async fn a_tree_with_an_open_subtask_shows_no_due_date() {
    let env = env().await;
    env.set_instance_period(30, None).await;
    let parentless = env.task_in(None, TaskStatus::Completed).await;
    let closed_at = now() - jiff::SignedDuration::from_hours(24 * 25);
    env.set_closed_at(&parentless, closed_at).await;
    let subtask = env.task_in(Some(parentless.id), TaskStatus::Waiting).await;

    let status = retention_status(&env.pool, parentless.id).await.unwrap();
    assert!(status.applies);
    assert_eq!(
        status.due_at, None,
        "an open subtask keeps the tree from being due"
    );

    env.set_status(&subtask, TaskStatus::Completed).await;
    let status = retention_status(&env.pool, parentless.id).await.unwrap();
    assert_eq!(
        status.due_at,
        Some(closed_at + jiff::SignedDuration::from_hours(24 * 30)),
        "once the whole tree is closed, the due date shows again"
    );
}

// A tree with a non-terminal run shows no due date either (spec "Deletable tasks").
#[tokio::test]
async fn a_tree_with_a_non_terminal_run_shows_no_due_date() {
    let env = env().await;
    env.set_instance_period(30, None).await;
    let parentless = env.task_in(None, TaskStatus::Completed).await;
    let closed_at = now() - jiff::SignedDuration::from_hours(24 * 25);
    env.set_closed_at(&parentless, closed_at).await;
    let subtask = env
        .task_in(Some(parentless.id), TaskStatus::Completed)
        .await;
    env.run(&subtask, 1, "running").await;

    let status = retention_status(&env.pool, parentless.id).await.unwrap();
    assert_eq!(
        status.due_at, None,
        "a running run keeps the tree from being due"
    );
}

// A subtask of a chat shows the due date of the chat's tree (design D7: it is deleted with the
// chat's tree, not on its own).
#[tokio::test]
async fn a_subtask_of_a_chat_shows_the_due_date_of_the_chats_tree() {
    let env = env().await;
    env.set_instance_period(30, None).await;
    let chat = env.archived_chat().await;
    let chat_closed_at = now() - jiff::SignedDuration::from_hours(24 * 25);
    env.set_closed_at(&chat, chat_closed_at).await;
    let subtask = env.task_in(Some(chat.id), TaskStatus::Completed).await;
    env.set_closed_at(&subtask, now() - jiff::SignedDuration::from_hours(24 * 2))
        .await;

    let status = retention_status(&env.pool, subtask.id).await.unwrap();

    assert!(status.applies);
    assert_eq!(
        status.due_at,
        Some(chat_closed_at + jiff::SignedDuration::from_hours(24 * 30)),
        "the chat tree's due date, not the subtask's own"
    );
}

// A deleted task has no retention status: its page is the tombstone view.
#[tokio::test]
async fn a_deleted_task_has_no_retention_status() {
    let env = env().await;
    env.set_instance_period(30, None).await;
    let task = env.task_in(None, TaskStatus::Completed).await;
    env.run(&task, 1, "succeeded").await;
    delete(&env.pool, &task.key, &manual(), DeletePolicy::Manual)
        .await
        .unwrap();

    let status = retention_status(&env.pool, task.id).await.unwrap();

    assert!(!status.applies);
    assert_eq!(status.due_at, None);
}
