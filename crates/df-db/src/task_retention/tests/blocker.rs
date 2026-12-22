//! Tests of `deletion_blocker` (change `task-retention`, section 7.1): the advisory probe the
//! UI reads to disable the Delete action with the reason, without row locks.

use super::*;

// A completed task without a run in progress is deletable: no blocker.
#[tokio::test]
async fn a_deletable_task_has_no_blocker() {
    let env = env().await;
    let task = env.task_in(None, TaskStatus::Completed).await;
    env.run(&task, 1, "succeeded").await;

    let blocker = deletion_blocker(&env.pool, &task.key).await.unwrap();

    assert_eq!(blocker, None);
}

// Scenario "Not deletable" (`task-ui`, "Delete action"): a running subtask blocks the delete;
// the blocker names it with its status, for the tooltip "DF-21 is still running".
#[tokio::test]
async fn a_running_subtask_blocks_with_its_key_and_status() {
    let env = env().await;
    let parent = env.task_in(None, TaskStatus::Completed).await;
    let subtask = env.task_in(Some(parent.id), TaskStatus::Running).await;

    let blocker = deletion_blocker(&env.pool, &parent.key)
        .await
        .unwrap()
        .unwrap();

    assert_eq!(
        blocker.precondition,
        DeletePrecondition::OpenTask(subtask.key.clone())
    );
    assert_eq!(blocker.status, Some(TaskStatus::Running));
}

// A waiting subtask blocks too, with its own status.
#[tokio::test]
async fn a_waiting_subtask_blocks_with_its_status() {
    let env = env().await;
    let parent = env.task_in(None, TaskStatus::Completed).await;
    let subtask = env.task_in(Some(parent.id), TaskStatus::Waiting).await;

    let blocker = deletion_blocker(&env.pool, &parent.key)
        .await
        .unwrap()
        .unwrap();

    assert_eq!(
        blocker.precondition,
        DeletePrecondition::OpenTask(subtask.key.clone())
    );
    assert_eq!(blocker.status, Some(TaskStatus::Waiting));
}

// A non-terminal run of the task itself blocks, naming the run.
#[tokio::test]
async fn a_non_terminal_run_blocks_with_its_number() {
    let env = env().await;
    let task = env.task_in(None, TaskStatus::Cancelled).await;
    env.run(&task, 2, "finalizing").await;

    let blocker = deletion_blocker(&env.pool, &task.key)
        .await
        .unwrap()
        .unwrap();

    assert_eq!(
        blocker.precondition,
        DeletePrecondition::ActiveRun(task.key.clone(), 2)
    );
}

// A chat that is not archived blocks; an archived chat without a live run does not.
#[tokio::test]
async fn a_chat_must_be_archived() {
    let env = env().await;
    let (chat, _) = create_chat(
        &env.pool,
        NewChat {
            project_id: env.project,
            persona_id: env.persona,
            author: crate::tasks::tests::human(),
            text: "Plan it".into(),
        },
    )
    .await
    .unwrap();

    let blocker = deletion_blocker(&env.pool, &chat.key)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        blocker.precondition,
        DeletePrecondition::ChatNotArchived(chat.key.clone())
    );

    let chat = env.archived_chat().await;
    let blocker = deletion_blocker(&env.pool, &chat.key).await.unwrap();
    assert_eq!(blocker, None);
}

// An already deleted task blocks with `AlreadyDeleted` and no status.
#[tokio::test]
async fn an_already_deleted_task_blocks() {
    let env = env().await;
    let task = env.task_in(None, TaskStatus::Completed).await;
    env.run(&task, 1, "succeeded").await;
    delete(&env.pool, &task.key, &manual(), DeletePolicy::Manual)
        .await
        .unwrap();

    let blocker = deletion_blocker(&env.pool, &task.key)
        .await
        .unwrap()
        .unwrap();

    assert_eq!(blocker.precondition, DeletePrecondition::AlreadyDeleted);
    assert_eq!(blocker.status, None);
}

// An unknown key is an error, not a blocker.
#[tokio::test]
async fn an_unknown_key_is_not_found() {
    let env = env().await;
    let key: TaskKey = "DF-999".parse().unwrap();

    let error = deletion_blocker(&env.pool, &key).await.unwrap_err();

    assert!(matches!(error, DbError::NotFound(_)), "{error}");
}
