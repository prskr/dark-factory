//! Tests of the `tasks_maintain_closed_at` trigger (change `task-retention`, design D3, spec
//! "Closed time"): the closed time is set when a task enters `completed`, `cancelled` or
//! `failed` (a chat: when it is archived) and cleared when it leaves that state, whichever
//! df-db module writes the change.

use std::collections::HashMap;

use df_core::run_transition::RunEnd;
use df_core::{RunId, RunOutcome, StatusSet, TaskId, TaskStatus};
use sqlx::PgPool;

use super::tree::{Env, env};
use super::*;
use super::{human, status_of};
use crate::chats::{NewChat, archive_chat, create_chat, unarchive_chat};
use crate::run_events::RunEnv;
use crate::task_events::set_status_for_test;

async fn closed_at(pool: &PgPool, task: TaskId) -> Option<Timestamp> {
    sqlx::query_scalar::<_, Option<jiff_sqlx::Timestamp>>(
        "SELECT closed_at FROM tasks WHERE id = $1",
    )
    .bind(task.as_uuid())
    .fetch_one(pool)
    .await
    .unwrap()
    .map(Into::into)
}

/// A `running` run of the task.
async fn running_run(env: &Env, task: &TaskRow) -> RunId {
    let id = RunId::new();
    sqlx::query(
        "INSERT INTO runs (id, task_id, number, state, pod_ip) VALUES ($1, $2, 1, 'running', '10.0.0.1')",
    )
    .bind(id.as_uuid())
    .bind(task.id.as_uuid())
    .execute(&env.pool)
    .await
    .unwrap();
    id
}

/// An idle chat: its first message is delivered and it is `waiting`, so it can be archived.
async fn waiting_chat(env: &Env) -> TaskRow {
    let (chat, first) = create_chat(
        &env.pool,
        NewChat {
            project_id: env.project,
            persona_id: env.persona,
            author: human(),
            text: "Plan it".into(),
        },
    )
    .await
    .unwrap();
    let run = running_run(env, &chat).await;
    mark_prompt_delivered(&env.pool, chat.id, first.id, run)
        .await
        .unwrap();
    set_status_for_test(&env.pool, chat.id, TaskStatus::Waiting).await;
    chat
}

// Scenario "Closed time" (`task-retention`): a board member marks the task done (`tasks`).
#[tokio::test]
async fn marking_a_task_done_sets_the_closed_time() {
    let env = env().await;
    let task = env.task(None, None, None).await.unwrap();
    // A queued task cannot be marked done; the wait is the setup, the mark is the write under test.
    set_status_for_test(&env.pool, task.id, TaskStatus::Waiting).await;
    assert_eq!(closed_at(&env.pool, task.id).await, None);

    mark_task_done(&env.pool, task.id, &HashMap::new(), true, human())
        .await
        .unwrap();

    assert_eq!(status_of(&env.pool, task.id).await, TaskStatus::Completed);
    assert!(closed_at(&env.pool, task.id).await.is_some());
}

// Scenario "Closed time": a board member cancels the task (`tasks`).
#[tokio::test]
async fn cancelling_a_task_sets_the_closed_time() {
    let env = env().await;
    let task = env.task(None, None, None).await.unwrap();

    cancel_task(&env.pool, task.id, human()).await.unwrap();

    assert_eq!(status_of(&env.pool, task.id).await, TaskStatus::Cancelled);
    assert!(closed_at(&env.pool, task.id).await.is_some());
}

// Scenario "Closed time": the run of the task fails (`run_events`).
#[tokio::test]
async fn a_failed_run_sets_the_closed_time() {
    let env = env().await;
    let task = env.task(None, None, None).await.unwrap();
    let run = running_run(&env, &task).await;

    crate::runs::end_run(
        &env.pool,
        &RunEnd::failure(run, RunOutcome::Failed, "boom"),
        &RunEnv::none(),
    )
    .await
    .unwrap();

    assert_eq!(status_of(&env.pool, task.id).await, TaskStatus::Failed);
    assert!(closed_at(&env.pool, task.id).await.is_some());
}

// Scenario "Reopened task" (`task-retention`): a message reopens a cancelled task and clears
// the closed time; cancelling again sets a new one.
#[tokio::test]
async fn a_message_reopens_a_cancelled_task_and_clears_the_closed_time() {
    let env = env().await;
    let task = env.task(None, None, None).await.unwrap();
    cancel_task(&env.pool, task.id, human()).await.unwrap();
    let first = closed_at(&env.pool, task.id).await.unwrap();

    queue_message(
        &env.pool,
        task.id,
        human(),
        vec![text_block("again".to_owned(), false)],
    )
    .await
    .unwrap();

    assert_eq!(status_of(&env.pool, task.id).await, TaskStatus::Queued);
    assert_eq!(closed_at(&env.pool, task.id).await, None);

    cancel_task(&env.pool, task.id, human()).await.unwrap();
    let second = closed_at(&env.pool, task.id).await.unwrap();
    assert!(second > first, "{first} then {second}");
}

// Scenario "Closed time": a chat is closed when it is archived (`chats`) and open again when
// it is unarchived.
#[tokio::test]
async fn archiving_a_chat_sets_the_closed_time_and_unarchiving_clears_it() {
    let env = env().await;
    let chat = waiting_chat(&env).await;
    assert_eq!(closed_at(&env.pool, chat.id).await, None);

    archive_chat(&env.pool, chat.id, human()).await.unwrap();
    assert!(closed_at(&env.pool, chat.id).await.is_some());

    unarchive_chat(&env.pool, chat.id, human()).await.unwrap();
    assert_eq!(closed_at(&env.pool, chat.id).await, None);
}

// The trigger leaves the closed time alone when the task stays closed (completed -> failed) and
// on updates that change neither the status nor the archive record (a rename).
#[tokio::test]
async fn the_closed_time_survives_closed_to_closed_changes_and_renames() {
    let env = env().await;
    let task = env.task(None, None, None).await.unwrap();
    set_status_for_test(&env.pool, task.id, TaskStatus::Waiting).await;
    mark_task_done(&env.pool, task.id, &HashMap::new(), true, human())
        .await
        .unwrap();
    let closed = closed_at(&env.pool, task.id).await.unwrap();

    set_status_for_test(&env.pool, task.id, TaskStatus::Failed).await;
    assert_eq!(closed_at(&env.pool, task.id).await, Some(closed));

    rename_task(&env.pool, task.id, human(), "New title")
        .await
        .unwrap();
    assert_eq!(closed_at(&env.pool, task.id).await, Some(closed));
}

// The status list of the trigger is a literal (a trigger cannot bind a parameter), so a test
// pins it to `TaskStatus::DONE` like the partial index predicates are pinned.
#[tokio::test]
async fn the_trigger_lists_the_done_statuses() {
    let env = env().await;
    let definition: String =
        sqlx::query_scalar("SELECT pg_get_functiondef('tasks_maintain_closed_at()'::regprocedure)")
            .fetch_one(&env.pool)
            .await
            .unwrap();
    let literals: std::collections::BTreeSet<String> = definition
        .split('\'')
        .skip(1)
        .step_by(2)
        .map(ToString::to_string)
        .collect();
    // Every quoted literal that is a task status, among them exactly the Done statuses.
    let all: std::collections::BTreeSet<String> = StatusSet::Active
        .statuses()
        .iter()
        .chain(TaskStatus::DONE)
        .map(|s| s.as_str().to_owned())
        .collect();
    let listed: std::collections::BTreeSet<String> = literals.intersection(&all).cloned().collect();
    let done: std::collections::BTreeSet<String> = TaskStatus::DONE
        .iter()
        .map(|s| s.as_str().to_owned())
        .collect();
    assert_eq!(listed, done);
}
