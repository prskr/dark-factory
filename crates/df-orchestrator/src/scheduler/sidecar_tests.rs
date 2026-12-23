//! Tests of the sidecars a run is provisioned with and of its connect deadline
//! (`specs/run-orchestration`, "Sidecar snapshot of a run"; `specs/sidecar-services`).

use super::*;
use crate::testing::Env;
use df_core::sidecar::SidecarSpec;
use df_core::testing::SandboxCall;
use df_core::{RunSandboxSpec, UserId};
use df_db::catalog::Actor;
use df_db::projects::sidecars;
use df_db::runs::{get_run, run_sidecars};
use sqlx::PgPool;

async fn add(env: &Env, name: &str, start_timeout_seconds: u32) {
    let principal = df_core::Principal::human(UserId::new(), "Jane Doe");
    let actor = Actor {
        principal: &principal,
        roles: &[],
    };
    let sidecar = SidecarSpec {
        start_timeout_seconds,
        ..SidecarSpec::new(name, format!("registry.example.org/{name}:1"))
    };
    sidecars::insert(&env.ctx.pool, actor, env.project_id, &sidecar)
        .await
        .unwrap();
}

async fn remove(env: &Env, name: &str) {
    let principal = df_core::Principal::human(UserId::new(), "Jane Doe");
    let actor = Actor {
        principal: &principal,
        roles: &[],
    };
    sidecars::delete(&env.ctx.pool, actor, env.project_id, name)
        .await
        .unwrap();
}

/// A project with the sidecars `playwright` (120 s) and `postgres` (60 s).
async fn env_with_sidecars() -> Env {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    add(&env, "playwright", 120).await;
    add(&env, "postgres", 60).await;
    env
}

async fn tick(scheduler: &Scheduler, now: Timestamp) {
    let mut provisions = JoinSet::new();
    scheduler.tick(&mut provisions, now).await.unwrap();
    while provisions.join_next().await.is_some() {}
}

fn provisioned(env: &Env) -> Vec<RunSandboxSpec> {
    env.provider
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            SandboxCall::Provision(spec) => Some(spec),
            _ => None,
        })
        .collect()
}

fn names(sidecars: &[SidecarSpec]) -> Vec<&str> {
    sidecars.iter().map(|s| s.name.as_str()).collect()
}

async fn only_run(pool: &PgPool) -> RunRow {
    let id: uuid::Uuid = sqlx::query_scalar("SELECT id FROM runs")
        .fetch_one(pool)
        .await
        .unwrap();
    get_run(pool, RunId::from_uuid(id)).await.unwrap().unwrap()
}

/// Creates the runs that are due without provisioning them, as a replica that stops then.
async fn create_runs(env: &Env) {
    let config = &env.ctx.config;
    start_queued_runs(
        &env.ctx.pool,
        START_BATCH,
        config.runs.max_concurrent,
        config.runs.max_concurrent_chats,
        &config.image_sources,
    )
    .await
    .unwrap();
}

async fn provision_again(scheduler: &Scheduler) {
    let mut background = JoinSet::new();
    let later = Timestamp::now() + SignedDuration::from_secs(3600);
    scheduler.reprovision_stale(&mut background, later).await;
    while background.join_next().await.is_some() {}
}

#[tokio::test]
async fn the_run_keeps_and_provisions_the_sidecars_of_its_creation() {
    let env = env_with_sidecars().await;
    tick(&Scheduler::new(env.ctx.clone()), Timestamp::now()).await;

    let run = only_run(&env.ctx.pool).await;
    let stored = run_sidecars(&env.ctx.pool, run.id).await.unwrap();
    assert_eq!(names(&stored.sidecars), ["playwright", "postgres"]);
    assert_eq!(provisioned(&env)[0].sidecars, stored.sidecars);
}

#[tokio::test]
async fn a_run_not_provisioned_yet_gets_the_sidecars_stored_at_its_creation() {
    let env = env_with_sidecars().await;
    create_runs(&env).await;
    remove(&env, "postgres").await;

    let scheduler = Scheduler::new(env.ctx.clone());
    provision_again(&scheduler).await;
    provision_again(&scheduler).await;

    let specs = provisioned(&env);
    assert!(!specs.is_empty());
    for spec in specs {
        assert_eq!(names(&spec.sidecars), ["playwright", "postgres"]);
    }
}

#[tokio::test]
async fn a_change_during_a_run_applies_to_later_runs_only() {
    let env = env_with_sidecars().await;
    let scheduler = Scheduler::new(env.ctx.clone());
    tick(&scheduler, Timestamp::now()).await;
    let first = only_run(&env.ctx.pool).await.id;
    remove(&env, "postgres").await;

    let kept = run_sidecars(&env.ctx.pool, first).await.unwrap();
    assert_eq!(names(&kept.sidecars), ["playwright", "postgres"]);
    scheduler
        .handle_event(SandboxEvent::Gone {
            run_id: first,
            reason: "pod deleted".to_string(),
        })
        .await
        .unwrap();
    // Past the resume backoff.
    sqlx::query("UPDATE tasks SET resume_at = now() - interval '1 second'")
        .execute(&env.ctx.pool)
        .await
        .unwrap();
    tick(&scheduler, Timestamp::now()).await;
    let specs = provisioned(&env);
    assert_eq!(specs.len(), 2, "run 2 was provisioned");
    assert_eq!(names(&specs[1].sidecars), ["playwright"]);
}

#[tokio::test]
async fn a_chat_run_has_no_sidecars() {
    let env = env_with_sidecars().await;
    let chat = env.chat().await;

    tick(&Scheduler::new(env.ctx.clone()), Timestamp::now()).await;

    let specs = provisioned(&env);
    let of_chat = specs.iter().find(|spec| spec.task_key == chat.key);
    assert!(of_chat.expect("the chat run").sidecars.is_empty());
}

#[tokio::test]
async fn the_connect_deadline_adds_the_start_timeouts_and_thirty_seconds() {
    let env = env_with_sidecars().await;
    let scheduler = Scheduler::new(env.ctx.clone());
    let now = Timestamp::now();
    tick(&scheduler, now).await;

    let after = |seconds| now + SignedDuration::from_secs(seconds);
    scheduler.enforce_timeouts(after(809)).await.unwrap();
    assert!(!only_run(&env.ctx.pool).await.state.is_terminal());
    scheduler.enforce_timeouts(after(815)).await.unwrap();
    assert_eq!(
        only_run(&env.ctx.pool).await.outcome,
        Some(RunOutcome::ConnectTimeout)
    );
}

#[tokio::test]
async fn a_probe_failure_after_a_slow_pull_ends_the_run_with_the_sidecars_reason() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    add(&env, "playwright", 10).await;
    let scheduler = Scheduler::new(env.ctx.clone());
    let now = Timestamp::now();
    tick(&scheduler, now).await;
    let run_id = only_run(&env.ctx.pool).await.id;
    let after = |seconds| now + SignedDuration::from_secs(seconds);
    let gone = |reason: &str| SandboxEvent::Gone {
        run_id,
        reason: reason.to_string(),
    };

    // Past `connectTimeoutSeconds`: the pull took 590 s and the probe now fails.
    scheduler.enforce_timeouts(after(601)).await.unwrap();
    scheduler
        .handle_event(gone(
            "sidecar playwright failed to start: start probe failed",
        ))
        .await
        .unwrap();
    // The container terminates only after its grace period.
    scheduler
        .handle_event(gone(
            "sidecar playwright failed to start: Error (exit code 137)",
        ))
        .await
        .unwrap();
    scheduler.enforce_timeouts(after(700)).await.unwrap();

    let run = only_run(&env.ctx.pool).await;
    assert_eq!(run.outcome, Some(RunOutcome::SandboxLost));
    assert!(run.detail.ends_with("start probe failed"), "{}", run.detail);
}
