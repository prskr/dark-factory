//! Tests of the routine storage and its firing.

mod crud;
mod firing;
mod run_now;

use df_core::{PersonaId, Principal, ProjectId, ProjectKey, TaskId, TaskStatus, UserId};
use jiff::Timestamp;
use serde_json::Value;

use super::*;
use crate::tasks::TaskRow;
use crate::tasks::tests::seed_project_and_persona;

pub(super) struct Env {
    pub(super) pool: PgPool,
    pub(super) project: ProjectId,
    pub(super) persona: PersonaId,
    pub(super) admin: (Principal, Vec<String>),
}

impl Env {
    pub(super) fn actor(&self) -> Actor<'_> {
        Actor {
            principal: &self.admin.0,
            roles: &self.admin.1,
        }
    }

    /// Creates routine `name` in the project, enabled with `0 2 * * *` in `Europe/Berlin`.
    pub(super) async fn nightly(&self, name: &str, now: Timestamp) -> RoutineId {
        self.routine(name, "0 2 * * *", "Europe/Berlin", now).await
    }

    pub(super) async fn routine(
        &self,
        name: &str,
        schedule: &str,
        timezone: &str,
        now: Timestamp,
    ) -> RoutineId {
        create(
            &self.pool,
            self.actor(),
            self.project,
            &self.input(name, schedule, timezone),
            now,
        )
        .await
        .unwrap()
    }

    pub(super) fn input(&self, name: &str, schedule: &str, timezone: &str) -> RoutineInput {
        RoutineInput {
            name: name.into(),
            persona_id: self.persona,
            prompt: "Check the dependencies.".into(),
            schedule: schedule.into(),
            timezone: timezone.into(),
            enabled: true,
        }
    }

    pub(super) async fn routine_row(&self, id: RoutineId) -> Routine {
        get(&self.pool, id).await.unwrap().unwrap()
    }

    pub(super) async fn task(&self, key: &TaskKey) -> TaskRow {
        let id: Uuid = sqlx::query_scalar("SELECT id FROM tasks WHERE key = $1")
            .bind(key.to_string())
            .fetch_one(&self.pool)
            .await
            .unwrap();
        crate::tasks::get_task(&self.pool, TaskId::from_uuid(id))
            .await
            .unwrap()
            .unwrap()
    }

    pub(super) async fn task_count(&self) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM tasks")
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }

    pub(super) async fn set_status(&self, task: TaskId, status: TaskStatus) {
        crate::task_events::set_status_for_test(&self.pool, task, status).await;
    }

    pub(super) async fn audit(&self, action: &str) -> Vec<Value> {
        sqlx::query_scalar("SELECT details FROM audit_log WHERE action = $1 ORDER BY id")
            .bind(action)
            .fetch_all(&self.pool)
            .await
            .unwrap()
    }
}

pub(super) async fn env() -> Env {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let key: ProjectKey = "DF".parse().unwrap();
    let (project, persona) = seed_project_and_persona(&pool, &key, "CEO").await.unwrap();
    Env {
        pool,
        project,
        persona,
        admin: (
            Principal::human(UserId::new(), "Ada"),
            vec!["board-member".into()],
        ),
    }
}

pub(super) fn ts(s: &str) -> Timestamp {
    s.parse().unwrap()
}
