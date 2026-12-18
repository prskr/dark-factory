//! The `minion.continuation_summary` job that a run end enqueues (`run-orchestration`, "Minion
//! summary job at run end"), container-backed.

use serde_json::json;

use super::*;
use crate::catalog::Actor;
use crate::minion::tests::{provider, setting};
use crate::minion::{CONTINUATION_SUMMARY_KIND, set_minion};

/// The env of a project with the strategy `minion` and the minion on.
async fn minion_env() -> Env {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    turn_on_minion(&pool).await;
    set_strategy(&pool, env.project_id, "minion").await;
    deliver_all(&pool, env.task.id).await;
    env
}

async fn turn_on_minion(pool: &PgPool) {
    let provider = provider(pool).await;
    let principal = Principal::human(df_core::UserId::new(), "Peter");
    let roles = ["board-member".to_owned()];
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };
    set_minion(pool, actor, Some(&setting(&provider, None)))
        .await
        .unwrap();
}

async fn set_strategy(pool: &PgPool, project_id: ProjectId, strategy: &str) {
    sqlx::query("UPDATE projects SET continuation_summary = $2 WHERE id = $1")
        .bind(project_id.as_uuid())
        .bind(strategy)
        .execute(pool)
        .await
        .unwrap();
}

/// The payloads of the summary jobs, oldest first.
async fn summary_jobs(pool: &PgPool) -> Vec<serde_json::Value> {
    sqlx::query_scalar("SELECT payload FROM outbox WHERE kind = $1 ORDER BY id")
        .bind(CONTINUATION_SUMMARY_KIND)
        .fetch_all(pool)
        .await
        .unwrap()
}

async fn the_task_has_one_job(env: &Env) {
    assert_eq!(
        summary_jobs(&env.pool).await,
        [json!({ "task_id": env.task.id })]
    );
}

async fn end(env: &Env, run_id: RunId, outcome: RunOutcome) {
    end_run(&env.pool, &end_with(run_id, outcome), &config())
        .await
        .unwrap();
}

#[tokio::test]
async fn a_run_report_enqueues_a_summary_job() {
    let env = minion_env().await;
    let run_id = env.insert_run(env.task.id, 1, "running").await;

    end(&env, run_id, RunOutcome::Completed).await;

    the_task_has_one_job(&env).await;
}

#[tokio::test]
async fn a_cancelled_run_enqueues_a_summary_job() {
    let env = minion_env().await;
    let run_id = env.insert_run(env.task.id, 1, "running").await;

    end(&env, run_id, RunOutcome::Cancelled).await;

    the_task_has_one_job(&env).await;
}

#[tokio::test]
async fn a_lost_sandbox_enqueues_a_summary_job() {
    let env = minion_env().await;
    let run_id = env.insert_run(env.task.id, 1, "running").await;

    end(&env, run_id, RunOutcome::SandboxLost).await;

    the_task_has_one_job(&env).await;
}

#[tokio::test]
async fn an_overdue_run_enqueues_a_summary_job() {
    let env = minion_env().await;
    let run_id = aged_run(&env, "running", 5000, Some(4000), None).await;
    let task_id: Uuid = sqlx::query_scalar("SELECT task_id FROM runs WHERE id = $1")
        .bind(run_id.as_uuid())
        .fetch_one(&env.pool)
        .await
        .unwrap();
    let events = EventSinks::default();
    let run_env = RunEnv::new(&events, MAX_AUTO_RESUMES, SignedDuration::from_secs(5));

    let ended = end_overdue(&env.pool, run_id, Timestamp::now(), &limits(), &run_env)
        .await
        .unwrap();

    assert!(ended.is_some());
    assert_eq!(
        summary_jobs(&env.pool).await,
        [json!({ "task_id": task_id })]
    );
}

#[tokio::test]
async fn a_mechanical_project_enqueues_no_summary_job() {
    let env = minion_env().await;
    set_strategy(&env.pool, env.project_id, "mechanical").await;
    let run_id = env.insert_run(env.task.id, 1, "running").await;

    end(&env, run_id, RunOutcome::Completed).await;

    assert!(summary_jobs(&env.pool).await.is_empty());
}

#[tokio::test]
async fn no_summary_job_is_enqueued_while_the_minion_is_off() {
    let env = minion_env().await;
    let principal = Principal::human(df_core::UserId::new(), "Peter");
    let actor = Actor {
        principal: &principal,
        roles: &[],
    };
    set_minion(&env.pool, actor, None).await.unwrap();
    let run_id = env.insert_run(env.task.id, 1, "running").await;

    end(&env, run_id, RunOutcome::Completed).await;

    assert!(summary_jobs(&env.pool).await.is_empty());
}

#[tokio::test]
async fn an_end_that_changed_nothing_enqueues_no_summary_job() {
    let env = minion_env().await;
    let run_id = env.insert_run(env.task.id, 1, "running").await;
    end(&env, run_id, RunOutcome::Completed).await;
    sqlx::query("UPDATE outbox SET done_at = now() WHERE kind = $1")
        .bind(CONTINUATION_SUMMARY_KIND)
        .execute(&env.pool)
        .await
        .unwrap();

    end(&env, run_id, RunOutcome::Failed).await;

    assert_eq!(summary_jobs(&env.pool).await.len(), 1, "only the first");
}

#[tokio::test]
async fn two_quick_run_ends_leave_one_waiting_job() {
    let env = minion_env().await;
    let first = env.insert_run(env.task.id, 1, "running").await;
    end(&env, first, RunOutcome::Completed).await;
    let second = env.insert_run(env.task.id, 2, "running").await;

    end(&env, second, RunOutcome::Completed).await;

    the_task_has_one_job(&env).await;
}

#[tokio::test]
async fn a_run_end_while_a_job_is_leased_enqueues_a_second_job() {
    let env = minion_env().await;
    let first = env.insert_run(env.task.id, 1, "running").await;
    end(&env, first, RunOutcome::Completed).await;
    sqlx::query("UPDATE outbox SET lease_until = now() + interval '5 minutes' WHERE kind = $1")
        .bind(CONTINUATION_SUMMARY_KIND)
        .execute(&env.pool)
        .await
        .unwrap();
    let second = env.insert_run(env.task.id, 2, "running").await;

    end(&env, second, RunOutcome::Completed).await;

    assert_eq!(summary_jobs(&env.pool).await.len(), 2);
}

#[tokio::test]
async fn a_waiting_job_older_than_an_hour_does_not_stop_a_run_end_from_enqueueing_a_new_one() {
    let env = minion_env().await;
    let first = env.insert_run(env.task.id, 1, "running").await;
    end(&env, first, RunOutcome::Completed).await;
    sqlx::query("UPDATE outbox SET created_at = now() - interval '61 minutes' WHERE kind = $1")
        .bind(CONTINUATION_SUMMARY_KIND)
        .execute(&env.pool)
        .await
        .unwrap();
    let second = env.insert_run(env.task.id, 2, "running").await;

    end(&env, second, RunOutcome::Completed).await;

    assert_eq!(summary_jobs(&env.pool).await.len(), 2);
}

#[tokio::test]
async fn an_expired_lease_counts_as_waiting() {
    let env = minion_env().await;
    let first = env.insert_run(env.task.id, 1, "running").await;
    end(&env, first, RunOutcome::Completed).await;
    sqlx::query("UPDATE outbox SET lease_until = now() - interval '1 minute' WHERE kind = $1")
        .bind(CONTINUATION_SUMMARY_KIND)
        .execute(&env.pool)
        .await
        .unwrap();
    let second = env.insert_run(env.task.id, 2, "running").await;

    end(&env, second, RunOutcome::Completed).await;

    assert_eq!(summary_jobs(&env.pool).await.len(), 1);
}
