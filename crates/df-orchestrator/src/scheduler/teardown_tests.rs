//! Tests of the sandbox teardown off the scheduler loop (`run-orchestration`, "Teardown does not
//! block the scheduler").

use super::*;
use crate::testing::Env;
use crate::testing::gated::{Gate, GatedProvider};
use df_db::runs::get_run;

// Scenario "Slow teardown" of `run-orchestration`.
#[tokio::test]
async fn a_slow_teardown_does_not_hold_back_the_scheduler_and_is_abandoned_after_the_timeout() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let mut env = Env::new(pool.clone()).await;
    let (entered, _release) = GatedProvider::install(&mut env, Gate::Teardown);
    let silent = env.insert_run(env.task.id, 1, "connecting").await;
    sqlx::query("UPDATE runs SET started_at = now() - interval '1 hour' WHERE id = $1")
        .bind(silent.as_uuid())
        .execute(&pool)
        .await
        .unwrap();
    let other_task = env.second_task().await;
    let starting = env.insert_run(other_task, 1, "provisioning").await;
    let scheduler = Scheduler::new(env.ctx.clone());
    let mut background = JoinSet::new();
    let (logs, _guard) = df_telemetry::testing::capture("warn");

    // The run that never connected ends at once although its sandbox delete hangs.
    tokio::time::timeout(
        Duration::from_secs(5),
        scheduler.enforce_timeouts_in(&mut background, Timestamp::now()),
    )
    .await
    .expect("the scheduler does not wait for the teardown")
    .unwrap();
    let run = get_run(&pool, silent).await.unwrap().unwrap();
    assert_eq!(
        (run.state, run.outcome),
        (RunState::Failed, Some(RunOutcome::ConnectTimeout))
    );
    entered.notified().await;

    // An event of another run is applied while the delete is held.
    scheduler
        .handle_event_in(
            &mut background,
            SandboxEvent::Started {
                run_id: starting,
                pod_ip: "10.0.0.8".parse().unwrap(),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        get_run(&pool, starting).await.unwrap().unwrap().state,
        RunState::Connecting
    );
    assert_eq!(background.len(), 1, "the teardown runs in the background");

    // The delete is given up after 60 s, with a log entry. The clock stops here, after the last
    // use of the database, and moves only by `advance`.
    tokio::time::pause();
    assert_eq!(TEARDOWN_TIMEOUT, Duration::from_secs(60), "the spec's 60 s");
    tokio::time::advance(Duration::from_secs(59)).await;
    assert!(
        background.try_join_next().is_none(),
        "the delete has not finished after 59 s"
    );
    assert!(!logs.text().contains("abandoned"), "not abandoned yet");
    tokio::time::advance(Duration::from_secs(2)).await;
    background.join_next().await.expect("one task").unwrap();
    let captured = logs.text();
    assert!(captured.contains("abandoned"), "{captured}");
    assert!(captured.contains(&silent.to_string()), "{captured}");
}
