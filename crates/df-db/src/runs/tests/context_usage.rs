//! The context window fill of a run (`run-orchestration`, "Context usage of a run"),
//! container-backed.

use df_core::RunId;

use super::*;
use crate::model_usage::{Inserted, UsageCaller, UsageRecord, insert_usage};
use crate::runs::{ContextUsage, set_context_usage};
use crate::task_views::list_runs;

fn usage(used: u64, size: u64) -> ContextUsage {
    ContextUsage { used, size }
}

async fn env() -> Env {
    Env::new(df_test_postgres::migrated_pool(&df_db::MIGRATOR).await).await
}

async fn stored(env: &Env) -> Vec<Option<ContextUsage>> {
    let mut runs = list_runs(&env.pool, env.task.id).await.unwrap();
    runs.sort_by_key(|run| run.number);
    runs.into_iter().map(|run| run.context).collect()
}

async fn running_run(env: &Env) -> RunId {
    env.insert_run(env.task.id, 1, "running").await
}

#[tokio::test]
async fn the_latest_context_usage_wins() {
    let env = env().await;
    let run = running_run(&env).await;

    set_context_usage(&env.pool, run, usage(100_000, 200_000))
        .await
        .unwrap();
    set_context_usage(&env.pool, run, usage(142_000, 200_000))
        .await
        .unwrap();

    assert_eq!(stored(&env).await, [Some(usage(142_000, 200_000))]);
}

#[tokio::test]
async fn a_changed_window_replaces_the_stored_one() {
    let env = env().await;
    let run = running_run(&env).await;

    set_context_usage(&env.pool, run, usage(50_000, 1_000_000))
        .await
        .unwrap();
    set_context_usage(&env.pool, run, usage(52_000, 200_000))
        .await
        .unwrap();

    assert_eq!(stored(&env).await, [Some(usage(52_000, 200_000))]);
}

#[tokio::test]
async fn an_unchanged_context_usage_reports_no_change() {
    let env = env().await;
    let run = running_run(&env).await;

    let first = set_context_usage(&env.pool, run, usage(100, 200))
        .await
        .unwrap();
    let again = set_context_usage(&env.pool, run, usage(100, 200))
        .await
        .unwrap();
    let changed = set_context_usage(&env.pool, run, usage(101, 200))
        .await
        .unwrap();

    assert_eq!((first, again, changed), (true, false, true));
}

#[tokio::test]
async fn a_zero_window_is_ignored() {
    let env = env().await;
    let run = running_run(&env).await;
    set_context_usage(&env.pool, run, usage(100, 200))
        .await
        .unwrap();

    let changed = set_context_usage(&env.pool, run, usage(100, 0))
        .await
        .unwrap();

    assert!(!changed);
    assert_eq!(stored(&env).await, [Some(usage(100, 200))]);
}

#[tokio::test]
async fn a_run_without_a_report_has_no_context_usage() {
    let env = env().await;
    running_run(&env).await;

    assert_eq!(stored(&env).await, [None]);
}

#[tokio::test]
async fn an_oversized_value_is_capped_to_what_the_column_holds() {
    let env = env().await;
    let run = running_run(&env).await;

    set_context_usage(&env.pool, run, usage(u64::MAX, u64::MAX))
        .await
        .unwrap();

    let max = i64::MAX.cast_unsigned();
    assert_eq!(stored(&env).await, [Some(usage(max, max))]);
}

#[tokio::test]
async fn the_context_usage_stays_after_the_run_ends() {
    let env = env().await;
    let run = running_run(&env).await;
    set_context_usage(&env.pool, run, usage(142_000, 200_000))
        .await
        .unwrap();

    end_run(&env.pool, &end_with(run, RunOutcome::Completed), &config())
        .await
        .unwrap();

    assert_eq!(stored(&env).await, [Some(usage(142_000, 200_000))]);
}

#[tokio::test]
async fn a_continuation_run_starts_without_a_context_usage() {
    let env = env().await;
    let first = running_run(&env).await;
    set_context_usage(&env.pool, first, usage(90, 100))
        .await
        .unwrap();
    end_run(
        &env.pool,
        &end_with(first, RunOutcome::Completed),
        &config(),
    )
    .await
    .unwrap();
    env.insert_run(env.task.id, 2, "running").await;

    assert_eq!(stored(&env).await, [Some(usage(90, 100)), None]);
}

#[tokio::test]
async fn the_context_usage_does_not_change_the_usage_of_the_run() {
    let env = env().await;
    let run = running_run(&env).await;
    let record = UsageRecord {
        request_id: Uuid::now_v7(),
        caller: UsageCaller::Run(run.as_uuid()),
        recorded_at: Timestamp::now(),
        model: Some("claude-sonnet-5-5".into()),
        wire_api: df_core::model_provider::WireApi::AnthropicMessages,
        upstream_status: Some(200),
        usage_known: true,
        input_tokens: 300_000,
        output_tokens: 0,
        cache_read_tokens: 0,
        cache_write_tokens: 0,
    };
    assert_eq!(
        insert_usage(&env.pool, &record).await.unwrap(),
        Inserted::New
    );

    set_context_usage(&env.pool, run, usage(142_000, 200_000))
        .await
        .unwrap();

    let runs = list_runs(&env.pool, env.task.id).await.unwrap();
    assert_eq!(runs[0].usage.len(), 1);
    assert_eq!(runs[0].usage[0].input_tokens, 300_000);
}
