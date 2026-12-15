//! Tests of the image a run is provisioned with (`specs/run-orchestration`, "Image of a run").

use super::*;
use crate::OrchestratorConfig;
use crate::testing::Env;
use df_core::UserId;
use df_core::testing::SandboxCall;
use df_db::catalog::Actor;
use df_db::image_builds::{self, BuildOutcome};
use std::sync::Arc;

async fn tick(scheduler: &Scheduler) {
    let mut provisions = JoinSet::new();
    scheduler
        .tick(&mut provisions, Timestamp::now())
        .await
        .unwrap();
    while provisions.join_next().await.is_some() {}
}

fn provisioned_image(env: &Env) -> Option<String> {
    env.provider.calls().iter().find_map(|call| match call {
        SandboxCall::Provision(spec) => Some(spec.image.clone()),
        _ => None,
    })
}

/// Switches project `DF` to its own image build and lets build 5 succeed.
async fn built_project(env: &mut Env, builds: u32) {
    let mut config = OrchestratorConfig::clone(&env.ctx.config);
    config.image_sources = df_core::testing::building_image_sources();
    env.ctx.config = Arc::new(config);
    sqlx::query("UPDATE projects SET image_source = 'build'")
        .execute(&env.ctx.pool)
        .await
        .unwrap();
    let principal = df_core::Principal::human(UserId::new(), "Jane Doe");
    let actor = Actor {
        principal: &principal,
        roles: &[],
    };
    for number in 1..=builds {
        let build = image_builds::start_build(&env.ctx.pool, actor, env.project_id)
            .await
            .unwrap();
        image_builds::dispatch_queued(&env.ctx.pool, None)
            .await
            .unwrap();
        image_builds::record_context(
            &env.ctx.pool,
            build.id,
            "ab12",
            &format!("registry.example.org/df/df:ab12-{number}"),
        )
        .await
        .unwrap();
        image_builds::mark_running(&env.ctx.pool, build.id)
            .await
            .unwrap();
        image_builds::finish_build(
            &env.ctx.pool,
            build.id,
            &BuildOutcome::Succeeded {
                digest: format!("sha256:{number}f"),
            },
        )
        .await
        .unwrap();
    }
}

#[tokio::test]
async fn a_project_that_builds_its_image_runs_the_latest_build_by_digest() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let mut env = Env::new(pool).await;
    built_project(&mut env, 5).await;

    tick(&Scheduler::new(env.ctx.clone())).await;

    assert_eq!(
        provisioned_image(&env).as_deref(),
        Some("registry.example.org/df/df:ab12-5@sha256:5f")
    );
}

#[tokio::test]
async fn an_unpinned_run_of_a_project_that_builds_gets_the_succeeded_build_even_when_builds_are_off()
 {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let mut env = Env::new(pool.clone()).await;
    built_project(&mut env, 2).await;
    // A run created before a restart with an incomplete `imageBuild`: its image is not pinned yet.
    env.insert_run(env.task.id, 1, "pending").await;
    let run = list_active_runs(&pool).await.unwrap().remove(0);
    let mut config = OrchestratorConfig::clone(&env.ctx.config);
    config.image_sources = df_core::ImageSources::default();
    env.ctx.config = Arc::new(config);

    Scheduler::new(env.ctx.clone())
        .provision(run)
        .await
        .unwrap();

    assert_eq!(
        provisioned_image(&env).as_deref(),
        Some("registry.example.org/df/df:ab12-2@sha256:2f")
    );
}

#[tokio::test]
async fn an_unpinned_run_fails_without_an_image_when_the_latest_build_failed_after_a_success() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let mut env = Env::new(pool.clone()).await;
    built_project(&mut env, 1).await;
    let principal = df_core::Principal::human(UserId::new(), "Jane Doe");
    let actor = Actor {
        principal: &principal,
        roles: &[],
    };
    let failed = image_builds::start_build(&pool, actor, env.project_id)
        .await
        .unwrap();
    image_builds::dispatch_queued(&pool, None).await.unwrap();
    image_builds::mark_running(&pool, failed.id).await.unwrap();
    image_builds::finish_build(
        &pool,
        failed.id,
        &BuildOutcome::Failed {
            reason: "boom".into(),
        },
    )
    .await
    .unwrap();
    let run_id = env.insert_run(env.task.id, 1, "pending").await;
    let run = list_active_runs(&pool).await.unwrap().remove(0);

    Scheduler::new(env.ctx.clone()).provision_or_fail(run).await;

    let run = get_run(&pool, run_id).await.unwrap().unwrap();
    assert_eq!(run.outcome, Some(RunOutcome::Failed));
    assert!(
        run.detail.contains("has no successful image build"),
        "{}",
        run.detail
    );
    assert_eq!(df_db::runs::run_image(&pool, run_id).await.unwrap(), None);
    assert_eq!(provisioned_image(&env), None);
}

#[tokio::test]
async fn a_run_provisioned_again_keeps_the_image_of_its_first_provisioning() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let mut env = Env::new(pool.clone()).await;
    built_project(&mut env, 5).await;
    let scheduler = Scheduler::new(env.ctx.clone());
    tick(&scheduler).await;
    let run = list_active_runs(&pool).await.unwrap().remove(0);
    // Build 6 succeeds while the run is provisioned again.
    built_project(&mut env, 1).await;

    scheduler.provision(run).await.unwrap();

    let images: Vec<String> = env
        .provider
        .calls()
        .iter()
        .filter_map(|call| match call {
            SandboxCall::Provision(spec) => Some(spec.image.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(images.len(), 2);
    assert_eq!(images[0], images[1]);
    assert!(images[0].ends_with("ab12-5@sha256:5f"), "{images:?}");
}

#[tokio::test]
async fn a_project_on_the_instance_default_runs_the_default_image() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let mut env = Env::new(pool.clone()).await;
    let mut config = OrchestratorConfig::clone(&env.ctx.config);
    config.image_sources = df_core::testing::default_image_sources();
    env.ctx.config = Arc::new(config);
    sqlx::query("UPDATE projects SET image_source = 'default'")
        .execute(&pool)
        .await
        .unwrap();

    tick(&Scheduler::new(env.ctx.clone())).await;

    assert_eq!(
        provisioned_image(&env).as_deref(),
        Some("ghcr.io/example/base:1")
    );
}
