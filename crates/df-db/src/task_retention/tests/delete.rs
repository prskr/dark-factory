use df_core::system_reason;

use super::*;
use crate::tasks::queue_message;

// --- Section 3.1: tests of `delete_task` (change `task-retention`): the preconditions of spec
// "Deletable tasks", the tombstone fields of design D1, the subtree of design D7, the audit
// entries of design D10 and the concurrency rules of design D3 ---

// Scenario "Completed task" (`task-retention`, "Deletable tasks"): a completed task without a
// run in progress is deleted, with or without a retention period (delete_task never reads one).
#[tokio::test]
async fn a_completed_task_is_deleted() {
    let env = env().await;
    let principal = manual();
    let task = env.task_in(None, TaskStatus::Completed).await;
    env.run(&task, 1, "succeeded").await;

    let deleted = delete(&env.pool, &task.key, &principal, DeletePolicy::Manual)
        .await
        .unwrap();

    assert_eq!(deleted, vec![task.key.clone()]);
    let (deleted_at, deleted_by) = tombstone_of(&env.pool, task.id).await;
    assert!(deleted_at);
    assert_eq!(deleted_by, Some(serde_json::to_value(&principal).unwrap()));
}

// Scenario "Open subtask": the delete of a completed task is rejected while its subtask is
// open, naming the subtask.
#[tokio::test]
async fn an_open_subtask_rejects_the_delete_and_is_named() {
    let env = env().await;
    let parent = env.task_in(None, TaskStatus::Completed).await;
    let subtask = env.task_in(Some(parent.id), TaskStatus::Waiting).await;

    let error = delete(&env.pool, &parent.key, &manual(), DeletePolicy::Manual)
        .await
        .unwrap_err();

    assert!(
        matches!(
            &error,
            DbError::NotDeletable {
                reason: DeletePrecondition::OpenTask(key),
                ..
            } if *key == subtask.key
        ),
        "{error}"
    );
    let (deleted_at, _) = tombstone_of(&env.pool, parent.id).await;
    assert!(!deleted_at, "a rejected delete changes nothing");
}

// Scenario "Open task deeper in the tree": an open task two levels down rejects the delete and
// is named.
#[tokio::test]
async fn an_open_task_two_levels_down_rejects_the_delete_and_is_named() {
    let env = env().await;
    let root = env.task_in(None, TaskStatus::Completed).await;
    let child = env.task_in(Some(root.id), TaskStatus::Completed).await;
    let grandchild = env.task_in(Some(child.id), TaskStatus::Running).await;

    let error = delete(&env.pool, &root.key, &manual(), DeletePolicy::Manual)
        .await
        .unwrap_err();

    assert!(
        matches!(
            &error,
            DbError::NotDeletable {
                reason: DeletePrecondition::OpenTask(key),
                ..
            } if *key == grandchild.key
        ),
        "{error}"
    );
}

// Scenario "Chat not archived": a chat that is not archived is rejected; an archived chat is
// deleted.
#[tokio::test]
async fn a_chat_must_be_archived_to_be_deleted() {
    let env = env().await;
    let (chat, _) = create_chat(
        &env.pool,
        NewChat {
            project_id: env.project,
            persona_id: env.persona,
            author: manual(),
            text: "Plan it".into(),
        },
    )
    .await
    .unwrap();

    let error = delete(&env.pool, &chat.key, &manual(), DeletePolicy::Manual)
        .await
        .unwrap_err();
    assert!(
        matches!(
            &error,
            DbError::NotDeletable {
                reason: DeletePrecondition::ChatNotArchived(key),
                ..
            } if *key == chat.key
        ),
        "{error}"
    );

    let archived = env.archived_chat().await;
    let deleted = delete(&env.pool, &archived.key, &manual(), DeletePolicy::Manual)
        .await
        .unwrap();
    assert_eq!(deleted, vec![archived.key.clone()]);
}

// Scenario "Run still finalizing": a closed task whose run is not terminal is rejected, naming
// the run.
#[tokio::test]
async fn a_non_terminal_run_rejects_the_delete_and_is_named() {
    let env = env().await;
    let task = env.task_in(None, TaskStatus::Cancelled).await;
    env.run(&task, 1, "succeeded").await;
    env.run(&task, 2, "finalizing").await;

    let error = delete(&env.pool, &task.key, &manual(), DeletePolicy::Manual)
        .await
        .unwrap_err();

    assert!(
        matches!(
            &error,
            DbError::NotDeletable {
                reason: DeletePrecondition::ActiveRun(key, 2),
                ..
            } if *key == task.key
        ),
        "{error}"
    );
}

// A task that is already deleted is rejected.
#[tokio::test]
async fn an_already_deleted_task_is_rejected() {
    let env = env().await;
    let task = env.task_in(None, TaskStatus::Completed).await;
    delete(&env.pool, &task.key, &manual(), DeletePolicy::Manual)
        .await
        .unwrap();

    let error = delete(&env.pool, &task.key, &manual(), DeletePolicy::Manual)
        .await
        .unwrap_err();
    assert!(
        matches!(
            &error,
            DbError::NotDeletable {
                reason: DeletePrecondition::AlreadyDeleted,
                ..
            }
        ),
        "{error}"
    );
}

// Scenario "Deleted task keeps its identity" and "Run kept" (spec "Tombstone", "Run
// tombstones", design D1): the long texts of the task and its runs are cleared, the identifying
// fields stay.
#[tokio::test]
async fn the_tombstone_clears_the_long_texts_and_keeps_the_identity() {
    let env = env().await;
    let task = env.task_in(None, TaskStatus::Completed).await;
    sqlx::query(
        "UPDATE tasks SET completion_summary = 'done', status_line = 'working', \
         pr_body = 'body', pr_number = 42, pr_url = 'https://forge/pr/42', \
         harness_session_id = 'session' WHERE id = $1",
    )
    .bind(task.id.as_uuid())
    .execute(&env.pool)
    .await
    .unwrap();
    let run = env.run(&task, 1, "succeeded").await;
    sqlx::query(
        "UPDATE runs SET detail = 'detail', completion_summary = 'summary', \
         harness_session_id = 'session', pod_ip = '10.0.0.1', outcome = 'completed', \
         ended_at = now() WHERE id = $1",
    )
    .bind(run.as_uuid())
    .execute(&env.pool)
    .await
    .unwrap();

    delete(&env.pool, &task.key, &manual(), DeletePolicy::Manual)
        .await
        .unwrap();

    let row = sqlx::query_as::<
        _,
        (
            String,
            String,
            String,
            String,
            Option<String>,
            Option<i64>,
            String,
            String,
        ),
    >(
        "SELECT title, status, description, completion_summary, pr_body, pr_number, \
         status_line, harness_session_id FROM tasks WHERE id = $1",
    )
    .bind(task.id.as_uuid())
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(row.0, "T", "the title stays");
    assert_eq!(row.1, "completed", "the status stays");
    assert_eq!(row.2, "", "the description is cleared");
    assert_eq!(row.3, "", "the completion summary is cleared");
    assert_eq!(row.4, None, "the PR body is cleared");
    assert_eq!(row.5, Some(42), "the PR number stays");
    assert_eq!(row.6, "", "the status line is cleared");
    assert_eq!(row.7, "", "the harness session id is cleared");

    let run_row = sqlx::query_as::<
        _,
        (
            i64,
            String,
            Option<String>,
            String,
            String,
            String,
            Option<String>,
            Option<jiff_sqlx::Timestamp>,
        ),
    >(
        "SELECT number, state, outcome, detail, completion_summary, harness_session_id, \
         pod_ip, ended_at FROM runs WHERE id = $1",
    )
    .bind(run.as_uuid())
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(run_row.0, 1, "the run number stays");
    assert_eq!(run_row.1, "succeeded", "the run state stays");
    assert_eq!(run_row.2.as_deref(), Some("completed"), "the outcome stays");
    assert_eq!(run_row.3, "", "the detail is cleared");
    assert_eq!(run_row.4, "", "the run completion summary is cleared");
    assert_eq!(run_row.5, "", "the run harness session id is cleared");
    assert_eq!(run_row.6, None, "the pod ip is cleared");
    assert!(run_row.7.is_some(), "the run timestamps stay");
}

// Scenario "Parent deleted" (spec "Subtasks are deleted with their parent", design D7): a
// three-level subtree is deleted in one transaction, each task with its own audit entry, and
// the subtasks name the task the deletion started from.
#[tokio::test]
async fn a_three_level_subtree_is_deleted_with_one_audit_entry_each() {
    let env = env().await;
    let root = env.task_in(None, TaskStatus::Completed).await;
    let child = env.task_in(Some(root.id), TaskStatus::Completed).await;
    let grandchild = env.task_in(Some(child.id), TaskStatus::Cancelled).await;

    let deleted = delete(&env.pool, &root.key, &manual(), DeletePolicy::Manual)
        .await
        .unwrap();

    assert_eq!(
        deleted,
        vec![root.key.clone(), child.key.clone(), grandchild.key.clone()]
    );
    for task in [&root, &child, &grandchild] {
        let (deleted_at, _) = tombstone_of(&env.pool, task.id).await;
        assert!(deleted_at, "{} is deleted", task.key);
    }
    let audits = delete_audits(&env.pool).await;
    assert_eq!(audits.len(), 3);
    let by_id: std::collections::HashMap<_, _> = audits
        .iter()
        .map(|(id, actor, details)| (id.as_str(), (actor, details)))
        .collect();
    let root_details = by_id[root.key.to_string().as_str()].1;
    assert_eq!(root_details["deleted_with"], serde_json::Value::Null);
    for subtask in [&child, &grandchild] {
        let details = by_id[subtask.key.to_string().as_str()].1;
        assert_eq!(
            details["deleted_with"],
            serde_json::json!(root.key.to_string()),
            "{} names the task the deletion started from",
            subtask.key
        );
    }
}

// Scenario "Subtask deleted alone": deleting a subtask deletes its subtree and leaves its
// parent.
#[tokio::test]
async fn a_subtask_deleted_alone_leaves_its_parent() {
    let env = env().await;
    let parent = env.task_in(None, TaskStatus::Completed).await;
    let subtask = env.task_in(Some(parent.id), TaskStatus::Completed).await;
    let grandchild = env.task_in(Some(subtask.id), TaskStatus::Failed).await;

    let deleted = delete(&env.pool, &subtask.key, &manual(), DeletePolicy::Manual)
        .await
        .unwrap();

    assert_eq!(deleted, vec![subtask.key.clone(), grandchild.key.clone()]);
    let (parent_deleted, _) = tombstone_of(&env.pool, parent.id).await;
    assert!(!parent_deleted, "the parent stays");
    let (subtask_deleted, _) = tombstone_of(&env.pool, subtask.id).await;
    assert!(subtask_deleted);
    let audits = delete_audits(&env.pool).await;
    assert_eq!(audits.len(), 2);
    // The subtask is the root of this deletion: no `deleted_with`.
    assert_eq!(audits[0].2["deleted_with"], serde_json::Value::Null);
    assert_eq!(
        audits[1].2["deleted_with"],
        serde_json::json!(subtask.key.to_string())
    );
}

// Scenario "Deletion audit" (design D10): the audit entry names the kind, the project and the
// policy; a retention deletion names the period and its source, and the actor is the system
// principal with reason `retention`.
#[tokio::test]
async fn the_audit_entry_names_the_policy_and_the_actor() {
    let env = env().await;
    let principal = manual();
    let manual_task = env.task_in(None, TaskStatus::Completed).await;
    delete(
        &env.pool,
        &manual_task.key,
        &principal,
        DeletePolicy::Manual,
    )
    .await
    .unwrap();
    let retention_task = env.task_in(None, TaskStatus::Completed).await;
    let retention = Principal::system(system_reason::RETENTION);
    delete(
        &env.pool,
        &retention_task.key,
        &retention,
        DeletePolicy::Retention {
            period_days: 90,
            source: PeriodSource::Instance,
        },
    )
    .await
    .unwrap();

    let audits = delete_audits(&env.pool).await;
    assert_eq!(audits.len(), 2);
    let (id, actor, details) = &audits[0];
    assert_eq!(id, &manual_task.key.to_string());
    assert_eq!(actor, &serde_json::to_value(&principal).unwrap());
    assert_eq!(
        details,
        &serde_json::json!({
            "kind": "task",
            "project": "DF",
            "policy": "manual",
        })
    );
    let (id, actor, details) = &audits[1];
    assert_eq!(id, &retention_task.key.to_string());
    assert_eq!(actor, &serde_json::to_value(&retention).unwrap());
    assert_eq!(
        details,
        &serde_json::json!({
            "kind": "task",
            "project": "DF",
            "policy": "retention",
            "period_days": 90,
            "source": "instance",
        })
    );
}

// Scenario "Subtask reopened at the same time", first commit order: the reopen commits first,
// the delete sees the open subtask and is rejected naming it.
#[tokio::test]
async fn a_reopen_that_commits_first_rejects_the_delete() {
    let env = env().await;
    let parent = env.task_in(None, TaskStatus::Completed).await;
    let subtask = env.task_in(Some(parent.id), TaskStatus::Cancelled).await;

    queue_message(
        &env.pool,
        subtask.id,
        manual(),
        vec![df_proto::transcript::v1::ContentBlock::text("again")],
    )
    .await
    .unwrap();

    let error = delete(&env.pool, &parent.key, &manual(), DeletePolicy::Manual)
        .await
        .unwrap_err();
    assert!(
        matches!(
            &error,
            DbError::NotDeletable {
                reason: DeletePrecondition::OpenTask(key),
                ..
            } if *key == subtask.key
        ),
        "{error}"
    );
}

// Scenario "Subtask reopened at the same time", second commit order: the delete commits first,
// the reopen waits for the task row lock and is then rejected with `TaskDeleted`.
#[tokio::test]
async fn a_reopen_that_waits_for_the_delete_is_rejected() {
    let env = env().await;
    let parent = env.task_in(None, TaskStatus::Completed).await;
    let subtask = env.task_in(Some(parent.id), TaskStatus::Cancelled).await;

    // The delete holds the subtree locks (as `lock_subtree` takes them) while the reopen queues
    // behind the subtask's row lock.
    let mut tx = env.pool.begin().await.unwrap();
    let ids = vec![parent.id.as_uuid(), subtask.id.as_uuid()];
    sqlx::query("SELECT 1 FROM runs WHERE task_id = ANY($1) ORDER BY id FOR UPDATE")
        .bind(ids.clone())
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("SELECT 1 FROM tasks WHERE id = ANY($1) ORDER BY id FOR UPDATE")
        .bind(ids)
        .execute(&mut *tx)
        .await
        .unwrap();

    let pool = env.pool.clone();
    let subtask_id = subtask.id;
    let reopen = tokio::spawn(async move {
        queue_message(
            &pool,
            subtask_id,
            manual(),
            vec![df_proto::transcript::v1::ContentBlock::text("again")],
        )
        .await
    });
    df_test_postgres::wait_for_lock_wait(&env.pool).await;

    let deleted = delete_task(&mut tx, &parent.key, &manual(), DeletePolicy::Manual)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(deleted.len(), 2);

    let error = reopen.await.unwrap().unwrap_err();
    assert!(
        matches!(&error, DbError::TaskDeleted(key) if *key == subtask.key),
        "{error}"
    );
    // The reopen stored nothing.
    let messages: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM task_messages WHERE task_id = $1 AND author->>'kind' = 'human'",
    )
    .bind(subtask.id.as_uuid())
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(messages, 0);
}

// Design D3: a grandchild inserted while the subtree locks are taken is missing from the first
// subtree query; the repeated query finds it once its transaction committed, and the delete is
// rejected naming it.
#[tokio::test]
async fn a_grandchild_inserted_while_the_locks_are_taken_is_seen_and_rejects_the_delete() {
    let env = env().await;
    let root = env.task_in(None, TaskStatus::Completed).await;
    let child = env.task_in(Some(root.id), TaskStatus::Completed).await;

    // The insert holds the foreign-key lock on the child row until it commits.
    let mut insert_tx = env.pool.begin().await.unwrap();
    let mut input = new_task(env.project, env.persona, Some("G"));
    input.parent_id = Some(child.id);
    let (grandchild, _) = crate::tasks::create_task_tx(&mut insert_tx, input)
        .await
        .unwrap();

    let pool = env.pool.clone();
    let root_key = root.key.clone();
    let deleting = tokio::spawn(async move {
        let mut tx = pool.begin().await.unwrap();
        let result = delete_task(&mut tx, &root_key, &manual(), DeletePolicy::Manual).await;
        // Roll back either way: the test asserts the error, not a commit.
        result
    });
    // The delete has run its first subtree query and waits for the child's row lock.
    df_test_postgres::wait_for_lock_wait(&env.pool).await;
    insert_tx.commit().await.unwrap();

    let error = deleting.await.unwrap().unwrap_err();
    assert!(
        matches!(
            &error,
            DbError::NotDeletable {
                reason: DeletePrecondition::OpenTask(key),
                ..
            } if *key == grandchild.key
        ),
        "{error}"
    );
    let (root_deleted, _) = tombstone_of(&env.pool, root.id).await;
    assert!(!root_deleted, "a rejected delete changes nothing");
}

// Design D8: the delete confirmation lists the whole subtree that the delete removes, at every
// depth, not only the direct subtasks.
#[tokio::test]
async fn the_delete_confirmation_lists_the_whole_subtree() {
    let env = env().await;
    let parentless = env.task_in(None, TaskStatus::Completed).await;
    let child = env
        .task_in(Some(parentless.id), TaskStatus::Completed)
        .await;
    let grandchild = env.task_in(Some(child.id), TaskStatus::Completed).await;

    let subtree = crate::task_views::deletion_subtree(&env.pool, &parentless.key)
        .await
        .unwrap();

    assert_eq!(
        subtree
            .iter()
            .map(|item| (item.key.as_str(), item.depth))
            .collect::<Vec<_>>(),
        [
            (child.key.to_string().as_str(), 1),
            (grandchild.key.to_string().as_str(), 2),
        ],
        "the grandchild is listed, not only the direct subtask"
    );
    assert_eq!(subtree[0].title, child.title);
    assert_eq!(subtree[1].title, grandchild.title);
}
