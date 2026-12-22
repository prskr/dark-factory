use df_core::system_reason;

use super::*;

// --- Section 3.4: the due trees of the retention scan (design D3, D5 step 1, D7, D8) ---

// D5 step 1: retention is on anywhere when the instance or a project has a period; a project
// opt-out ("never") is not a period.
#[tokio::test]
async fn retention_is_on_anywhere_only_with_a_period() {
    let env = env().await;
    assert!(!retention_on_anywhere(&env.pool).await.unwrap());

    env.set_project_period(Some(30), None).await;
    assert!(retention_on_anywhere(&env.pool).await.unwrap());

    env.set_project_period(Some(0), None).await;
    assert!(!retention_on_anywhere(&env.pool).await.unwrap());

    env.set_instance_period(90, None).await;
    assert!(retention_on_anywhere(&env.pool).await.unwrap());
}

// Scenarios "Off by default" and "Due task" (spec "Retention period", "Automatic deletion"):
// without a period nothing is due; with the instance period a long-closed task is due.
#[tokio::test]
async fn the_instance_period_makes_a_long_closed_task_due() {
    let env = env().await;
    let old = env.task_in(None, TaskStatus::Completed).await;
    env.set_closed_at(&old, days_ago(91)).await;
    let recent = env.task_in(None, TaskStatus::Completed).await;
    env.set_closed_at(&recent, days_ago(10)).await;

    // Off by default: no task is deleted automatically.
    assert!(env.due_keys(Timestamp::now()).await.is_empty());

    env.set_instance_period(90, None).await;
    assert_eq!(env.due_keys(Timestamp::now()).await, vec![old.key.clone()]);
}

// Scenario "Project override": the project period wins over the instance period.
#[tokio::test]
async fn a_project_period_overrides_the_instance_period() {
    let env = env().await;
    let other_key: ProjectKey = "OP".parse().unwrap();
    let (other_project, other_persona) = seed_project_and_persona(&env.pool, &other_key, "Ada")
        .await
        .unwrap();
    env.set_instance_period(180, None).await;
    env.set_project_period(Some(30), Some(days_ago(30))).await;

    let own = env.task_in(None, TaskStatus::Completed).await;
    env.set_closed_at(&own, days_ago(31)).await;
    let input = new_task(other_project, other_persona, Some("T"));
    let other = create_task(&env.pool, input).await.unwrap().0;
    env.set_status(&other, TaskStatus::Completed).await;
    env.set_closed_at(&other, days_ago(31)).await;

    // The DF task is due under its 30-day period; the OP task is not due under the 180-day
    // instance period.
    assert_eq!(env.due_keys(Timestamp::now()).await, vec![own.key.clone()]);
}

// Scenario "Project never": a project that opts out is never due.
#[tokio::test]
async fn a_project_that_opts_out_is_never_due() {
    let env = env().await;
    env.set_instance_period(180, None).await;
    env.set_project_period(Some(0), None).await;
    let task = env.task_in(None, TaskStatus::Completed).await;
    env.set_closed_at(&task, days_ago(400)).await;

    assert!(env.due_keys(Timestamp::now()).await.is_empty());
}

// Scenario "Retention turned on": no task is due earlier than 7 days after the change.
#[tokio::test]
async fn turning_retention_on_starts_the_grace() {
    let env = env().await;
    let task = env.task_in(None, TaskStatus::Completed).await;
    env.set_closed_at(&task, days_ago(400)).await;
    env.set_instance_period(180, Some(Timestamp::now())).await;

    assert!(env.due_keys(Timestamp::now()).await.is_empty());
    env.set_instance_period(180, Some(days_ago(8))).await;
    assert_eq!(env.due_keys(Timestamp::now()).await, vec![task.key.clone()]);
}

// Scenario "Project period shortened": due 7 days after the change, not at once.
#[tokio::test]
async fn shortening_a_project_period_starts_the_grace() {
    let env = env().await;
    let task = env.task_in(None, TaskStatus::Completed).await;
    env.set_closed_at(&task, days_ago(60)).await;
    env.set_project_period(Some(30), Some(Timestamp::now()))
        .await;

    assert!(env.due_keys(Timestamp::now()).await.is_empty());
    env.set_project_period(Some(30), Some(days_ago(8))).await;
    assert_eq!(env.due_keys(Timestamp::now()).await, vec![task.key.clone()]);
}

// Scenario "Period made longer": a lengthening change touches no changed-at time, so a task
// closed 100 days ago stays due at once under the 90-day period.
#[tokio::test]
async fn lengthening_a_period_adds_no_grace() {
    let env = env().await;
    let task = env.task_in(None, TaskStatus::Completed).await;
    env.set_closed_at(&task, days_ago(100)).await;
    env.set_project_period(Some(90), None).await;

    assert_eq!(env.due_keys(Timestamp::now()).await, vec![task.key.clone()]);
}

// Scenario "Project switches to the instance default": the grace starts at the project change
// when the inherited period is shorter.
#[tokio::test]
async fn a_project_switching_to_the_instance_default_starts_the_grace() {
    let env = env().await;
    let task = env.task_in(None, TaskStatus::Completed).await;
    env.set_closed_at(&task, days_ago(60)).await;
    env.set_instance_period(30, None).await;
    env.set_project_period(None, Some(Timestamp::now())).await;

    assert!(env.due_keys(Timestamp::now()).await.is_empty());
    env.set_project_period(None, Some(days_ago(8))).await;
    assert_eq!(env.due_keys(Timestamp::now()).await, vec![task.key.clone()]);
}

// Scenario "Kept task" and "Keep audited": a kept task is not due; the hold is audited with the
// new value, and clearing it makes the task due again.
#[tokio::test]
async fn a_kept_task_is_not_due_and_the_hold_is_audited() {
    let env = env().await;
    env.set_instance_period(90, None).await;
    let task = env.task_in(None, TaskStatus::Completed).await;
    env.set_closed_at(&task, days_ago(91)).await;
    let principal = manual();

    set_retention_hold(&env.pool, task.id, true, &principal)
        .await
        .unwrap();
    assert!(env.due_keys(Timestamp::now()).await.is_empty());
    let hold_audits: Vec<(String, serde_json::Value, serde_json::Value)> = sqlx::query_as(
        "SELECT resource_id, actor, details FROM audit_log WHERE action = 'task.retention_hold' ORDER BY id",
    )
    .fetch_all(&env.pool)
    .await
    .unwrap();
    assert_eq!(hold_audits.len(), 1);
    assert_eq!(hold_audits[0].0, task.key.to_string());
    assert_eq!(hold_audits[0].1, serde_json::to_value(&principal).unwrap());
    assert_eq!(hold_audits[0].2, serde_json::json!({ "hold": true }));

    set_retention_hold(&env.pool, task.id, false, &principal)
        .await
        .unwrap();
    assert_eq!(env.due_keys(Timestamp::now()).await, vec![task.key.clone()]);
}

// A hold on a deleted task is refused.
#[tokio::test]
async fn a_hold_on_a_deleted_task_is_refused() {
    let env = env().await;
    let task = deleted_task(&env).await;

    let error = set_retention_hold(&env.pool, task.id, true, &manual())
        .await
        .unwrap_err();
    assert_deleted(&error, &task.key);
}

// Scenario "Kept subtask": a kept subtask keeps its whole tree from automatic deletion.
#[tokio::test]
async fn a_kept_subtask_keeps_the_whole_tree() {
    let env = env().await;
    env.set_instance_period(90, None).await;
    let parent = env.task_in(None, TaskStatus::Completed).await;
    env.set_closed_at(&parent, days_ago(91)).await;
    let subtask = env.task_in(Some(parent.id), TaskStatus::Completed).await;
    env.set_closed_at(&subtask, days_ago(91)).await;
    set_retention_hold(&env.pool, subtask.id, true, &manual())
        .await
        .unwrap();

    assert!(env.due_keys(Timestamp::now()).await.is_empty());
}

// Scenario "Not deletable when due": an open subtask blocks the whole tree.
#[tokio::test]
async fn an_open_subtask_blocks_the_tree() {
    let env = env().await;
    env.set_instance_period(90, None).await;
    let parent = env.task_in(None, TaskStatus::Completed).await;
    env.set_closed_at(&parent, days_ago(91)).await;
    let _subtask = env.task_in(Some(parent.id), TaskStatus::Waiting).await;

    assert!(env.due_keys(Timestamp::now()).await.is_empty());
}

// Scenario "Subtask closed recently": the scan deletes the parent and the subtask with it.
#[tokio::test]
async fn a_recently_closed_subtask_is_deleted_with_the_tree() {
    let env = env().await;
    env.set_instance_period(90, None).await;
    let parent = env.task_in(None, TaskStatus::Completed).await;
    env.set_closed_at(&parent, days_ago(91)).await;
    let subtask = env.task_in(Some(parent.id), TaskStatus::Completed).await;
    env.set_closed_at(&subtask, days_ago(2)).await;

    let due = due_trees(&env.pool, Timestamp::now()).await.unwrap();
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].key, parent.key);
    assert_eq!(due[0].period_days, 90);
    assert_eq!(due[0].source, PeriodSource::Instance);

    let mut tx = env.pool.begin().await.unwrap();
    let deleted = delete_due_task(
        &mut tx,
        &parent.key,
        Timestamp::now(),
        &Principal::system(system_reason::RETENTION),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    assert!(deleted);
    for task in [&parent, &subtask] {
        let (deleted_at, deleted_by) = tombstone_of(&env.pool, task.id).await;
        assert!(deleted_at, "{} is deleted", task.key);
        assert_eq!(
            deleted_by,
            Some(serde_json::to_value(Principal::system(system_reason::RETENTION)).unwrap())
        );
    }
    // The audit entries name the retention policy with the period and its source.
    let audits = delete_audits(&env.pool).await;
    assert_eq!(audits.len(), 2);
    assert_eq!(
        audits[0].2,
        serde_json::json!({
            "kind": "task",
            "project": "DF",
            "policy": "retention",
            "period_days": 90,
            "source": "instance",
        })
    );
}

// Scenario "Subtask closed long ago": a subtask closed 200 days ago under a parent closed 30
// days ago is not due — the tree counts from the parentless task's closed time.
#[tokio::test]
async fn a_subtask_closed_long_ago_under_a_recent_parent_is_not_due() {
    let env = env().await;
    env.set_instance_period(90, None).await;
    let parent = env.task_in(None, TaskStatus::Completed).await;
    env.set_closed_at(&parent, days_ago(30)).await;
    let subtask = env.task_in(Some(parent.id), TaskStatus::Completed).await;
    env.set_closed_at(&subtask, days_ago(200)).await;

    assert!(env.due_keys(Timestamp::now()).await.is_empty());
}

// Design D7: only parentless tasks (`parent_id IS NULL`) are candidates. A long-closed subtask
// of an archived chat is not due on its own; it is deleted with the chat's tree when the chat
// is due (spec "Automatic deletion": "A subtask SHALL NOT be due on its own").
#[tokio::test]
async fn a_subtask_of_an_archived_chat_is_deleted_with_the_chats_tree() {
    let env = env().await;
    env.set_instance_period(90, None).await;
    let chat = env.archived_chat().await;
    env.set_closed_at(&chat, days_ago(91)).await;
    let subtask = env.task_in(Some(chat.id), TaskStatus::Completed).await;
    env.set_closed_at(&subtask, days_ago(91)).await;

    // Only the chat is a candidate; the subtask is not due on its own.
    assert_eq!(env.due_keys(Timestamp::now()).await, vec![chat.key.clone()]);

    let mut tx = env.pool.begin().await.unwrap();
    let deleted = delete_due_task(
        &mut tx,
        &chat.key,
        Timestamp::now(),
        &Principal::system(system_reason::RETENTION),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    assert!(deleted);
    for task in [&chat, &subtask] {
        let (deleted_at, _) = tombstone_of(&env.pool, task.id).await;
        assert!(deleted_at, "{} is deleted with the chat's tree", task.key);
    }
}

// Scenario "Reopened task": retention counts from the closed time, which a reopen clears.
#[tokio::test]
async fn a_reopened_task_counts_from_its_next_close() {
    let env = env().await;
    env.set_instance_period(180, None).await;
    let task = env.task_in(None, TaskStatus::Cancelled).await;
    env.set_closed_at(&task, days_ago(200)).await;
    // Reopened (the trigger clears the closed time), cancelled again 10 days ago.
    env.set_status(&task, TaskStatus::Waiting).await;
    env.set_status(&task, TaskStatus::Cancelled).await;
    env.set_closed_at(&task, days_ago(10)).await;

    assert!(env.due_keys(Timestamp::now()).await.is_empty());
}

// Scenario "Keep during a scan": a Keep that commits after the selection and before the
// tombstone wins — the automatic tombstone checks the hold again under the row lock.
#[tokio::test]
async fn a_keep_committed_between_selection_and_tombstone_wins() {
    let env = env().await;
    env.set_instance_period(90, None).await;
    let task = env.task_in(None, TaskStatus::Completed).await;
    env.set_closed_at(&task, days_ago(91)).await;
    assert_eq!(env.due_keys(Timestamp::now()).await, vec![task.key.clone()]);

    set_retention_hold(&env.pool, task.id, true, &manual())
        .await
        .unwrap();

    let mut tx = env.pool.begin().await.unwrap();
    let deleted = delete_due_task(
        &mut tx,
        &task.key,
        Timestamp::now(),
        &Principal::system(system_reason::RETENTION),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    assert!(!deleted, "the Keep wins");
    let (deleted_at, _) = tombstone_of(&env.pool, task.id).await;
    assert!(!deleted_at);
}

// The automatic tombstone skips a tree that is not deletable when due (an open subtask appeared
// after the selection) and tries again next time.
#[tokio::test]
async fn the_automatic_tombstone_skips_a_tree_that_became_undeletable() {
    let env = env().await;
    env.set_instance_period(90, None).await;
    let parent = env.task_in(None, TaskStatus::Completed).await;
    env.set_closed_at(&parent, days_ago(91)).await;
    assert_eq!(
        env.due_keys(Timestamp::now()).await,
        vec![parent.key.clone()]
    );

    // An open subtask appears after the selection.
    let _subtask = env.task_in(Some(parent.id), TaskStatus::Waiting).await;

    let mut tx = env.pool.begin().await.unwrap();
    let deleted = delete_due_task(
        &mut tx,
        &parent.key,
        Timestamp::now(),
        &Principal::system(system_reason::RETENTION),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    assert!(!deleted);
    let (deleted_at, _) = tombstone_of(&env.pool, parent.id).await;
    assert!(!deleted_at);
}
