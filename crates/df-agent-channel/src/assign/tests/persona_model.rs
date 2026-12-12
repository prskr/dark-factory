//! A persona whose model its provider does not list ends the run at the first connect
//! (design D11).

use df_core::testing::SandboxCall;

use super::*;

#[tokio::test]
async fn a_model_the_provider_no_longer_lists_fails_the_run_naming_the_model_and_tears_it_down() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    // The foreign key of the persona normally forbids this; the code must not rely on it.
    sqlx::query("ALTER TABLE personas DROP CONSTRAINT personas_model_fkey")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM model_provider_models")
        .execute(&pool)
        .await
        .unwrap();
    let run_id = env.insert_run(env.task.id, 1, "connecting").await;
    let run = get_run(&pool, run_id).await.unwrap().unwrap();
    let rc = load_run_context(&pool, run).await.unwrap();

    let error = build_assign(&env.ctx, &rc).await.unwrap_err();

    assert_eq!(
        tonic::Status::from(error).code(),
        tonic::Code::FailedPrecondition
    );
    let run = get_run(&pool, run_id).await.unwrap().unwrap();
    assert_eq!(run.outcome, Some(RunOutcome::Failed));
    assert!(run.detail.contains(&rc.persona.model), "{}", run.detail);
    assert!(
        env.provider
            .calls()
            .contains(&SandboxCall::Teardown(run_id))
    );
}

#[tokio::test]
async fn a_database_error_while_reading_the_provider_stays_an_internal_error() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run_id = env.insert_run(env.task.id, 1, "connecting").await;
    let run = get_run(&pool, run_id).await.unwrap().unwrap();
    let rc = load_run_context(&pool, run).await.unwrap();
    sqlx::query("ALTER TABLE model_providers RENAME TO model_providers_gone")
        .execute(&pool)
        .await
        .unwrap();

    let error = build_assign(&env.ctx, &rc).await.unwrap_err();

    assert_eq!(tonic::Status::from(error).code(), tonic::Code::Internal);
    let run = get_run(&pool, run_id).await.unwrap().unwrap();
    assert_eq!(run.outcome, None, "the run is not ended");
}
