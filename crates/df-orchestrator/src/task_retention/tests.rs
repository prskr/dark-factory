//! Tests of the task retention scan (change `task-retention`, section 4.4, design D5).

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use df_core::{Principal, ProviderError, TaskId, TaskKey, system_reason};
use jiff::{SignedDuration, Timestamp};
use jiff_sqlx::ToSqlx;
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio::sync::watch;

use super::*;
use crate::OrchestratorConfig;
use crate::testing::Env;

fn days_ago(days: i64) -> Timestamp {
    Timestamp::now() - SignedDuration::from_hours(24 * days)
}

async fn set_status(pool: &PgPool, task_id: TaskId, status: &str) {
    sqlx::query("UPDATE tasks SET status = $2 WHERE id = $1")
        .bind(task_id.as_uuid())
        .bind(status)
        .execute(pool)
        .await
        .unwrap();
}

async fn set_closed_at(pool: &PgPool, task_id: TaskId, closed_at: Timestamp) {
    sqlx::query("UPDATE tasks SET closed_at = $2 WHERE id = $1")
        .bind(task_id.as_uuid())
        .bind(closed_at.to_sqlx())
        .execute(pool)
        .await
        .unwrap();
}

async fn set_instance_period(pool: &PgPool, days: i64, changed_at: Option<Timestamp>) {
    sqlx::query("UPDATE instance_retention SET delete_after_days = $1, changed_at = $2")
        .bind(days)
        .bind(changed_at.map(ToSqlx::to_sqlx))
        .execute(pool)
        .await
        .unwrap();
}

/// Deletes the task by hand, as a board member would.
async fn delete_manually(pool: &PgPool, key: &TaskKey) {
    let mut tx = pool.begin().await.unwrap();
    df_db::delete_task(
        &mut tx,
        key,
        &Principal::system("test"),
        df_db::DeletePolicy::Manual,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
}

/// Backdates the deletion of `task_id` by `minutes`.
async fn backdate_deleted_at(pool: &PgPool, task_id: TaskId, minutes: i64) {
    sqlx::query("UPDATE tasks SET deleted_at = now() - $2 * interval '1 minute' WHERE id = $1")
        .bind(task_id.as_uuid())
        .bind(minutes)
        .execute(pool)
        .await
        .unwrap();
}

async fn purged_at(pool: &PgPool, task_id: TaskId) -> Option<Timestamp> {
    sqlx::query_scalar::<_, Option<jiff_sqlx::Timestamp>>(
        "SELECT purged_at FROM tasks WHERE id = $1",
    )
    .bind(task_id.as_uuid())
    .fetch_one(pool)
    .await
    .unwrap()
    .map(Into::into)
}

async fn count(pool: &PgPool, sql: &'static str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}

/// A deletable task: completed, its only run terminal.
async fn make_deletable(env: &Env, task_id: TaskId) {
    set_status(&env.ctx.pool, task_id, "completed").await;
    env.insert_run(task_id, 1, "succeeded").await;
}

// Scenario "Due task" and "Purge after delete": the scan tombstones the due tree as the
// retention policy, and the scan after the delay purges it.
#[tokio::test]
async fn a_due_tree_is_tombstoned_as_the_retention_policy_and_purged_after_the_delay() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    set_instance_period(&pool, 90, Some(days_ago(30))).await;
    make_deletable(&env, env.task.id).await;
    set_closed_at(&pool, env.task.id, days_ago(91)).await;
    let retention = TaskRetention::new(env.ctx.clone());
    let now = Timestamp::now();

    let counts = retention.scan(now, || false).await.unwrap();

    assert_eq!(counts.tombstoned, 1);
    assert_eq!(counts.purged, 0, "the 15-minute delay (D5)");
    let deleted_by: Value = sqlx::query_scalar("SELECT deleted_by FROM tasks WHERE id = $1")
        .bind(env.task.id.as_uuid())
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        deleted_by,
        serde_json::to_value(Principal::system(system_reason::RETENTION)).unwrap()
    );
    let audits: Vec<Value> =
        sqlx::query_scalar("SELECT details FROM audit_log WHERE action = 'task.delete'")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(audits.len(), 1);
    assert_eq!(audits[0]["policy"], json!("retention"));
    assert_eq!(audits[0]["period_days"], json!(90));
    assert_eq!(audits[0]["source"], json!("instance"));

    // The scan after the delay purges the task.
    let counts = retention
        .scan(now + SignedDuration::from_mins(20), || false)
        .await
        .unwrap();
    assert_eq!(counts.purged, 1);
    assert!(purged_at(&pool, env.task.id).await.is_some());
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM task_messages WHERE task_id = (SELECT id FROM tasks WHERE key = 'DF-1')"
        )
        .await,
        0,
        "the content is gone"
    );
}

// Scenario "Deleted just before a scan": a task deleted five minutes ago keeps its content; the
// scan after the delay purges it.
#[tokio::test]
async fn a_task_deleted_five_minutes_ago_is_not_purged_yet() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    make_deletable(&env, env.task.id).await;
    delete_manually(&pool, &env.task.key).await;
    backdate_deleted_at(&pool, env.task.id, 5).await;
    let retention = TaskRetention::new(env.ctx.clone());

    let counts = retention.scan(Timestamp::now(), || false).await.unwrap();
    assert_eq!(counts.purged, 0);
    assert!(purged_at(&pool, env.task.id).await.is_none());
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM task_messages WHERE task_id = (SELECT id FROM tasks WHERE key = 'DF-1')"
        )
        .await,
        1,
        "the content stays"
    );

    let counts = retention
        .scan(Timestamp::now() + SignedDuration::from_mins(16), || false)
        .await
        .unwrap();
    assert_eq!(counts.purged, 1);
    assert!(purged_at(&pool, env.task.id).await.is_some());
}

// Scenario of D11: a live export lease holds the task; once the lease expires, the scan purges
// the task and removes the lease row.
#[tokio::test]
async fn a_task_with_a_live_export_lease_is_purged_only_after_the_lease_expires() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    make_deletable(&env, env.task.id).await;
    delete_manually(&pool, &env.task.key).await;
    backdate_deleted_at(&pool, env.task.id, 20).await;
    let lease = uuid::Uuid::now_v7();
    sqlx::query("INSERT INTO task_export_leases (id, task_id, expires_at) VALUES ($1, $2, now() + interval '5 minutes')")
        .bind(lease)
        .bind(env.task.id.as_uuid())
        .execute(&pool)
        .await
        .unwrap();
    let retention = TaskRetention::new(env.ctx.clone());

    let counts = retention.scan(Timestamp::now(), || false).await.unwrap();
    assert_eq!(counts.purged, 0, "the live lease holds the task");
    assert!(purged_at(&pool, env.task.id).await.is_none());

    // The lease expires (a crashed replica): the next scan purges the task and removes the row.
    sqlx::query(
        "UPDATE task_export_leases SET expires_at = now() - interval '1 minute' WHERE id = $1",
    )
    .bind(lease)
    .execute(&pool)
    .await
    .unwrap();
    let counts = retention
        .scan(Timestamp::now() + SignedDuration::from_mins(1), || false)
        .await
        .unwrap();
    assert_eq!(counts.purged, 1);
    assert_eq!(counts.leases_removed, 1);
    assert!(purged_at(&pool, env.task.id).await.is_some());
    assert_eq!(
        count(&pool, "SELECT count(*) FROM task_export_leases").await,
        0
    );
}

// Scenario "Leader change during a purge": a stop between the batches leaves the rest for the
// next scan, which resumes and finishes.
#[tokio::test]
async fn a_stop_in_the_middle_of_a_purge_resumes_at_the_next_scan() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    make_deletable(&env, env.task.id).await;
    let run = env.insert_run(env.task.id, 2, "succeeded").await;
    sqlx::query(
        r"INSERT INTO transcript_items (task_id, run_id, revision, kind, state, source_key, schema_version, occurred_at, updated_at, payload)
         SELECT $1, $2, g, 'notice', 'complete', 'test-' || g, 1, now(), now(), '{}'::jsonb
         FROM generate_series(1, 1500) AS g",
    )
    .bind(env.task.id.as_uuid())
    .bind(run.as_uuid())
    .execute(&pool)
    .await
    .unwrap();
    delete_manually(&pool, &env.task.key).await;
    backdate_deleted_at(&pool, env.task.id, 20).await;
    let retention = TaskRetention::new(env.ctx.clone());
    let now = Timestamp::now();

    // The stop turns true after the first batch of the transcript items.
    let calls = AtomicUsize::new(0);
    let stopping = || calls.fetch_add(1, Ordering::SeqCst) >= 2;
    let counts = retention.scan(now, stopping).await.unwrap();
    assert_eq!(counts.purged, 0);
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM transcript_items WHERE task_id = (SELECT id FROM tasks WHERE key = 'DF-1')"
        )
        .await,
        500,
        "one batch of 1000 is gone, the rest waits"
    );
    assert!(purged_at(&pool, env.task.id).await.is_none());

    // The next scan resumes and finishes the purge.
    let counts = retention.scan(now, || false).await.unwrap();
    assert_eq!(counts.purged, 1);
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM transcript_items WHERE task_id = (SELECT id FROM tasks WHERE key = 'DF-1')"
        )
        .await,
        0
    );
    assert!(purged_at(&pool, env.task.id).await.is_some());
}

// Scenario "Not deletable when due": a due tree with a running subtask is skipped, and neither
// task is deleted.
#[tokio::test]
async fn a_due_tree_with_a_running_subtask_is_skipped() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    set_instance_period(&pool, 90, Some(days_ago(30))).await;
    make_deletable(&env, env.task.id).await;
    set_closed_at(&pool, env.task.id, days_ago(91)).await;
    let subtask = env.subtask_of(&env.task).await;
    set_status(&pool, subtask.id, "running").await;
    env.insert_run(subtask.id, 1, "running").await;
    let retention = TaskRetention::new(env.ctx.clone());

    let counts = retention.scan(Timestamp::now(), || false).await.unwrap();

    assert_eq!(counts.tombstoned, 0);
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM tasks WHERE deleted_at IS NOT NULL"
        )
        .await,
        0,
        "neither task is deleted"
    );
}

// Scenario "Volume provider unavailable": the failing volume deletion of the oldest task is
// logged and does not block the next task; the failed task is tried again at the next scan.
#[tokio::test]
async fn a_failing_volume_deletion_does_not_block_the_next_task() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let second = env.second_task().await;
    make_deletable(&env, env.task.id).await;
    make_deletable(&env, second).await;
    delete_manually(&pool, &env.task.key).await;
    let second_key: String = sqlx::query_scalar("SELECT key FROM tasks WHERE id = $1")
        .bind(second.as_uuid())
        .fetch_one(&pool)
        .await
        .unwrap();
    delete_manually(&pool, &second_key.parse().unwrap()).await;
    // The oldest deletion first: DF-1 before DF-2.
    backdate_deleted_at(&pool, env.task.id, 21).await;
    backdate_deleted_at(&pool, second, 20).await;
    // DF-1 still has its volume.
    sqlx::query("UPDATE tasks SET volume_provisioned_at = now() WHERE id = $1")
        .bind(env.task.id.as_uuid())
        .execute(&pool)
        .await
        .unwrap();
    env.provider
        .push_delete_volume_result(Err(ProviderError::Backend("no capacity".into())));
    let retention = TaskRetention::new(env.ctx.clone());
    let now = Timestamp::now();

    let counts = retention.scan(now, || false).await.unwrap();

    assert_eq!(counts.purged, 1, "DF-2 is purged in the same scan");
    assert!(purged_at(&pool, second).await.is_some());
    assert!(
        purged_at(&pool, env.task.id).await.is_none(),
        "DF-1 is tried again at the next scan"
    );
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM task_messages WHERE task_id = (SELECT id FROM tasks WHERE key = 'DF-1')"
        )
        .await,
        0,
        "DF-1's content tables were purged before the volume failed"
    );
    assert!(
        env.provider.calls().iter().any(|c| matches!(
            c,
            df_core::testing::SandboxCall::DeleteTaskVolume(v) if v.volume_name == "task-df-1"
        )),
        "the volume deletion of DF-1 was attempted"
    );

    // The next scan retries DF-1 and finishes, volume included.
    let counts = retention
        .scan(now + SignedDuration::from_mins(1), || false)
        .await
        .unwrap();
    assert_eq!(counts.purged, 1);
    assert!(purged_at(&pool, env.task.id).await.is_some());
    let volume_deleted_at: Option<jiff_sqlx::Timestamp> =
        sqlx::query_scalar("SELECT volume_deleted_at FROM tasks WHERE id = $1")
            .bind(env.task.id.as_uuid())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(
        volume_deleted_at.is_some(),
        "the retry deleted the volume of DF-1"
    );
}

// The carried-over call site of `sync_instance_period` (3.5): the first scan after gaining
// leadership stores the configured period and audits the change (D3, D10).
#[tokio::test]
async fn the_first_scan_as_leader_syncs_the_instance_period() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let mut env = Env::new(pool.clone()).await;
    let mut config = OrchestratorConfig::clone(&env.ctx.config);
    config.task_retention.delete_after_days = 30;
    env.ctx.config = Arc::new(config);
    let retention = TaskRetention::new(env.ctx.clone());
    let (_leader_tx, leader_rx) = watch::channel(true);
    let (stop_tx, stop_rx) = watch::channel(false);
    let task = tokio::spawn(async move { retention.run(leader_rx, stop_rx).await });

    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        let days: i32 =
            sqlx::query_scalar("SELECT delete_after_days FROM instance_retention WHERE id = true")
                .fetch_one(&pool)
                .await
                .unwrap();
        if days == 30 {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the instance period was not synced"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    stop_tx.send(true).unwrap();
    task.await.unwrap();

    let audits: Vec<Value> = sqlx::query_scalar(
        "SELECT details FROM audit_log WHERE action = 'instance.task_retention'",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(audits, vec![json!({ "before": 0, "after": 30 })]);
}

// Spec "Purge in batches": one failing due candidate is logged and stops neither the next
// candidate nor the purge. The corrupt candidate's key satisfies the `tasks_key_check` regex
// but its number overflows u64, so `TaskKey::parse` refuses it and evaluating it fails.
#[tokio::test]
async fn a_failing_due_candidate_does_not_stop_the_next_candidate_or_the_purge() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    set_instance_period(&pool, 90, Some(days_ago(30))).await;
    // The healthy due tree.
    make_deletable(&env, env.task.id).await;
    set_closed_at(&pool, env.task.id, days_ago(91)).await;
    // The corrupt candidate, closed long ago like the healthy one. The row copies the NOT NULL
    // columns of the seeded task; only id, number, key, status and closed_at differ.
    sqlx::query(
        r"INSERT INTO tasks (id, project_id, number, key, title, title_source, description,
         persona_id, status, created_by, closed_at)
         SELECT $1, project_id, 99, 'DF-99999999999999999999999', 'Corrupt', title_source,
                description, persona_id, 'completed', created_by, $2
         FROM tasks WHERE id = $3",
    )
    .bind(uuid::Uuid::now_v7())
    .bind(days_ago(91).to_sqlx())
    .bind(env.task.id.as_uuid())
    .execute(&pool)
    .await
    .unwrap();
    // A deleted task waiting for its purge.
    let second = env.second_task().await;
    make_deletable(&env, second).await;
    let second_key: String = sqlx::query_scalar("SELECT key FROM tasks WHERE id = $1")
        .bind(second.as_uuid())
        .fetch_one(&pool)
        .await
        .unwrap();
    delete_manually(&pool, &second_key.parse().unwrap()).await;
    backdate_deleted_at(&pool, second, 20).await;
    let retention = TaskRetention::new(env.ctx.clone());

    let counts = retention.scan(Timestamp::now(), || false).await.unwrap();

    assert_eq!(counts.tombstoned, 1, "the healthy candidate is tombstoned");
    let deleted_at: Option<jiff_sqlx::Timestamp> =
        sqlx::query_scalar("SELECT deleted_at FROM tasks WHERE id = $1")
            .bind(env.task.id.as_uuid())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(deleted_at.is_some(), "the healthy tree is deleted");
    assert_eq!(counts.purged, 1, "the purge still runs");
    assert!(purged_at(&pool, second).await.is_some());
}

// D5 step 1: with retention off everywhere (no instance period, no project period) the due step
// is skipped — a long-closed task is not tombstoned — and the purge still runs.
#[tokio::test]
async fn with_retention_off_a_long_closed_task_is_not_tombstoned_and_the_purge_still_runs() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    make_deletable(&env, env.task.id).await;
    set_closed_at(&pool, env.task.id, days_ago(400)).await;
    let second = env.second_task().await;
    make_deletable(&env, second).await;
    let second_key: String = sqlx::query_scalar("SELECT key FROM tasks WHERE id = $1")
        .bind(second.as_uuid())
        .fetch_one(&pool)
        .await
        .unwrap();
    delete_manually(&pool, &second_key.parse().unwrap()).await;
    backdate_deleted_at(&pool, second, 20).await;
    let retention = TaskRetention::new(env.ctx.clone());

    let counts = retention.scan(Timestamp::now(), || false).await.unwrap();

    assert_eq!(counts.tombstoned, 0, "retention is off: nothing is due");
    let deleted_at: Option<jiff_sqlx::Timestamp> =
        sqlx::query_scalar("SELECT deleted_at FROM tasks WHERE id = $1")
            .bind(env.task.id.as_uuid())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(
        deleted_at.is_none(),
        "the long-closed task is not tombstoned"
    );
    assert_eq!(counts.purged, 1, "the purge still runs");
    assert!(purged_at(&pool, second).await.is_some());
}

// D3: a replica that wins the election after its first tick syncs the instance period at the
// change, not an hour later at the next tick.
#[tokio::test]
async fn a_replica_that_wins_the_election_after_its_first_tick_syncs_at_the_change() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let mut env = Env::new(pool.clone()).await;
    let mut config = OrchestratorConfig::clone(&env.ctx.config);
    config.task_retention.delete_after_days = 30;
    env.ctx.config = Arc::new(config);
    let mut retention = TaskRetention::new(env.ctx.clone());
    let tick = Arc::new(tokio::sync::Notify::new());
    retention.tick_hook = Some(tick.clone());
    let (leader_tx, leader_rx) = watch::channel(false);
    let (stop_tx, stop_rx) = watch::channel(false);
    let task = tokio::spawn(async move { retention.run(leader_rx, stop_rx).await });

    // Wait for the first (immediate) tick to have run while this replica is not leader: the tick
    // hook is the observable signal. A yield would not do — the timer rounds its deadline up to
    // the next millisecond and can fire after the leadership change below, syncing the period
    // itself and hiding a broken sync at the change.
    tokio::time::timeout(Duration::from_secs(10), tick.notified())
        .await
        .expect("the first tick ran");
    let days: i32 =
        sqlx::query_scalar("SELECT delete_after_days FROM instance_retention WHERE id = true")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        days, 0,
        "not leader at the first tick: nothing is synced yet"
    );

    // Win the election: the period is synced at the change, not at the next hourly tick.
    leader_tx.send(true).unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        let days: i32 =
            sqlx::query_scalar("SELECT delete_after_days FROM instance_retention WHERE id = true")
                .fetch_one(&pool)
                .await
                .unwrap();
        if days == 30 {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the instance period was not synced at the leadership change"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    stop_tx.send(true).unwrap();
    task.await.unwrap();
}

// A stop that is already set when `run` starts ends the loop at once, before the immediate
// first tick of the interval could sync the period or run a scan.
#[tokio::test]
async fn a_stop_that_is_already_set_ends_the_loop_without_a_tick() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let mut env = Env::new(pool.clone()).await;
    let mut config = OrchestratorConfig::clone(&env.ctx.config);
    config.task_retention.delete_after_days = 30;
    env.ctx.config = Arc::new(config);
    let retention = TaskRetention::new(env.ctx.clone());
    let (_leader_tx, leader_rx) = watch::channel(true);
    let (_stop_tx, stop_rx) = watch::channel(true);
    let task = tokio::spawn(async move { retention.run(leader_rx, stop_rx).await });

    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .expect("a stop that is already set ends the loop at once")
        .unwrap();

    // No tick ran: the instance period is not synced.
    let days: i32 =
        sqlx::query_scalar("SELECT delete_after_days FROM instance_retention WHERE id = true")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(days, 0, "the loop ended before its first tick");
}

// Task 4.4, D11: a task whose export lease has finished (not only an expired one) is purged at
// the next scan; only a live lease holds the task.
#[tokio::test]
async fn a_task_whose_export_lease_has_finished_is_purged_at_the_next_scan() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    make_deletable(&env, env.task.id).await;
    delete_manually(&pool, &env.task.key).await;
    backdate_deleted_at(&pool, env.task.id, 20).await;
    // A lease whose export finished, still unexpired.
    sqlx::query(
        r"INSERT INTO task_export_leases (id, task_id, expires_at, finished_at)
         VALUES ($1, $2, now() + interval '5 minutes', now())",
    )
    .bind(uuid::Uuid::now_v7())
    .bind(env.task.id.as_uuid())
    .execute(&pool)
    .await
    .unwrap();
    let retention = TaskRetention::new(env.ctx.clone());

    let counts = retention.scan(Timestamp::now(), || false).await.unwrap();

    assert_eq!(counts.purged, 1, "a finished lease does not hold the task");
    assert!(purged_at(&pool, env.task.id).await.is_some());
}
