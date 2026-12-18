//! The strategy of the continuation summary (`run-orchestration`, "Continuation summary
//! strategy"; design D5).

use df_core::ContinuationSummary;

use super::*;

pub(super) async fn set_strategy(pool: &PgPool, strategy: &str) {
    sqlx::query("UPDATE projects SET continuation_summary = $1")
        .bind(strategy)
        .execute(pool)
        .await
        .unwrap();
}

pub(super) async fn minion_on(pool: &PgPool) {
    sqlx::query(
        "UPDATE minion_settings SET provider_id = (SELECT id FROM model_providers LIMIT 1), \
         model_id = 'claude-sonnet-5-5'",
    )
    .execute(pool)
    .await
    .unwrap();
}

/// The context of run 2 of `Env`'s task, after a finished first run.
async fn second_run(env: &Env) -> RunContext {
    let first = env.insert_run(env.task.id, 1, "succeeded").await;
    sqlx::query("UPDATE runs SET harness_session_id = 'S' WHERE id = $1")
        .bind(first.as_uuid())
        .execute(&env.ctx.pool)
        .await
        .unwrap();
    let second = env.insert_run(env.task.id, 2, "connecting").await;
    let run = get_run(&env.ctx.pool, second).await.unwrap().unwrap();
    load_run_context(&env.ctx.pool, run).await.unwrap()
}

// Scenario "Default project".
#[tokio::test]
async fn a_default_project_uses_the_mechanical_strategy_even_with_a_minion_model() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    minion_on(&pool).await;
    let rc = second_run(&env).await;

    let strategy = effective_continuation_summary(&pool, rc.project.id)
        .await
        .unwrap();
    let summary = build_assign(&env.ctx, &rc)
        .await
        .unwrap()
        .continuation
        .expect("continuation")
        .summary;

    assert_eq!(strategy, ContinuationSummary::Mechanical);
    assert!(summary.contains("Fix login"), "{summary}");
}

// Scenario "Minion selected but off".
#[tokio::test]
async fn a_minion_project_without_a_minion_model_uses_the_mechanical_strategy() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    set_strategy(&pool, "minion").await;
    let rc = second_run(&env).await;

    let strategy = effective_continuation_summary(&pool, rc.project.id)
        .await
        .unwrap();
    let summary = build_assign(&env.ctx, &rc)
        .await
        .unwrap()
        .continuation
        .expect("continuation")
        .summary;

    assert_eq!(strategy, ContinuationSummary::Mechanical);
    assert!(summary.contains("Fix login"), "{summary}");
}

#[tokio::test]
async fn a_minion_project_with_a_minion_model_uses_the_minion_strategy() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    set_strategy(&pool, "minion").await;
    minion_on(&pool).await;
    let rc = second_run(&env).await;

    let strategy = effective_continuation_summary(&pool, rc.project.id)
        .await
        .unwrap();

    assert_eq!(strategy, ContinuationSummary::Minion);
}
