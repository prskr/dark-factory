//! Routines in the scheduler tick (`specs/routines/spec.md`): a due routine creates its task and
//! the run of that task starts in the same tick.

use super::*;
use crate::testing::Env;
use df_core::Principal;
use df_db::catalog::Actor;
use df_db::routines::{RoutineInput, create};
use sqlx::PgPool;

async fn nightly(pool: &PgPool, env: &Env, created: Timestamp) {
    let admin = Principal::human(df_core::UserId::new(), "Ada");
    let roles = vec!["board-member".to_string()];
    let input = RoutineInput {
        name: "Nightly deps".into(),
        persona_id: env.persona_id,
        prompt: "Check the dependencies.".into(),
        schedule: "0 2 * * *".into(),
        timezone: "UTC".into(),
        enabled: true,
    };
    let actor = Actor {
        principal: &admin,
        roles: &roles,
    };
    create(pool, actor, env.project_id, &input, created)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_due_routine_creates_its_task_and_the_run_starts_in_the_same_tick() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let created: Timestamp = "2026-11-03T10:00:00Z".parse().unwrap();
    nightly(&pool, &env, created).await;
    let (logs, _guard) = df_telemetry::testing::capture("info");
    let mut provisions = JoinSet::new();

    Scheduler::new(env.ctx.clone())
        .tick(&mut provisions, "2026-11-04T02:00:00Z".parse().unwrap())
        .await
        .unwrap();
    while provisions.join_next().await.is_some() {}

    let (status, runs): (String, i64) = sqlx::query_as(
        "SELECT t.status, (SELECT count(*) FROM runs r WHERE r.task_id = t.id)
         FROM tasks t WHERE t.title = 'Nightly deps 2026-11-04'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!((status.as_str(), runs), ("running", 1));
    let captured = logs.text();
    assert!(captured.contains("\"outcome\":\"created\""), "{captured}");
    assert!(captured.contains("\"project\":\"DF\""), "{captured}");
    assert!(captured.contains("\"routine_id\""), "{captured}");
    assert!(captured.contains("DF-2"), "{captured}");
}

#[tokio::test]
async fn a_firing_while_the_last_task_is_open_is_skipped_and_logged_with_that_task() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    nightly(&pool, &env, "2026-11-03T10:00:00Z".parse().unwrap()).await;
    let mut provisions = JoinSet::new();
    let scheduler = Scheduler::new(env.ctx.clone());
    scheduler
        .tick(&mut provisions, "2026-11-04T02:00:00Z".parse().unwrap())
        .await
        .unwrap();
    while provisions.join_next().await.is_some() {}
    let (logs, _guard) = df_telemetry::testing::capture("info");

    scheduler
        .tick(&mut provisions, "2026-11-05T02:00:00Z".parse().unwrap())
        .await
        .unwrap();
    while provisions.join_next().await.is_some() {}

    let tasks: i64 =
        sqlx::query_scalar("SELECT count(*) FROM tasks WHERE title LIKE 'Nightly deps%'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(tasks, 1);
    let captured = logs.text();
    let line = captured
        .lines()
        .find(|line| line.contains("routine fired"))
        .unwrap_or_else(|| panic!("no firing logged: {captured}"));
    for field in [
        "\"outcome\":\"skipped\"",
        "\"project\":\"DF\"",
        "\"routine_id\"",
        "\"task\":\"DF-2\"",
    ] {
        assert!(line.contains(field), "{field}: {line}");
    }
}

#[tokio::test]
async fn a_routine_whose_schedule_no_longer_parses_is_disabled_with_a_warning() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    nightly(&pool, &env, "2026-11-03T10:00:00Z".parse().unwrap()).await;
    sqlx::query("UPDATE routines SET schedule = 'every night'")
        .execute(&pool)
        .await
        .unwrap();
    let (logs, _guard) = df_telemetry::testing::capture("warn");
    let mut provisions = JoinSet::new();

    Scheduler::new(env.ctx.clone())
        .tick(&mut provisions, "2026-11-04T02:00:00Z".parse().unwrap())
        .await
        .unwrap();

    let enabled: bool = sqlx::query_scalar("SELECT enabled FROM routines")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(!enabled);
    assert!(logs.text().contains("WARN"), "{}", logs.text());
}
