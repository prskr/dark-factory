//! Tests of cancelling a subtree (`task-tree` "Cancelling a subtree").

use std::time::Duration;

use df_core::TaskStatus;
use df_core::run_transition::RunEnd;

use super::tree::{Env, env};
use super::*;
use super::{audit_count, child_ended_messages, human, new_task, status_of};
use crate::run_events::RunEnv;

async fn stored(env: &Env, task: &TaskRow) -> TaskStatus {
    status_of(&env.pool, task.id).await
}

/// A `running` run of the task; `true` once a stop was requested on it.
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

async fn stop_requested(env: &Env, run: RunId) -> bool {
    sqlx::query_scalar("SELECT stop_requested_at IS NOT NULL FROM runs WHERE id = $1")
        .bind(run.as_uuid())
        .fetch_one(&env.pool)
        .await
        .unwrap()
}

async fn cancel(env: &Env, task: &TaskRow) -> Result<(), DbError> {
    cancel_task(&env.pool, task.id, human()).await
}

// Scenario "Feature cancelled".
#[tokio::test]
async fn cancelling_a_task_cancels_its_open_descendants_and_stops_their_runs() {
    let env = env().await;
    let feature = env.task(None, None, None).await.unwrap();
    let running = env.task(Some(feature.id), None, None).await.unwrap();
    let waiting = env.task(Some(feature.id), None, None).await.unwrap();
    let grandchild = env.task(Some(running.id), None, None).await.unwrap();
    env.set_status(&waiting, TaskStatus::AwaitingDependencies)
        .await;
    let run = running_run(&env, &running).await;

    cancel(&env, &feature).await.unwrap();

    for task in [&feature, &running, &waiting, &grandchild] {
        assert_eq!(
            stored(&env, task).await,
            TaskStatus::Cancelled,
            "{}",
            task.key
        );
    }
    assert!(stop_requested(&env, run).await);
    assert_eq!(audit_count(&env.pool, "task.cancel").await, 4);
    assert!(child_ended_messages(&env.pool, feature.id).await.is_empty());
    assert!(child_ended_messages(&env.pool, running.id).await.is_empty());
}

#[tokio::test]
async fn descendants_are_audited_with_the_task_that_took_them_along() {
    let env = env().await;
    let feature = env.task(None, None, None).await.unwrap();
    let child = env.task(Some(feature.id), None, None).await.unwrap();

    cancel(&env, &feature).await.unwrap();

    let via = |task: &TaskRow| {
        let (pool, id) = (env.pool.clone(), task.id.to_string());
        async move {
            sqlx::query_scalar::<_, Option<String>>(
                "SELECT details ->> 'via' FROM audit_log
                 WHERE action = 'task.cancel' AND resource_id = $1",
            )
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap()
        }
    };
    assert_eq!(via(&feature).await, None);
    assert_eq!(via(&child).await.as_deref(), Some("DF-1"));
}

// The parent of the cancelled task is woken as for any cancel.
#[tokio::test]
async fn the_parent_of_the_cancelled_task_is_woken_once() {
    let env = env().await;
    let parent = env.task(None, None, None).await.unwrap();
    let feature = env.task(Some(parent.id), None, None).await.unwrap();
    env.task(Some(feature.id), None, None).await.unwrap();
    env.set_status(&parent, TaskStatus::Waiting).await;

    cancel(&env, &feature).await.unwrap();

    let woken = child_ended_messages(&env.pool, parent.id).await;
    assert_eq!(woken.len(), 1, "{woken:?}");
    assert!(woken[0].contains("DF-2") && woken[0].contains("was cancelled"));
}

// Scenario "Done subtask stays done".
#[tokio::test]
async fn finished_descendants_are_left_alone() {
    let env = env().await;
    let feature = env.task(None, None, None).await.unwrap();
    let done = env.task(Some(feature.id), None, None).await.unwrap();
    let failed = env.task(Some(feature.id), None, None).await.unwrap();
    let cancelled = env.task(Some(feature.id), None, None).await.unwrap();
    env.set_status(&done, TaskStatus::Completed).await;
    env.set_status(&failed, TaskStatus::Failed).await;
    env.set_status(&cancelled, TaskStatus::Cancelled).await;

    cancel(&env, &feature).await.unwrap();

    assert_eq!(stored(&env, &done).await, TaskStatus::Completed);
    assert_eq!(stored(&env, &failed).await, TaskStatus::Failed);
    assert_eq!(audit_count(&env.pool, "task.cancel").await, 1);
}

#[tokio::test]
async fn an_open_task_below_a_done_one_is_cancelled_too() {
    let env = env().await;
    let feature = env.task(None, None, None).await.unwrap();
    let done = env.task(Some(feature.id), None, None).await.unwrap();
    let below = env.task(Some(done.id), None, None).await.unwrap();
    env.set_status(&done, TaskStatus::Completed).await;

    cancel(&env, &feature).await.unwrap();

    assert_eq!(stored(&env, &done).await, TaskStatus::Completed);
    assert_eq!(stored(&env, &below).await, TaskStatus::Cancelled);
}

// Scenario "Dependent outside the subtree".
#[tokio::test]
async fn a_dependent_outside_the_subtree_keeps_waiting() {
    let env = env().await;
    let feature = env.task(None, None, None).await.unwrap();
    let child = env.task(Some(feature.id), None, None).await.unwrap();
    let mut input = new_task(env.project, env.persona, Some("Dependent"));
    input.depends_on = vec![NewDependency {
        key: child.key.clone(),
        kind: DependencyKind::Done,
    }];
    let (dependent, _) = create_task(&env.pool, input).await.unwrap();

    cancel(&env, &feature).await.unwrap();

    assert_eq!(
        stored(&env, &dependent).await,
        TaskStatus::AwaitingDependencies
    );
}

#[tokio::test]
async fn a_final_root_is_rejected_and_its_descendants_stay() {
    let env = env().await;
    let feature = env.task(None, None, None).await.unwrap();
    let child = env.task(Some(feature.id), None, None).await.unwrap();
    env.set_status(&feature, TaskStatus::Completed).await;

    let err = cancel(&env, &feature).await.unwrap_err();

    assert!(matches!(err, DbError::Conflict(_)), "{err:?}");
    assert_ne!(stored(&env, &child).await, TaskStatus::Cancelled);
}

// A run end of a descendant races with the cancel of the subtree: both orders finish.
#[tokio::test]
async fn a_run_end_of_a_descendant_and_the_subtree_cancel_do_not_deadlock() {
    let env = env().await;
    let env = &env;
    for round in 0..6 {
        let feature = env.task(None, None, None).await.unwrap();
        let child = env.task(Some(feature.id), None, None).await.unwrap();
        let grandchild = env.task(Some(child.id), None, None).await.unwrap();
        let run = running_run(env, &grandchild).await;
        let end = RunEnd::failure(run, df_core::RunOutcome::Failed, "boom");
        let run_env = RunEnv::none();

        let cancelling = cancel(env, &feature);
        let ending = async {
            // Alternate which side starts first.
            if round % 2 == 0 {
                tokio::task::yield_now().await;
            }
            crate::runs::end_run(&env.pool, &end, &run_env).await
        };
        let (cancelled, ended) = tokio::time::timeout(Duration::from_secs(20), async {
            tokio::join!(cancelling, ending)
        })
        .await
        .expect("no deadlock");

        cancelled.unwrap();
        ended.unwrap();
        assert_eq!(stored(env, &feature).await, TaskStatus::Cancelled);
        // Whichever came first: a descendant whose run ended first stays failed.
        let below = stored(env, &grandchild).await;
        assert!(
            matches!(below, TaskStatus::Cancelled | TaskStatus::Failed),
            "round {round}: {below}"
        );
        assert!(child_ended_messages(&env.pool, feature.id).await.is_empty());
    }
}

// The cancel by the agent of the parent (`task-delegation` "Parent cancels its own subtask").

fn parent_agent(env: &Env, parent: &TaskRow) -> Principal {
    Principal::agent(env.persona, "Linus", None, parent.id)
}

async fn cancel_by_agent(
    env: &Env,
    parent: &TaskRow,
    child: &TaskRow,
    reason: &str,
) -> Result<df_core::task_transition::ChildEnded, DbError> {
    cancel_subtask(
        &env.pool,
        env.project,
        parent.id,
        &child.key,
        reason,
        parent_agent(env, parent),
    )
    .await
}

/// The actor and the details of the `task.cancel` entries of the task.
async fn cancel_entries(env: &Env, task: &TaskRow) -> Vec<(Principal, serde_json::Value)> {
    let rows: Vec<(serde_json::Value, serde_json::Value)> = sqlx::query_as(
        "SELECT actor, details FROM audit_log WHERE action = 'task.cancel' AND resource_id = $1",
    )
    .bind(task.id.to_string())
    .fetch_all(&env.pool)
    .await
    .unwrap();
    rows.into_iter()
        .map(|(actor, details)| (serde_json::from_value(actor).unwrap(), details))
        .collect()
}

// Scenario "Subtask not needed any more".
#[tokio::test]
async fn the_parents_agent_cancels_a_running_subtask_with_its_reason_in_the_audit_entry() {
    let env = env().await;
    let parent = env.task(None, None, None).await.unwrap();
    let child = env.task(Some(parent.id), None, None).await.unwrap();
    env.set_status(&parent, TaskStatus::Running).await;
    env.set_status(&child, TaskStatus::Running).await;
    let run = running_run(&env, &child).await;

    let told = cancel_by_agent(&env, &parent, &child, "DF-32 covers this")
        .await
        .unwrap();

    assert_eq!(stored(&env, &child).await, TaskStatus::Cancelled);
    assert!(stop_requested(&env, run).await);
    assert_eq!(told.key, child.key.to_string());
    let [(actor, details)] = &cancel_entries(&env, &child).await[..] else {
        panic!("one entry");
    };
    assert_eq!(*actor, parent_agent(&env, &parent));
    assert_eq!(details["reason"], "DF-32 covers this");
}

// Scenarios "Pull request and descendants" and "Chat cancels a task": no job for the forge,
// descendants audited with `via`, and no message for the parent, a chat here.
#[tokio::test]
async fn a_cancelled_subtask_with_a_pull_request_takes_its_descendants_along_and_wakes_nobody() {
    let env = env().await;
    let (chat, _) = crate::chats::create_chat(
        &env.pool,
        crate::chats::NewChat {
            project_id: env.project,
            persona_id: env.persona,
            author: human(),
            text: "Plan".into(),
        },
    )
    .await
    .unwrap();
    let child = env.task(Some(chat.id), None, None).await.unwrap();
    let below = env.task(Some(child.id), None, None).await.unwrap();
    env.set_pr(&child).await;
    env.set_status(&child, TaskStatus::InReview).await;
    env.set_status(&below, TaskStatus::Waiting).await;
    let jobs = |env: &Env| {
        let pool = env.pool.clone();
        async move {
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM outbox")
                .fetch_one(&pool)
                .await
                .unwrap()
        }
    };
    let before = jobs(&env).await;

    cancel_by_agent(&env, &chat, &child, "not needed")
        .await
        .unwrap();

    assert_eq!(stored(&env, &child).await, TaskStatus::Cancelled);
    assert_eq!(stored(&env, &below).await, TaskStatus::Cancelled);
    assert_eq!(jobs(&env).await, before);
    let [(_, details)] = &cancel_entries(&env, &below).await[..] else {
        panic!("one entry");
    };
    assert_eq!(details["via"], child.key.to_string());
    assert!(child_ended_messages(&env.pool, chat.id).await.is_empty());
}

// Scenario "Dependent task does not start", and the result names it.
#[tokio::test]
async fn a_task_awaiting_the_cancelled_subtask_stays_waiting_and_the_result_names_it() {
    let env = env().await;
    let parent = env.task(None, None, None).await.unwrap();
    let child = env.task(Some(parent.id), None, None).await.unwrap();
    let mut input = new_task(env.project, env.persona, Some("Dependent"));
    input.parent_id = Some(parent.id);
    input.depends_on = vec![NewDependency {
        key: child.key.clone(),
        kind: DependencyKind::Done,
    }];
    let (dependent, _) = create_task(&env.pool, input).await.unwrap();
    env.set_pr(&child).await;

    let told = cancel_by_agent(&env, &parent, &child, "r").await.unwrap();

    assert_eq!(
        stored(&env, &dependent).await,
        TaskStatus::AwaitingDependencies
    );
    assert_eq!(told.waiting_dependents, [dependent.key.to_string()]);
    assert_eq!(told.pr_url.as_deref(), Some("https://forge/pr/5"));
    assert!(child_ended_messages(&env.pool, parent.id).await.is_empty());
}

// Scenario "Subtask already ended".
#[tokio::test]
async fn a_completed_or_cancelled_subtask_is_refused_without_an_audit_entry() {
    let env = env().await;
    let parent = env.task(None, None, None).await.unwrap();
    for status in [TaskStatus::Completed, TaskStatus::Cancelled] {
        let child = env.task(Some(parent.id), None, None).await.unwrap();
        env.set_status(&child, status).await;

        let err = cancel_by_agent(&env, &parent, &child, "r")
            .await
            .unwrap_err();

        assert!(matches!(err, DbError::Conflict(_)), "{err:?}");
        assert_eq!(stored(&env, &child).await, status);
    }
    assert_eq!(audit_count(&env.pool, "task.cancel").await, 0);
}

// Scenario "Not an own subtask".
#[tokio::test]
async fn only_a_direct_subtask_of_the_calling_task_can_be_cancelled() {
    let env = env().await;
    let root = env.task(None, None, None).await.unwrap();
    let mine = env.task(Some(root.id), None, None).await.unwrap();
    let sibling = env.task(Some(root.id), None, None).await.unwrap();
    let grandchild = env.task(Some(mine.id), None, None).await.unwrap();
    for (caller, target) in [(&mine, &root), (&mine, &sibling), (&root, &grandchild)] {
        let err = cancel_by_agent(&env, caller, target, "r")
            .await
            .unwrap_err();
        assert!(matches!(err, DbError::NotFound(_)), "{err:?}");
        assert_ne!(stored(&env, target).await, TaskStatus::Cancelled);
    }
    assert_eq!(audit_count(&env.pool, "task.cancel").await, 0);
}

// Scenario "Secret in the reason".
#[tokio::test]
async fn a_secret_in_the_reason_is_masked_in_the_audit_entry() {
    let env = env().await;
    let parent = env.task(None, None, None).await.unwrap();
    let child = env.task(Some(parent.id), None, None).await.unwrap();
    let token = "ghp_0123456789abcdefghijklmnopqrstuvwxyz";

    cancel_by_agent(&env, &parent, &child, &format!("token {token} leaked"))
        .await
        .unwrap();

    assert_eq!(stored(&env, &child).await, TaskStatus::Cancelled);
    let [(_, details)] = &cancel_entries(&env, &child).await[..] else {
        panic!("one entry");
    };
    let reason = details["reason"].as_str().unwrap();
    assert!(
        !reason.contains(token) && reason.contains("leaked"),
        "{reason}"
    );
}

// Design D6: a transaction holds the parent's row and then locks the subtask, as "Mark done" of
// the parent does. The cancel of a subtask that never ran must take the parent's row first, or
// the two deadlock.
#[tokio::test]
async fn a_cancel_of_a_subtask_without_a_run_does_not_deadlock_with_a_change_of_its_parent() {
    let env = env().await;
    let parent = env.task(None, None, None).await.unwrap();
    // The parent is older, so a transaction that locks by id takes it first.
    let child = loop {
        let child = env.task(Some(parent.id), None, None).await.unwrap();
        if parent.id < child.id {
            break child;
        }
    };
    let mut changing = env.pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM tasks WHERE id = $1 FOR UPDATE")
        .bind(parent.id.as_uuid())
        .execute(&mut *changing)
        .await
        .unwrap();
    let cancelling = {
        let (pool, project, key) = (env.pool.clone(), env.project, child.key.clone());
        let (parent_id, agent) = (parent.id, parent_agent(&env, &parent));
        tokio::spawn(
            async move { cancel_subtask(&pool, project, parent_id, &key, "r", agent).await },
        )
    };
    df_test_postgres::wait_for_lock_wait(&env.pool).await;

    sqlx::query("SELECT 1 FROM tasks WHERE id = $1 FOR UPDATE")
        .bind(child.id.as_uuid())
        .execute(&mut *changing)
        .await
        .unwrap();
    changing.commit().await.unwrap();

    cancelling.await.unwrap().unwrap();
    assert_eq!(stored(&env, &child).await, TaskStatus::Cancelled);
}
