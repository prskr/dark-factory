//! Tests of `task_retention` (change `task-retention`): the tombstone `delete_task` with the
//! preconditions of spec "Deletable tasks", the tombstone fields of design D1, the subtree of
//! design D7, the audit entries of design D10 and the concurrency rules of design D3; the
//! advisory deletion blocker of a page; the commands a deleted task refuses; the due trees of
//! the scan, the project due lists and the retention status of a page; the instance and project
//! periods; the purge of a deleted task; the coverage of every reference to a deleted task; and
//! the writers that refuse a deleted task.

use df_core::{PersonaId, Principal, ProjectId, ProjectKey, TaskId, TaskKey, TaskStatus};
use jiff_sqlx::ToSqlx;
use sqlx::PgPool;

use super::*;
use crate::chats::{NewChat, archive_chat, create_chat};
use crate::task_events::set_status_for_test;
use crate::tasks::tests::{new_task, seed_project_and_persona};
use crate::tasks::{TaskRow, create_task};

mod blocker;
mod commands;
mod coverage;
mod delete;
mod due;
mod instance_period;
mod project;
mod purge;
mod status;
mod writers;

struct Env {
    pool: PgPool,
    project: ProjectId,
    persona: PersonaId,
}

async fn env() -> Env {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let key: ProjectKey = "DF".parse().unwrap();
    let (project, persona) = seed_project_and_persona(&pool, &key, "Linus")
        .await
        .unwrap();
    Env {
        pool,
        project,
        persona,
    }
}

impl Env {
    /// A task with the optional parent, in status `queued`.
    async fn task(&self, parent: Option<TaskId>) -> TaskRow {
        let mut input = new_task(self.project, self.persona, Some("T"));
        input.parent_id = parent;
        create_task(&self.pool, input).await.unwrap().0
    }

    /// A task with the optional parent in `status` (a raw update, like the tree tests).
    async fn task_in(&self, parent: Option<TaskId>, status: TaskStatus) -> TaskRow {
        let task = self.task(parent).await;
        self.set_status(&task, status).await;
        task
    }

    async fn set_status(&self, task: &TaskRow, status: TaskStatus) {
        sqlx::query("UPDATE tasks SET status = $2 WHERE id = $1")
            .bind(task.id.as_uuid())
            .bind(status.as_str())
            .execute(&self.pool)
            .await
            .unwrap();
    }

    /// A run of the task in `state`, with the given number.
    async fn run(&self, task: &TaskRow, number: i64, state: &str) -> df_core::RunId {
        let id = df_core::RunId::new();
        sqlx::query("INSERT INTO runs (id, task_id, number, state) VALUES ($1, $2, $3, $4)")
            .bind(id.as_uuid())
            .bind(task.id.as_uuid())
            .bind(number)
            .bind(state)
            .execute(&self.pool)
            .await
            .unwrap();
        id
    }

    /// An archived chat whose run has ended, ready to be deleted.
    async fn archived_chat(&self) -> TaskRow {
        let (chat, first) = create_chat(
            &self.pool,
            NewChat {
                project_id: self.project,
                persona_id: self.persona,
                author: crate::tasks::tests::human(),
                text: "Plan it".into(),
            },
        )
        .await
        .unwrap();
        let run = self.run(&chat, 1, "running").await;
        crate::tasks::mark_prompt_delivered(&self.pool, chat.id, first.id, run)
            .await
            .unwrap();
        set_status_for_test(&self.pool, chat.id, TaskStatus::Waiting).await;
        archive_chat(&self.pool, chat.id, crate::tasks::tests::human())
            .await
            .unwrap();
        // Archiving leaves the run alive; a deletable chat has no non-terminal run.
        sqlx::query("UPDATE runs SET state = 'succeeded', ended_at = now() WHERE id = $1")
            .bind(run.as_uuid())
            .execute(&self.pool)
            .await
            .unwrap();
        chat
    }

    /// Sets the instance period and its changed-at time.
    async fn set_instance_period(&self, days: i64, changed_at: Option<Timestamp>) {
        sqlx::query("UPDATE instance_retention SET delete_after_days = $1, changed_at = $2")
            .bind(days)
            .bind(changed_at.map(ToSqlx::to_sqlx))
            .execute(&self.pool)
            .await
            .unwrap();
    }

    /// Sets the project period and its changed-at time.
    async fn set_project_period(&self, days: Option<i64>, changed_at: Option<Timestamp>) {
        sqlx::query(
            "UPDATE projects SET task_retention_days = $1, task_retention_changed_at = $2 WHERE id = $3",
        )
        .bind(days)
        .bind(changed_at.map(ToSqlx::to_sqlx))
        .bind(self.project.as_uuid())
        .execute(&self.pool)
        .await
        .unwrap();
    }

    /// Sets the closed time of a task directly (the trigger leaves an explicit value alone).
    async fn set_closed_at(&self, task: &TaskRow, closed_at: Timestamp) {
        sqlx::query("UPDATE tasks SET closed_at = $2 WHERE id = $1")
            .bind(task.id.as_uuid())
            .bind(closed_at.to_sqlx())
            .execute(&self.pool)
            .await
            .unwrap();
    }

    /// The keys of the due trees at `now`.
    async fn due_keys(&self, now: Timestamp) -> Vec<TaskKey> {
        due_trees(&self.pool, now)
            .await
            .unwrap()
            .into_iter()
            .map(|tree| tree.key)
            .collect()
    }
}

/// `delete_task` in its own transaction, committed on success.
async fn delete(
    pool: &PgPool,
    key: &TaskKey,
    principal: &Principal,
    policy: DeletePolicy,
) -> Result<Vec<TaskKey>, DbError> {
    let mut tx = pool.begin().await?;
    let deleted = delete_task(&mut tx, key, principal, policy).await?;
    tx.commit().await?;
    Ok(deleted)
}

fn manual() -> Principal {
    crate::tasks::tests::human()
}

/// The tombstone columns of a task, read back raw.
async fn tombstone_of(pool: &PgPool, task: TaskId) -> (bool, Option<serde_json::Value>) {
    let (at, by) = sqlx::query_as::<_, (Option<jiff_sqlx::Timestamp>, Option<serde_json::Value>)>(
        "SELECT deleted_at, deleted_by FROM tasks WHERE id = $1",
    )
    .bind(task.as_uuid())
    .fetch_one(pool)
    .await
    .unwrap();
    (at.is_some(), by)
}

/// The `task.delete` audit entries, oldest first.
async fn delete_audits(pool: &PgPool) -> Vec<(String, serde_json::Value, serde_json::Value)> {
    sqlx::query_as::<_, (String, serde_json::Value, serde_json::Value)>(
        "SELECT resource_id, actor, details FROM audit_log WHERE action = 'task.delete' ORDER BY id",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

/// A completed task with a terminal run, deleted with `delete_task`.
async fn deleted_task_with_run(env: &Env) -> (TaskRow, df_core::RunId) {
    let task = env.task_in(None, TaskStatus::Completed).await;
    let run = env.run(&task, 1, "succeeded").await;
    let mut tx = env.pool.begin().await.unwrap();
    delete_task(&mut tx, &task.key, &manual(), DeletePolicy::Manual)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    (task, run)
}

/// The stored blob keys of a task's artifacts and session states.
async fn stored_keys(pool: &PgPool, task: TaskId) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM stored_blobs WHERE key LIKE $1")
        .bind(format!("tasks/{task}/%"))
        .fetch_one(pool)
        .await
        .unwrap()
}

/// A deleted completed task with a terminal run.
async fn deleted_task(env: &Env) -> TaskRow {
    deleted_task_with_run(env).await.0
}

fn assert_deleted(error: &DbError, key: &TaskKey) {
    assert!(
        matches!(error, DbError::TaskDeleted(k) if k == key),
        "{error}"
    );
}

/// `n` days before now.
fn days_ago(n: i64) -> Timestamp {
    Timestamp::now() - jiff::SignedDuration::from_hours(24 * n)
}

/// The stored instance period and its changed-at time.
async fn instance_period(pool: &PgPool) -> (i32, Option<Timestamp>) {
    let (days, changed_at) = sqlx::query_as::<_, (i32, Option<jiff_sqlx::Timestamp>)>(
        "SELECT delete_after_days, changed_at FROM instance_retention WHERE id = true",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    (days, changed_at.map(Into::into))
}

/// The `instance.task_retention` audit entries, oldest first.
async fn instance_audits(pool: &PgPool) -> Vec<(serde_json::Value, serde_json::Value)> {
    sqlx::query_as(
        "SELECT actor, details FROM audit_log WHERE action = 'instance.task_retention' ORDER BY id",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}
