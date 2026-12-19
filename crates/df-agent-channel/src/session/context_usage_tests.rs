//! What the control plane does with `ContextUsage` (`run-orchestration`, "Context usage of a
//! run"; `agent-channel`, "Context usage message").

use df_core::RunId;
use df_db::notify::publish;
use df_db::runs::ContextUsage as Stored;
use df_db::task_views::list_runs;
use df_proto::agent::v1::ContextUsage;
use tokio::sync::broadcast::Receiver;

use super::tests::{hello, msg, run_session};
use super::*;
use crate::testing::Env;

fn usage(used: u64, size: u64) -> agent_message::Body {
    agent_message::Body::ContextUsage(ContextUsage { used, size })
}

async fn stored(env: &Env, run: RunId) -> Option<Stored> {
    let runs = list_runs(&env.ctx.pool, env.task.id).await.unwrap();
    runs.into_iter()
        .find(|r| r.id == run.as_uuid())
        .unwrap()
        .context
}

/// The `TaskChanged` and `RunChanged` notifications up to a sentinel published afterwards:
/// notifications of one connection arrive in order, so the sentinel ends the wait.
async fn published(env: &Env, mut notes: Receiver<Notification>) -> Vec<Notification> {
    publish(&env.ctx.pool, &Notification::EgressPolicy)
        .await
        .unwrap();
    let mut seen = Vec::new();
    loop {
        match tokio::time::timeout(Duration::from_secs(30), notes.recv()).await {
            Ok(Ok(Notification::EgressPolicy)) => return seen,
            Ok(Ok(note @ (Notification::TaskChanged { .. } | Notification::RunChanged { .. }))) => {
                seen.push(note);
            }
            Ok(Ok(_)) => {}
            other => panic!("sentinel not received: {other:?}"),
        }
    }
}

#[tokio::test]
async fn a_context_usage_is_stored_on_the_run_and_publishes_a_task_change_only() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    let run = env.running_run().await;
    let notes = env.ctx.notifier.subscribe();

    run_session(&env, run, vec![hello(), msg(1, usage(142_000, 200_000))])
        .await
        .unwrap();

    assert_eq!(
        stored(&env, run).await,
        Some(Stored {
            used: 142_000,
            size: 200_000
        })
    );
    let seen = published(&env, notes).await;
    assert_eq!(
        task_changes(&seen),
        [Notification::TaskChanged {
            task_id: env.task.id
        }]
    );
    // The session start publishes `RunChanged`; the value adds none to it.
    let baseline_env = Env::new(df_test_postgres::migrated_pool(&df_db::MIGRATOR).await).await;
    let baseline_run = baseline_env.running_run().await;
    let baseline_notes = baseline_env.ctx.notifier.subscribe();
    run_session(&baseline_env, baseline_run, vec![hello()])
        .await
        .unwrap();
    let baseline = published(&baseline_env, baseline_notes).await;
    assert_eq!(run_changes(&seen), run_changes(&baseline));
}

fn task_changes(seen: &[Notification]) -> Vec<Notification> {
    let is_task_change = |n: &&Notification| matches!(n, Notification::TaskChanged { .. });
    seen.iter().filter(is_task_change).cloned().collect()
}

fn run_changes(seen: &[Notification]) -> usize {
    seen.iter()
        .filter(|n| matches!(n, Notification::RunChanged { .. }))
        .count()
}

#[tokio::test]
async fn an_unchanged_context_usage_publishes_nothing() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    let run = env.running_run().await;
    set_context_usage(
        &env.ctx.pool,
        run,
        Stored {
            used: 142_000,
            size: 200_000,
        },
    )
    .await
    .unwrap();
    let notes = env.ctx.notifier.subscribe();

    run_session(&env, run, vec![hello(), msg(1, usage(142_000, 200_000))])
        .await
        .unwrap();

    assert!(task_changes(&published(&env, notes).await).is_empty());
}

#[tokio::test]
async fn a_context_usage_with_a_zero_window_is_ignored() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    let run = env.running_run().await;
    let notes = env.ctx.notifier.subscribe();

    run_session(&env, run, vec![hello(), msg(1, usage(10, 0))])
        .await
        .unwrap();

    assert_eq!(stored(&env, run).await, None);
    assert!(task_changes(&published(&env, notes).await).is_empty());
}
