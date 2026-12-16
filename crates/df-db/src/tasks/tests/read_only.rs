//! Read-only subtasks at creation (`task-management`, `task-tree`, `task-branches`).

use df_core::TaskStatus;
use uuid::Uuid;

use super::tree::{Env, env};
use super::*;

impl Env {
    /// A read-only subtask of `base`, with `parent` as its parent.
    async fn read_only_subtask(
        &self,
        parent: Option<TaskId>,
        base: Option<&TaskRow>,
    ) -> Result<TaskRow, DbError> {
        let mut input = new_task(self.project, self.persona, Some("T"));
        input.parent_id = parent;
        let placement = TaskPlacement {
            base_task: base.map(|b| b.key.clone()),
            read_only: true,
            ..TaskPlacement::default()
        };
        create_task_on(&self.pool, input, placement)
            .await
            .map(|(task, _)| task)
    }
}

impl Env {
    async fn mark_merged(&self, task: &TaskRow) {
        sqlx::query("UPDATE tasks SET pr_merged_at = now() WHERE id = $1")
            .bind(task.id.as_uuid())
            .execute(&self.pool)
            .await
            .unwrap();
    }

    /// The effective base branch of `task` as `base_branch` and as the Git route of an active run
    /// of the task resolve it; the two must agree.
    async fn base_branch_of_both_rules(&self, task: &TaskRow) -> String {
        sqlx::query(
            "INSERT INTO runs (id, task_id, number, state, pod_ip)
             VALUES ($1, $2, 1, 'running', '10.0.0.1')",
        )
        .bind(Uuid::now_v7())
        .bind(task.id.as_uuid())
        .execute(&self.pool)
        .await
        .unwrap();
        let routes = crate::egress::active_runs(&self.pool).await.unwrap();
        let route = routes
            .iter()
            .find(|r| r.task_key == task.key.to_string())
            .map(|r| r.base_branch.clone());
        let stored = base_branch(&self.pool, task.id).await.unwrap();
        assert_eq!(route.as_deref(), Some(stored.as_str()), "{}", task.key);
        stored
    }
}

// Scenario "Read-only subtask, base task marked Done without a merge" (`task-tree`).
#[tokio::test]
async fn a_read_only_subtask_keeps_the_branch_of_a_base_task_marked_done_without_a_merge() {
    let env = env().await;
    let base = env.task(None, None, None).await.unwrap();
    let subtask = env.read_only_subtask(None, Some(&base)).await.unwrap();
    env.set_status(&base, TaskStatus::Completed).await;

    assert_eq!(
        env.base_branch_of_both_rules(&subtask).await,
        "factory/task/DF-1"
    );
}

// Scenario "Read-only subtask after a nested merge" (`task-tree`).
#[tokio::test]
async fn a_read_only_subtask_stops_at_the_first_done_task_without_a_merge_in_its_chain() {
    let env = env().await;
    let base = env.task(None, None, None).await.unwrap();
    let merged = env.task(None, Some(&base), None).await.unwrap();
    let subtask = env.read_only_subtask(None, Some(&merged)).await.unwrap();
    env.mark_merged(&merged).await;
    env.set_status(&merged, TaskStatus::Completed).await;
    env.set_status(&base, TaskStatus::Completed).await;

    assert_eq!(
        env.base_branch_of_both_rules(&subtask).await,
        "factory/task/DF-1"
    );
}

// Scenario "Base task merged" (`task-tree`), for a read-only and a writable task.
#[tokio::test]
async fn a_merged_base_task_is_replaced_by_its_own_base_for_both_kinds_of_task() {
    let env = env().await;
    let base = env.task(None, None, None).await.unwrap();
    let read_only = env.read_only_subtask(None, Some(&base)).await.unwrap();
    let writable = env.task(None, Some(&base), None).await.unwrap();
    env.mark_merged(&base).await;
    env.set_status(&base, TaskStatus::Completed).await;

    assert_eq!(env.base_branch_of_both_rules(&read_only).await, "main");
    assert_eq!(env.base_branch_of_both_rules(&writable).await, "main");
}

// Scenario "Base task merged": the writable rule is unchanged for a base task marked Done.
#[tokio::test]
async fn a_writable_task_based_on_a_task_marked_done_gets_its_base_branch() {
    let env = env().await;
    let base = env.task(None, None, None).await.unwrap();
    let writable = env.task(None, Some(&base), None).await.unwrap();
    env.set_status(&base, TaskStatus::Completed).await;

    assert_eq!(env.base_branch_of_both_rules(&writable).await, "main");
}

// The facts the read-only instructions state about the base task.
#[tokio::test]
async fn the_base_task_is_read_with_its_key_status_and_merge_state() {
    let env = env().await;
    let base = env.task(None, None, None).await.unwrap();
    let subtask = env.read_only_subtask(None, Some(&base)).await.unwrap();

    let found = base_task(&env.pool, subtask.id).await.unwrap().unwrap();
    assert_eq!(
        (found.key.to_string(), found.status, found.pr_merged),
        ("DF-1".into(), TaskStatus::Queued, false)
    );
    assert_eq!(found.branch, "factory/task/DF-1");

    env.mark_merged(&base).await;
    env.set_status(&base, TaskStatus::Completed).await;
    let found = base_task(&env.pool, subtask.id).await.unwrap().unwrap();
    assert_eq!(
        (found.status, found.pr_merged),
        (TaskStatus::Completed, true)
    );

    assert!(base_task(&env.pool, base.id).await.unwrap().is_none());
}

// Scenario "Read-only subtask" (`task-management`).
#[tokio::test]
async fn a_read_only_subtask_has_a_read_only_workspace_and_no_branch() {
    let env = env().await;
    let base = env.task(None, None, None).await.unwrap();

    let subtask = env.read_only_subtask(None, Some(&base)).await.unwrap();

    assert_eq!(subtask.kind(), TaskKind::Task);
    assert!(subtask.read_only_workspace);
    assert_eq!(subtask.branch, "");
    assert_eq!(subtask.base_task_id, Some(base.id));
    let stored = get_task(&env.pool, subtask.id).await.unwrap().unwrap();
    assert!(stored.read_only_workspace);
    assert_eq!(stored.branch, "");
}

// Scenario "Task" (`task-management`).
#[tokio::test]
async fn a_task_without_read_only_has_a_writable_workspace() {
    let env = env().await;
    let base = env.task(None, None, None).await.unwrap();

    let task = env.task(None, Some(&base), None).await.unwrap();

    assert!(!task.read_only_workspace);
    assert_eq!(task.branch, "factory/task/DF-2");
}

#[tokio::test]
async fn read_only_without_a_base_task_creates_nothing() {
    let env = env().await;

    let error = env.read_only_subtask(None, None).await.unwrap_err();

    assert!(matches!(error, DbError::InvalidData(_)), "{error:?}");
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM tasks")
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
}

// Scenario "Read-only subtask as base task" (`task-tree`).
#[tokio::test]
async fn a_read_only_subtask_is_no_base_task() {
    let env = env().await;
    let base = env.task(None, None, None).await.unwrap();
    let subtask = env.read_only_subtask(None, Some(&base)).await.unwrap();

    for read_only in [false, true] {
        let mut input = new_task(env.project, env.persona, Some("T"));
        input.parent_id = None;
        let placement = TaskPlacement {
            base_task: Some(subtask.key.clone()),
            read_only,
            ..TaskPlacement::default()
        };
        let error = create_task_on(&env.pool, input, placement)
            .await
            .unwrap_err();
        assert!(
            matches!(&error, DbError::InvalidBaseTask(key) if key == "DF-2"),
            "{error:?}"
        );
    }
}

#[tokio::test]
async fn a_chat_is_still_no_base_task() {
    let env = env().await;
    let (chat, _) = crate::chats::create_chat(
        &env.pool,
        crate::chats::NewChat {
            project_id: env.project,
            persona_id: env.persona,
            author: Principal::system("test"),
            text: "Plan it".into(),
        },
    )
    .await
    .unwrap();

    let error = env.read_only_subtask(None, Some(&chat)).await.unwrap_err();

    assert!(matches!(error, DbError::InvalidBaseTask(_)), "{error:?}");
}

// Scenario "Read-only subtask on the caller's own branch" (`task-tree`).
#[tokio::test]
async fn a_read_only_subtask_may_be_based_on_its_parent() {
    let env = env().await;
    let parent = env.task(None, None, None).await.unwrap();

    let subtask = env
        .read_only_subtask(Some(parent.id), Some(&parent))
        .await
        .unwrap();

    assert_eq!(subtask.parent_id, Some(parent.id));
    assert_eq!(subtask.base_task_id, Some(parent.id));
}

// Scenario "Base task's branch stays free" (`task-branches`).
#[tokio::test]
async fn a_read_only_subtask_does_not_hold_the_branch_of_its_base_task() {
    let env = env().await;
    let renovate = env
        .task(None, None, Some("renovate/serde-1.x"))
        .await
        .unwrap();
    let subtask = env.read_only_subtask(None, Some(&renovate)).await.unwrap();
    env.set_status(&renovate, TaskStatus::Cancelled).await;

    let again = env.task(None, None, Some("renovate/serde-1.x")).await;

    assert!(again.is_ok(), "{again:?}");
    assert_eq!(subtask.branch, "");
}
