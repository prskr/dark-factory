//! Tests of the project image gate of the start query and of the image a run pins
//! (container-backed).

use df_core::testing::{building_image_sources, default_image_sources};
use df_core::{Principal, UserId};

use super::*;
use crate::catalog::Actor;
use crate::image_builds::{self, BuildOutcome};

/// Image builds are enabled, the instance sets no default image.
static BUILDS: std::sync::LazyLock<ImageSources> = std::sync::LazyLock::new(building_image_sources);

async fn set_source(env: &Env, source: &str) {
    sqlx::query("UPDATE projects SET image_source = $2 WHERE id = $1")
        .bind(env.project_id.as_uuid())
        .bind(source)
        .execute(&env.pool)
        .await
        .unwrap();
}

async fn start_build(env: &Env) -> df_core::ImageBuildId {
    let principal = Principal::human(UserId::new(), "Jane Doe");
    let actor = Actor {
        principal: &principal,
        roles: &[],
    };
    image_builds::start_build(&env.pool, actor, env.project_id)
        .await
        .unwrap()
        .id
}

/// Moves build `id` through `preparing` and `running` to its end.
async fn end_build(env: &Env, id: df_core::ImageBuildId, outcome: BuildOutcome) {
    image_builds::dispatch_queued(&env.pool, None)
        .await
        .unwrap();
    image_builds::mark_running(&env.pool, id).await.unwrap();
    image_builds::finish_build(&env.pool, id, &outcome)
        .await
        .unwrap();
}

fn succeeded() -> BuildOutcome {
    BuildOutcome::Succeeded {
        digest: "sha256:9f".into(),
    }
}

fn failed() -> BuildOutcome {
    BuildOutcome::Failed {
        reason: "boom".into(),
    }
}

async fn started(env: &Env, images: &ImageSources) -> usize {
    start_queued_runs(&env.pool, 10, 4, 2, images)
        .await
        .unwrap()
        .len()
}

#[tokio::test]
async fn a_task_of_a_project_with_a_failed_build_stays_queued() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    set_source(&env, "build").await;
    let build = start_build(&env).await;
    end_build(&env, build, failed()).await;

    assert_eq!(started(&env, &BUILDS).await, 0);
    assert_eq!(
        task_resume_state(&env.pool, env.task.id).await.status,
        "queued"
    );
}

#[tokio::test]
async fn a_task_waits_while_the_build_is_queued_running_or_missing() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    set_source(&env, "build").await;
    assert_eq!(started(&env, &BUILDS).await, 0, "no build yet");

    let build = start_build(&env).await;
    assert_eq!(started(&env, &BUILDS).await, 0, "queued");

    image_builds::dispatch_queued(&env.pool, None)
        .await
        .unwrap();
    image_builds::mark_running(&env.pool, build).await.unwrap();
    assert_eq!(started(&env, &BUILDS).await, 0, "running");
}

#[tokio::test]
async fn a_task_starts_once_the_latest_build_succeeded() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    set_source(&env, "build").await;
    let build = start_build(&env).await;
    end_build(&env, build, succeeded()).await;

    assert_eq!(started(&env, &BUILDS).await, 1);
}

#[tokio::test]
async fn a_cancelled_build_after_a_success_does_not_block() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    set_source(&env, "build").await;
    let first = start_build(&env).await;
    end_build(&env, first, succeeded()).await;
    let second = start_build(&env).await;
    let principal = Principal::human(UserId::new(), "Jane Doe");
    let actor = Actor {
        principal: &principal,
        roles: &[],
    };
    image_builds::cancel_build(&env.pool, actor, second)
        .await
        .unwrap();

    assert_eq!(started(&env, &BUILDS).await, 1);
}

#[tokio::test]
async fn a_failed_build_after_a_success_blocks_until_a_later_build_succeeds() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    set_source(&env, "build").await;
    let first = start_build(&env).await;
    end_build(&env, first, succeeded()).await;
    let second = start_build(&env).await;
    end_build(&env, second, failed()).await;
    assert_eq!(started(&env, &BUILDS).await, 0);

    let third = start_build(&env).await;
    end_build(&env, third, succeeded()).await;

    assert_eq!(started(&env, &BUILDS).await, 1);
}

#[tokio::test]
async fn a_project_switched_away_from_a_failed_build_starts_its_tasks() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    set_source(&env, "build").await;
    let build = start_build(&env).await;
    end_build(&env, build, failed()).await;
    set_source(&env, "image").await;

    assert_eq!(started(&env, &BUILDS).await, 1);
}

#[tokio::test]
async fn the_default_image_source_needs_a_configured_default() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    set_source(&env, "default").await;
    assert_eq!(
        started(&env, &building_image_sources()).await,
        0,
        "no default configured"
    );

    assert_eq!(started(&env, &default_image_sources()).await, 1);
}

#[tokio::test]
async fn the_build_source_needs_enabled_builds_even_with_a_successful_build() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    set_source(&env, "build").await;
    let build = start_build(&env).await;
    end_build(&env, build, succeeded()).await;

    assert_eq!(started(&env, &ImageSources::default()).await, 0);
}

#[tokio::test]
async fn a_running_run_is_not_affected_by_a_new_build() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    set_source(&env, "build").await;
    let first = start_build(&env).await;
    end_build(&env, first, succeeded()).await;
    assert_eq!(started(&env, &BUILDS).await, 1);

    start_build(&env).await;

    let states: Vec<String> = sqlx::query_scalar("SELECT state FROM runs")
        .fetch_all(&env.pool)
        .await
        .unwrap();
    assert_eq!(states, ["pending"]);
}

#[tokio::test]
async fn a_run_keeps_the_image_it_was_provisioned_with() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    let run = env.insert_run(env.task.id, 1, "provisioning").await;
    assert_eq!(run_image(&env.pool, run).await.unwrap(), None);

    let first = pin_run_image(&env.pool, run, "r/df:ab-5@sha256:9f")
        .await
        .unwrap();
    let again = pin_run_image(&env.pool, run, "r/df:cd-6@sha256:aa")
        .await
        .unwrap();

    assert_eq!(first, "r/df:ab-5@sha256:9f");
    assert_eq!(again, first);
    assert_eq!(run_image(&env.pool, run).await.unwrap(), Some(first));
}
