//! Tests of the run scheduler.

use super::*;
use crate::testing::gated::{Gate, GatedProvider};
use crate::testing::{Env, task_resume_state};
use df_core::config::RunsConfig;
use df_core::run_transition::cancel_deadline;
use df_core::testing::SandboxCall;
use df_core::{DataVolume, ProviderError, SecretStore, TaskStatus};
use df_db::runs::{get_run, list_overdue_runs};
use jiff_sqlx::ToSqlx;
use sqlx::PgPool;

pub(super) fn pvc(claim_name: &str) -> DataVolume {
    DataVolume::Pvc {
        claim_name: claim_name.to_string(),
    }
}

/// One pass of the production code: start and provision what is queued, then enforce
/// timeouts.
async fn tick(scheduler: &Scheduler, now: Timestamp) -> Result<(), OrchestratorError> {
    let mut provisions = JoinSet::new();
    let ticked = scheduler.tick(&mut provisions, now).await;
    while provisions.join_next().await.is_some() {}
    ticked
}

async fn task_status(pool: &PgPool, env: &Env) -> String {
    sqlx::query_scalar("SELECT status FROM tasks WHERE id = $1")
        .bind(env.task.id.as_uuid())
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn only_run(pool: &PgPool) -> RunRow {
    let runs = list_runs(pool).await;
    assert_eq!(runs.len(), 1, "expected exactly one run");
    runs.into_iter().next().unwrap()
}

async fn list_runs(pool: &PgPool) -> Vec<RunRow> {
    let ids: Vec<uuid::Uuid> = sqlx::query_scalar("SELECT id FROM runs ORDER BY number")
        .fetch_all(pool)
        .await
        .unwrap();
    let mut runs = Vec::new();
    for id in ids {
        runs.push(get_run(pool, RunId::from_uuid(id)).await.unwrap().unwrap());
    }
    runs
}

#[tokio::test]
async fn new_task_gets_a_run_and_a_sandbox() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    tick(&Scheduler::new(env.ctx.clone()), Timestamp::now())
        .await
        .unwrap();

    let run = only_run(&pool).await;
    assert_eq!((run.number, run.state), (1, RunState::Provisioning));
    assert_eq!(task_status(&pool, &env).await, "running");
    let calls = env.provider.calls();
    assert!(matches!(&calls[0], SandboxCall::EnsureTaskVolume(v) if v.volume_name == "task-df-1"));
    let spec = calls
        .iter()
        .find_map(|c| match c {
            SandboxCall::Provision(spec) => Some(spec),
            _ => None,
        })
        .expect("a provision call");
    assert_eq!(spec.run_id, run.id);
    assert_eq!(spec.image, "registry.example.org/df/project:latest");
    assert_eq!(spec.harness.as_deref(), Some("claude-code"));
    assert_eq!(spec.labels["dark-factory.io/task-key"], "DF-1");
}

#[tokio::test]
async fn a_persona_without_a_signing_key_gets_one_before_its_sandbox_is_provisioned() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let key_secret = df_core::GeneratedSecrets::Kubernetes.persona_key(env.persona_id);
    assert!(env.secrets.get(&key_secret).await.is_err(), "no key yet");

    tick(&Scheduler::new(env.ctx.clone()), Timestamp::now())
        .await
        .unwrap();

    assert_eq!(env.secrets.created().len(), 1);
    assert_eq!(env.secrets.created()[0].0, key_secret);
    let fingerprint: Option<String> =
        sqlx::query_scalar("SELECT signing_fingerprint FROM personas WHERE id = $1")
            .bind(env.persona_id.as_uuid())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(fingerprint.is_some_and(|f| f.starts_with("SHA256:")));
    assert!(
        env.provider
            .calls()
            .iter()
            .any(|c| matches!(c, SandboxCall::Provision(_)))
    );
}

#[tokio::test]
async fn a_run_fails_to_provision_when_the_signing_key_cannot_be_created() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let key_secret = df_core::GeneratedSecrets::Kubernetes.persona_key(env.persona_id);
    env.secrets.insert_error(
        &key_secret,
        df_core::SecretError::Backend("forbidden".into()),
    );

    tick(&Scheduler::new(env.ctx.clone()), Timestamp::now())
        .await
        .unwrap();

    let run = only_run(&pool).await;
    assert_eq!(run.outcome, Some(RunOutcome::ProvisioningFailed));
    assert!(
        !env.provider
            .calls()
            .iter()
            .any(|c| matches!(c, SandboxCall::Provision(_)))
    );
}

async fn volume_deleted_at(pool: &PgPool, env: &Env) -> Option<Timestamp> {
    sqlx::query_scalar::<_, Option<jiff_sqlx::Timestamp>>(
        "SELECT volume_deleted_at FROM tasks WHERE id = $1",
    )
    .bind(env.task.id.as_uuid())
    .fetch_one(pool)
    .await
    .unwrap()
    .map(Into::into)
}

async fn mark_volume_deleted(pool: &PgPool, env: &Env) {
    sqlx::query("UPDATE tasks SET volume_deleted_at = now() WHERE id = $1")
        .bind(env.task.id.as_uuid())
        .execute(pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn deleted_volume_is_recreated_before_the_next_run_and_the_marker_cleared() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    mark_volume_deleted(&pool, &env).await;

    tick(&Scheduler::new(env.ctx.clone()), Timestamp::now())
        .await
        .unwrap();

    let calls = env.provider.calls();
    assert!(matches!(&calls[0], SandboxCall::EnsureTaskVolume(v) if v.volume_name == "task-df-1"));
    assert!(
        matches!(&calls[1], SandboxCall::Provision(spec) if spec.data_volume == pvc("task-df-1"))
    );
    assert_eq!(volume_deleted_at(&pool, &env).await, None);
}

#[tokio::test]
async fn failed_volume_creation_keeps_the_deletion_marker() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    mark_volume_deleted(&pool, &env).await;
    env.provider
        .push_ensure_volume_result(Err(ProviderError::Backend("storage down".into())));

    tick(&Scheduler::new(env.ctx.clone()), Timestamp::now())
        .await
        .unwrap();

    assert_eq!(
        only_run(&pool).await.outcome,
        Some(RunOutcome::ProvisioningFailed)
    );
    assert!(volume_deleted_at(&pool, &env).await.is_some());
}

#[tokio::test]
async fn the_next_run_after_a_workspace_reset_recreates_the_volume() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    env.insert_run(env.task.id, 1, "succeeded").await;
    sqlx::query("UPDATE tasks SET status = 'waiting' WHERE id = $1")
        .bind(env.task.id.as_uuid())
        .execute(&pool)
        .await
        .unwrap();
    df_db::volumes::reset_workspace(
        &pool,
        env.ctx.provider.as_ref(),
        &env.ctx.config.events,
        env.task.id,
        env.human(),
        df_db::volumes::DELETE_TIMEOUT,
    )
    .await
    .unwrap();
    assert!(volume_deleted_at(&pool, &env).await.is_some());

    df_db::queue_message(&pool, env.task.id, env.human(), vec![])
        .await
        .unwrap();
    tick(&Scheduler::new(env.ctx.clone()), Timestamp::now())
        .await
        .unwrap();

    let calls = env.provider.calls();
    assert!(matches!(&calls[0], SandboxCall::DeleteTaskVolume(v) if v.volume_name == "task-df-1"));
    assert!(matches!(&calls[1], SandboxCall::EnsureTaskVolume(v) if v.volume_name == "task-df-1"));
    assert!(
        matches!(&calls[2], SandboxCall::Provision(spec) if spec.data_volume == pvc("task-df-1"))
    );
    assert_eq!(volume_deleted_at(&pool, &env).await, None);
}

#[tokio::test]
async fn two_schedulers_create_exactly_one_run() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let a = Scheduler::new(env.ctx.clone());
    let b = Scheduler::new(env.other_replica().await);
    let now = Timestamp::now();
    let (ra, rb) = tokio::join!(tick(&a, now), tick(&b, now));
    ra.unwrap();
    rb.unwrap();
    assert_eq!(list_runs(&pool).await.len(), 1);
    let provisions = env
        .provider
        .calls()
        .into_iter()
        .filter(|c| matches!(c, SandboxCall::Provision(_)))
        .count();
    assert_eq!(provisions, 1);
}

#[tokio::test]
async fn task_with_an_active_run_is_not_started_again() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    env.insert_run(env.task.id, 1, "running").await;
    tick(&Scheduler::new(env.ctx.clone()), Timestamp::now())
        .await
        .unwrap();
    assert_eq!(list_runs(&pool).await.len(), 1);
}

#[tokio::test]
async fn project_with_an_adapter_command_gets_no_harness_mount() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    sqlx::query("UPDATE projects SET adapter_command = ARRAY['/opt/harness/bin/fake-acp-agent']")
        .execute(&pool)
        .await
        .unwrap();
    tick(&Scheduler::new(env.ctx.clone()), Timestamp::now())
        .await
        .unwrap();

    let spec = env
        .provider
        .calls()
        .into_iter()
        .find_map(|c| match c {
            SandboxCall::Provision(spec) => Some(spec),
            _ => None,
        })
        .expect("a provision call");
    assert_eq!(spec.harness, None);
}

#[tokio::test]
async fn missing_harness_image_ends_the_run_provisioning_failed_naming_the_harness() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    env.provider
        .push_provision_result(Err(ProviderError::InvalidSpec(
            "no image is configured for harness `claude-code`".into(),
        )));
    tick(&Scheduler::new(env.ctx.clone()), Timestamp::now())
        .await
        .unwrap();

    let run = only_run(&pool).await;
    assert_eq!(run.outcome, Some(RunOutcome::ProvisioningFailed));
    assert!(run.detail.contains("claude-code"), "{}", run.detail);
}

#[tokio::test]
async fn provider_rejection_fails_the_run_and_resumes_the_task_later() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    env.provider
        .push_provision_result(Err(ProviderError::Backend("quota exceeded".into())));
    tick(&Scheduler::new(env.ctx.clone()), Timestamp::now())
        .await
        .unwrap();

    let run = only_run(&pool).await;
    assert_eq!(run.state, RunState::Failed);
    assert_eq!(run.outcome, Some(RunOutcome::ProvisioningFailed));
    assert!(run.detail.contains("quota exceeded"));
    assert_eq!(task_status(&pool, &env).await, TaskStatus::Queued.as_str());
    assert_eq!(auto_resumes(&pool, &env).await, 1);
    assert!(
        env.provider
            .calls()
            .contains(&SandboxCall::Teardown(run.id))
    );
}

#[tokio::test]
async fn capacity_rejection_requeues_the_task_without_counting_a_resume() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    env.provider
        .push_provision_result(Err(ProviderError::Capacity("exceeded quota".into())));
    let before = Timestamp::now();
    tick(&Scheduler::new(env.ctx.clone()), before)
        .await
        .unwrap();

    let run = only_run(&pool).await;
    assert_eq!(run.outcome, Some(RunOutcome::ProvisioningFailed));
    assert_eq!(run.detail, "capacity");
    assert_eq!(task_status(&pool, &env).await, "queued");
    assert_eq!(auto_resumes(&pool, &env).await, 0);
    let wait = resume_at(&pool, &env).await.unwrap() - before;
    assert!(
        (SignedDuration::from_secs(110)..=SignedDuration::from_secs(130)).contains(&wait),
        "{wait}"
    );
}

#[tokio::test]
async fn sandbox_lost_task_is_resumed_after_the_backoff_without_a_message() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    sqlx::query("UPDATE task_messages SET delivered_at = now() WHERE task_id = $1")
        .bind(env.task.id.as_uuid())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE tasks SET status = 'running' WHERE id = $1")
        .bind(env.task.id.as_uuid())
        .execute(&pool)
        .await
        .unwrap();
    let run_id = env.insert_run(env.task.id, 1, "running").await;
    let scheduler = Scheduler::new(env.ctx.clone());
    scheduler
        .handle_event(SandboxEvent::Gone {
            run_id,
            reason: "pod deleted".into(),
        })
        .await
        .unwrap();
    assert_eq!(task_status(&pool, &env).await, "queued");
    assert_eq!(auto_resumes(&pool, &env).await, 1);

    // Not due yet.
    tick(&scheduler, Timestamp::now()).await.unwrap();
    assert_eq!(list_runs(&pool).await.len(), 1);

    // Due: the resume time is 2 minutes after the loss.
    sqlx::query("UPDATE tasks SET resume_at = now() - interval '1 second' WHERE id = $1")
        .bind(env.task.id.as_uuid())
        .execute(&pool)
        .await
        .unwrap();
    tick(&scheduler, Timestamp::now()).await.unwrap();
    assert_eq!(list_runs(&pool).await.len(), 2);
    assert_eq!(task_status(&pool, &env).await, "running");
    assert_eq!(resume_at(&pool, &env).await, None);
    assert_eq!(auto_resumes(&pool, &env).await, 1);
    assert_eq!(undelivered_authors(&pool, &env).await, [resume_author()]);
}

/// A rate-limited task whose prompts were all delivered gets a system prompt with its resumed
/// run, so the agent has a turn to continue in instead of the run ending idle.
#[tokio::test]
async fn due_rate_limited_task_resumes_with_a_continuation_prompt() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    deliver_all_messages(&pool, &env).await;
    env.insert_run(env.task.id, 1, "succeeded").await;
    sqlx::query(
        "UPDATE tasks SET status = 'rate_limited', resume_at = now() - interval '1 second' WHERE id = $1",
    )
    .bind(env.task.id.as_uuid())
    .execute(&pool)
    .await
    .unwrap();

    tick(&Scheduler::new(env.ctx.clone()), Timestamp::now())
        .await
        .unwrap();

    assert_eq!(list_runs(&pool).await.len(), 2);
    assert_eq!(undelivered_authors(&pool, &env).await, [resume_author()]);
    let queued = df_db::list_undelivered_messages(&pool, env.task.id)
        .await
        .unwrap();
    let expected = df_proto::transcript::v1::ContentBlock::text(df_db::tasks::RESUME_PROMPT);
    assert_eq!(
        queued.iter().map(|row| &row.content).collect::<Vec<_>>(),
        [&vec![expected]]
    );
}

/// A resumed task (queued after a failure, or rate-limited) that still has an undelivered
/// message continues with it; no extra prompt.
#[tokio::test]
async fn due_task_with_an_undelivered_message_gets_no_continuation_prompt() {
    for status in ["queued", "rate_limited"] {
        let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
        let env = Env::new(pool.clone()).await;
        let before = undelivered_authors(&pool, &env).await;
        assert!(!before.is_empty());
        sqlx::query(
            "UPDATE tasks SET status = $2, resume_at = now() - interval '1 second' WHERE id = $1",
        )
        .bind(env.task.id.as_uuid())
        .bind(status)
        .execute(&pool)
        .await
        .unwrap();

        tick(&Scheduler::new(env.ctx.clone()), Timestamp::now())
            .await
            .unwrap();

        assert_eq!(list_runs(&pool).await.len(), 1, "{status}");
        assert_eq!(undelivered_authors(&pool, &env).await, before, "{status}");
    }
}

async fn deliver_all_messages(pool: &PgPool, env: &Env) {
    sqlx::query("UPDATE task_messages SET delivered_at = now() WHERE task_id = $1")
        .bind(env.task.id.as_uuid())
        .execute(pool)
        .await
        .unwrap();
}

fn resume_author() -> df_core::Principal {
    df_core::Principal::system(df_core::system_reason::RUN_RESUMED)
}

async fn undelivered_authors(pool: &PgPool, env: &Env) -> Vec<df_core::Principal> {
    df_db::tasks::list_undelivered_messages(pool, env.task.id)
        .await
        .unwrap()
        .into_iter()
        .map(|m| m.author)
        .collect()
}

async fn auto_resumes(pool: &PgPool, env: &Env) -> i32 {
    task_resume_state(pool, env.task.id).await.auto_resumes
}

async fn resume_at(pool: &PgPool, env: &Env) -> Option<Timestamp> {
    task_resume_state(pool, env.task.id).await.resume_at
}

/// A run 1 of the task that was created `age` ago and has no sandbox.
async fn stale_run(pool: &PgPool, env: &Env, state: &str, age: &str) -> RunId {
    let run_id = env.insert_run(env.task.id, 1, state).await;
    sqlx::query("UPDATE runs SET started_at = now() - $2::interval, pod_ip = NULL WHERE id = $1")
        .bind(run_id.as_uuid())
        .bind(age)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("UPDATE tasks SET status = 'running' WHERE id = $1")
        .bind(env.task.id.as_uuid())
        .execute(pool)
        .await
        .unwrap();
    run_id
}

fn provisions_of(env: &Env, run_id: RunId) -> usize {
    env.provider
        .calls()
        .into_iter()
        .filter(|c| matches!(c, SandboxCall::Provision(spec) if spec.run_id == run_id))
        .count()
}

#[tokio::test]
async fn interrupted_provisioning_is_retried_and_the_run_connects() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let scheduler = Scheduler::new(env.ctx.clone());
    // The replica stopped after creating the run, before the sandbox.
    let run_id = stale_run(&pool, &env, "pending", "2 minutes").await;
    tick(&scheduler, Timestamp::now()).await.unwrap();
    assert_eq!(provisions_of(&env, run_id), 1);
    assert_eq!(
        get_run(&pool, run_id).await.unwrap().unwrap().state,
        RunState::Provisioning
    );

    scheduler
        .handle_event(SandboxEvent::Started {
            run_id,
            pod_ip: "10.0.0.7".parse().unwrap(),
        })
        .await
        .unwrap();
    assert_eq!(
        get_run(&pool, run_id).await.unwrap().unwrap().state,
        RunState::Connecting
    );
}

#[tokio::test]
async fn a_stale_run_whose_sandbox_exists_is_not_provisioned_again() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let scheduler = Scheduler::new(env.ctx.clone());
    let run_id = stale_run(&pool, &env, "pending", "2 minutes").await;
    tick(&scheduler, Timestamp::now()).await.unwrap();
    assert_eq!(provisions_of(&env, run_id), 1);

    // The sandbox exists now but has not reported yet.
    tick(&scheduler, Timestamp::now()).await.unwrap();
    tick(&scheduler, Timestamp::now()).await.unwrap();
    assert_eq!(provisions_of(&env, run_id), 1);
}

#[tokio::test]
async fn a_transient_failure_on_a_retry_of_a_stale_run_leaves_the_run_alone() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let scheduler = Scheduler::new(env.ctx.clone());
    let run_id = stale_run(&pool, &env, "provisioning", "2 minutes").await;

    // The existence check fails, then the provisioning itself.
    env.provider
        .push_exists_result(Err(ProviderError::Backend("api unavailable".into())));
    tick(&scheduler, Timestamp::now()).await.unwrap();
    env.provider.push_exists_result(Ok(false));
    env.provider
        .push_provision_result(Err(ProviderError::Backend(
            "timeout trying to create".into(),
        )));
    tick(&scheduler, Timestamp::now()).await.unwrap();

    let run = get_run(&pool, run_id).await.unwrap().unwrap();
    assert_eq!((run.state, run.outcome), (RunState::Provisioning, None));
    assert_eq!(auto_resumes(&pool, &env).await, 0);
    assert_eq!(task_status(&pool, &env).await, "running");
}

/// A stale run whose retry the provider rejects with `error`; the sandbox stays absent.
async fn retry_rejected_with(env: &Env, error: ProviderError) -> RunRow {
    let run_id = stale_run(&env.ctx.pool, env, "provisioning", "2 minutes").await;
    env.provider.push_exists_result(Ok(false));
    env.provider.push_provision_result(Err(error));
    env.provider.push_exists_result(Ok(false));
    tick(&Scheduler::new(env.ctx.clone()), Timestamp::now())
        .await
        .unwrap();
    get_run(&env.ctx.pool, run_id).await.unwrap().unwrap()
}

#[tokio::test]
async fn capacity_rejection_on_a_retry_requeues_the_task_without_counting_a_resume() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;

    let run = retry_rejected_with(&env, ProviderError::Capacity("exceeded quota".into())).await;

    assert_eq!(
        (run.state, run.outcome, run.detail.as_str()),
        (
            RunState::Failed,
            Some(RunOutcome::ProvisioningFailed),
            "capacity"
        )
    );
    assert_eq!(task_status(&pool, &env).await, "queued");
    assert_eq!(auto_resumes(&pool, &env).await, 0);
}

#[tokio::test]
async fn invalid_spec_on_a_retry_ends_the_run_provisioning_failed() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;

    let run = retry_rejected_with(
        &env,
        ProviderError::InvalidSpec("no image is configured for harness `claude-code`".into()),
    )
    .await;

    assert_eq!(run.outcome, Some(RunOutcome::ProvisioningFailed));
    assert!(run.detail.contains("claude-code"), "{}", run.detail);
}

#[tokio::test]
async fn capacity_rejection_on_a_retry_keeps_a_run_whose_sandbox_appeared_meanwhile() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let scheduler = Scheduler::new(env.ctx.clone());
    let run_id = stale_run(&pool, &env, "provisioning", "2 minutes").await;
    // Another attempt created the pod, which uses up the quota of this one.
    env.provider.push_exists_result(Ok(false));
    env.provider
        .push_provision_result(Err(ProviderError::Capacity("exceeded quota".into())));
    env.provider.push_exists_result(Ok(true));

    tick(&scheduler, Timestamp::now()).await.unwrap();

    let run = get_run(&pool, run_id).await.unwrap().unwrap();
    assert_eq!((run.state, run.outcome), (RunState::Provisioning, None));
    assert_eq!(teardowns(&env), 0);
}

#[tokio::test]
async fn a_retry_still_in_flight_is_not_started_again() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let mut env = Env::new(pool.clone()).await;
    let (entered, release) = GatedProvider::install(&mut env, Gate::Provision);
    let scheduler = Scheduler::new(env.ctx.clone());
    let run_id = stale_run(&pool, &env, "provisioning", "2 minutes").await;
    let mut background = JoinSet::new();
    scheduler
        .reprovision_stale(&mut background, Timestamp::now())
        .await;
    entered.notified().await;

    // The next tick still finds the run without a sandbox.
    env.provider.push_exists_result(Ok(false));
    scheduler
        .reprovision_stale(&mut background, Timestamp::now())
        .await;
    assert_eq!(background.len(), 1);
    release.notify_one();
    while background.join_next().await.is_some() {}

    // Once the attempt finished, a later tick retries again (with the answer queued above).
    release.notify_one();
    scheduler
        .reprovision_stale(&mut background, Timestamp::now())
        .await;
    while background.join_next().await.is_some() {}
    assert_eq!(provisions_of(&env, run_id), 2);
}

#[tokio::test]
async fn young_unprovisioned_runs_are_left_alone() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run_id = stale_run(&pool, &env, "pending", "10 seconds").await;
    tick(&Scheduler::new(env.ctx.clone()), Timestamp::now())
        .await
        .unwrap();
    assert_eq!(provisions_of(&env, run_id), 0);
}

/// What the Kubernetes provider returns while a cluster target has never resolved (design D2).
fn unresolvable_target() -> ProviderError {
    ProviderError::Unavailable(
        "cluster target(s) temporarily unresolvable: nativelink/scheduler".into(),
    )
}

/// The provider created no sandbox on the previous attempt, so the next stale-run retry
/// provisions again (the fake counts a recorded `provision` call as an existing sandbox).
fn script_unavailable_retry(env: &Env) {
    env.provider.push_exists_result(Ok(false));
    env.provider
        .push_provision_result(Err(unresolvable_target()));
}

#[tokio::test]
async fn unresolvable_cluster_target_leaves_the_run_provisioning_and_logs_the_target() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    env.provider
        .push_provision_result(Err(unresolvable_target()));
    let (logs, _guard) = df_telemetry::testing::capture("warn");

    tick(&Scheduler::new(env.ctx.clone()), Timestamp::now())
        .await
        .unwrap();

    let run = only_run(&pool).await;
    assert_eq!((run.state, run.outcome), (RunState::Provisioning, None));
    assert_eq!(task_status(&pool, &env).await, "running");
    assert_eq!(auto_resumes(&pool, &env).await, 0);
    assert_eq!(teardowns(&env), 0);
    let captured = logs.text();
    assert!(captured.contains("WARN"), "{captured}");
    assert!(captured.contains("nativelink/scheduler"), "{captured}");
}

#[tokio::test]
async fn run_with_an_unresolvable_target_is_provisioned_once_the_target_resolves() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let scheduler = Scheduler::new(env.ctx.clone());
    env.provider
        .push_provision_result(Err(unresolvable_target()));
    let now = Timestamp::now();
    tick(&scheduler, now).await.unwrap();
    let run_id = only_run(&pool).await.id;

    // A later tick: the target resolves, the provider creates the sandbox.
    env.provider.push_exists_result(Ok(false));
    tick(&scheduler, now + SignedDuration::from_secs(61))
        .await
        .unwrap();
    assert_eq!(provisions_of(&env, run_id), 2);

    scheduler
        .handle_event(SandboxEvent::Started {
            run_id,
            pod_ip: "10.0.0.7".parse().unwrap(),
        })
        .await
        .unwrap();
    let run = get_run(&pool, run_id).await.unwrap().unwrap();
    assert_eq!((run.state, run.outcome), (RunState::Connecting, None));
}

#[tokio::test]
async fn run_whose_target_never_resolves_ends_with_connect_timeout() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let scheduler = Scheduler::new(env.ctx.clone());
    env.provider
        .push_provision_result(Err(unresolvable_target()));
    let now = Timestamp::now();
    tick(&scheduler, now).await.unwrap();
    let run_id = only_run(&pool).await.id;

    script_unavailable_retry(&env);
    tick(&scheduler, now + SignedDuration::from_secs(61))
        .await
        .unwrap();
    assert_eq!(provisions_of(&env, run_id), 2);
    assert_eq!(
        get_run(&pool, run_id).await.unwrap().unwrap().state,
        RunState::Provisioning
    );

    script_unavailable_retry(&env);
    tick(&scheduler, now + SignedDuration::from_secs(601))
        .await
        .unwrap();
    let run = get_run(&pool, run_id).await.unwrap().unwrap();
    assert_eq!(
        (run.state, run.outcome),
        (RunState::Failed, Some(RunOutcome::ConnectTimeout))
    );
    assert_eq!(task_status(&pool, &env).await, "queued");
}

#[tokio::test]
async fn started_event_moves_the_run_to_connecting_with_the_pod_ip() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let scheduler = Scheduler::new(env.ctx.clone());
    tick(&scheduler, Timestamp::now()).await.unwrap();
    let run = only_run(&pool).await;

    let event = SandboxEvent::Started {
        run_id: run.id,
        pod_ip: "10.0.0.7".parse().unwrap(),
    };
    scheduler.handle_event(event.clone()).await.unwrap();
    scheduler.handle_event(event).await.unwrap(); // idempotent

    let run = only_run(&pool).await;
    assert_eq!(run.state, RunState::Connecting);
    assert_eq!(run.pod_ip.as_deref(), Some("10.0.0.7"));
}

#[tokio::test]
async fn gone_event_fails_a_running_run_and_keeps_the_volume() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run_id = env.insert_run(env.task.id, 1, "running").await;
    let scheduler = Scheduler::new(env.ctx.clone());

    scheduler
        .handle_event(SandboxEvent::Gone {
            run_id,
            reason: "pod deleted".into(),
        })
        .await
        .unwrap();

    let run = get_run(&pool, run_id).await.unwrap().unwrap();
    assert_eq!(
        (run.state, run.outcome),
        (RunState::Failed, Some(RunOutcome::SandboxLost))
    );
    assert_eq!(task_status(&pool, &env).await, "queued");
    // Only the sandbox is deleted, never the task volume.
    assert!(
        env.provider
            .calls()
            .iter()
            .all(|c| !matches!(c, SandboxCall::EnsureTaskVolume(_)))
    );

    // A second event (e.g. from another replica) changes nothing.
    scheduler
        .handle_event(SandboxEvent::Gone {
            run_id,
            reason: "again".into(),
        })
        .await
        .unwrap();
    assert_eq!(teardowns(&env), 1);
}

#[tokio::test]
async fn a_sidecar_that_fails_to_start_ends_the_run_sandbox_lost_with_its_reason() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run_id = env.insert_run(env.task.id, 1, "provisioning").await;

    Scheduler::new(env.ctx.clone())
        .handle_event(SandboxEvent::Gone {
            run_id,
            reason: "sidecar postgres failed to start: start probe failed".into(),
        })
        .await
        .unwrap();

    let run = get_run(&pool, run_id).await.unwrap().unwrap();
    assert_eq!(run.outcome, Some(RunOutcome::SandboxLost));
    assert!(
        run.detail
            .contains("sidecar postgres failed to start: start probe failed"),
        "{}",
        run.detail
    );
}

#[tokio::test]
async fn sandbox_that_never_connects_fails_with_connect_timeout() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let scheduler = Scheduler::new(env.ctx.clone());
    let now = Timestamp::now();
    tick(&scheduler, now).await.unwrap();

    scheduler
        .enforce_timeouts(now + SignedDuration::from_secs(599))
        .await
        .unwrap();
    assert_eq!(only_run(&pool).await.state, RunState::Provisioning);

    scheduler
        .enforce_timeouts(now + SignedDuration::from_secs(601))
        .await
        .unwrap();
    let run = only_run(&pool).await;
    assert_eq!(
        (run.state, run.outcome),
        (RunState::Failed, Some(RunOutcome::ConnectTimeout))
    );
    assert_eq!(task_status(&pool, &env).await, "queued");
    assert!(
        env.provider
            .calls()
            .contains(&SandboxCall::Teardown(run.id))
    );
}

#[tokio::test]
async fn run_past_budget_and_both_graces_is_torn_down() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run_id = env.insert_run(env.task.id, 1, "running").await;
    let scheduler = Scheduler::new(env.ctx.clone());
    let started = get_run(&pool, run_id).await.unwrap().unwrap().started_at;

    // 2 h budget + 2 x 5 min grace
    scheduler
        .enforce_timeouts(started + SignedDuration::from_secs(7200 + 599))
        .await
        .unwrap();
    assert_eq!(
        get_run(&pool, run_id).await.unwrap().unwrap().state,
        RunState::Running
    );

    scheduler
        .enforce_timeouts(started + SignedDuration::from_secs(7200 + 601))
        .await
        .unwrap();
    let run = get_run(&pool, run_id).await.unwrap().unwrap();
    assert_eq!(
        (run.state, run.outcome),
        (RunState::Failed, Some(RunOutcome::Failed))
    );
}

#[test]
fn cancel_comes_after_budget_plus_one_grace() {
    let cfg = RunsConfig::default();
    let started = Timestamp::now();
    let deadline = cancel_deadline(started, &cfg).unwrap();
    assert_eq!(deadline - started, SignedDuration::from_secs(7500));
}

#[test]
fn huge_budgets_mean_no_deadline_instead_of_a_panic() {
    let cfg = RunsConfig {
        max_wall_clock_seconds: u64::MAX,
        connect_timeout_seconds: u64::MAX,
        cancel_grace_seconds: u64::MAX,
        ..RunsConfig::default()
    };
    assert_eq!(cancel_deadline(Timestamp::now(), &cfg), None);
}

#[tokio::test]
async fn a_run_that_connected_after_being_listed_is_not_ended() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let scheduler = Scheduler::new(env.ctx.clone());
    let now = Timestamp::now();
    tick(&scheduler, now).await.unwrap();
    let late = now + SignedDuration::from_secs(601);
    let run_id = only_run(&pool).await.id;
    let cfg = &env.ctx.config.runs;
    // The enforcement listed the run as overdue ...
    let listed = list_overdue_runs(&pool, late, cfg).await.unwrap();
    assert_eq!(
        listed.iter().map(|run| run.id).collect::<Vec<_>>(),
        [run_id]
    );
    // ... and the runtime connects before the decision.
    df_db::runs::mark_connected(&pool, run_id).await.unwrap();

    assert!(end_overdue(&env.ctx, run_id, late).await.unwrap().is_none());

    let run = only_run(&pool).await;
    assert_eq!(run.state, RunState::Preparing);
    assert_eq!(teardowns(&env), 0);
}

#[tokio::test]
async fn enforcing_timeouts_with_unbounded_budgets_does_not_panic() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let mut env = Env::new(pool.clone()).await;
    env.ctx.config = Arc::new(crate::OrchestratorConfig {
        runs: RunsConfig {
            max_wall_clock_seconds: u64::MAX,
            connect_timeout_seconds: u64::MAX,
            cancel_grace_seconds: u64::MAX,
            ..RunsConfig::default()
        },
        ..crate::OrchestratorConfig::default()
    });
    let run_id = env.insert_run(env.task.id, 1, "running").await;
    Scheduler::new(env.ctx.clone())
        .enforce_timeouts(Timestamp::now() + SignedDuration::from_hours(24 * 3650))
        .await
        .unwrap();
    let run = get_run(&pool, run_id).await.unwrap().unwrap();
    assert_eq!(run.state, RunState::Running);
}

#[tokio::test]
async fn wall_clock_budget_counts_from_the_runtime_connect() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run_id = env.insert_run(env.task.id, 1, "running").await;
    let started = get_run(&pool, run_id).await.unwrap().unwrap().started_at;
    // The sandbox needed an hour to come up.
    sqlx::query("UPDATE runs SET connected_at = $2 WHERE id = $1")
        .bind(run_id.as_uuid())
        .bind((started + SignedDuration::from_hours(1)).to_sqlx())
        .execute(&pool)
        .await
        .unwrap();
    let scheduler = Scheduler::new(env.ctx.clone());
    let state = || async { get_run(&pool, run_id).await.unwrap().unwrap().state };

    let before_stop = started + SignedDuration::from_secs(3600 + 7200 + 599);
    scheduler.enforce_timeouts(before_stop).await.unwrap();
    assert_eq!(state().await, RunState::Running);
    let after_stop = started + SignedDuration::from_secs(3600 + 7200 + 601);
    scheduler.enforce_timeouts(after_stop).await.unwrap();
    assert_eq!(state().await, RunState::Failed);
}

#[tokio::test]
async fn bookkeeping_failure_after_the_run_was_created_ends_it_as_provisioning_failed() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    // `load_run_context` reads the rewrite policy of `projects`; without it, provisioning cannot
    // start. (The run gate reads other columns of `projects`, the run row needs `personas`.)
    sqlx::query("ALTER TABLE projects RENAME COLUMN branch_rewrite_policy TO policy_gone")
        .execute(&pool)
        .await
        .unwrap();

    tick(&Scheduler::new(env.ctx.clone()), Timestamp::now())
        .await
        .unwrap();

    let run = only_run(&pool).await;
    assert_eq!(run.state, RunState::Failed);
    assert_eq!(run.outcome, Some(RunOutcome::ProvisioningFailed));
    assert_eq!(task_status(&pool, &env).await, "queued");
}

#[tokio::test]
async fn no_sandbox_is_created_for_a_run_that_ended_meanwhile() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run_id = env.insert_run(env.task.id, 1, "pending").await;
    let stale = get_run(&pool, run_id).await.unwrap().unwrap();
    // Another replica ended the run while this one was busy with the volume.
    sqlx::query("UPDATE runs SET state = 'failed' WHERE id = $1")
        .bind(run_id.as_uuid())
        .execute(&pool)
        .await
        .unwrap();

    Scheduler::new(env.ctx.clone())
        .provision(stale)
        .await
        .unwrap();

    assert!(
        env.provider
            .calls()
            .iter()
            .all(|c| !matches!(c, SandboxCall::Provision(_)))
    );
}

#[tokio::test]
async fn an_unreadable_run_does_not_stop_the_timeouts_of_the_others() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let broken = env.insert_run(env.task.id, 1, "running").await;
    let second = df_db::create_task(
        &pool,
        df_db::NewTask {
            project_id: env.project_id,
            persona_id: env.persona_id,
            title: Some("Second".into()),
            description: String::new(),
            issue_number: None,
            created_by: df_core::Principal::system("test"),
            parent_id: None,
            depends_on: Vec::new(),
        },
    )
    .await
    .unwrap()
    .0;
    let healthy = env.insert_run(second.id, 1, "running").await;
    sqlx::query("ALTER TABLE runs DROP CONSTRAINT runs_state_check")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE runs SET state = 'bogus' WHERE id = $1")
        .bind(broken.as_uuid())
        .execute(&pool)
        .await
        .unwrap();

    Scheduler::new(env.ctx.clone())
        .enforce_timeouts(Timestamp::now() + SignedDuration::from_hours(24))
        .await
        .unwrap();

    let run = get_run(&pool, healthy).await.unwrap().unwrap();
    assert_eq!(run.state, RunState::Failed);
}

#[tokio::test]
async fn run_loop_starts_runs_on_notification_and_applies_events() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let scheduler = Scheduler::new(env.ctx.clone());
    let handle = tokio::spawn(async move {
        scheduler
            .run(async {
                stop_rx.await.ok();
            })
            .await;
    });

    // The loop's first interval tick starts the run; wait for the provision call.
    let run_id = loop {
        if let Some(SandboxCall::Provision(spec)) = env
            .provider
            .calls()
            .into_iter()
            .find(|c| matches!(c, SandboxCall::Provision(_)))
        {
            break spec.run_id;
        }
        tokio::task::yield_now().await;
    };
    env.provider.emit_event(SandboxEvent::Started {
        run_id,
        pod_ip: "10.0.0.9".parse().unwrap(),
    });
    loop {
        let run = get_run(&pool, run_id).await.unwrap().unwrap();
        if run.state == RunState::Connecting {
            break;
        }
        tokio::task::yield_now().await;
    }

    // A task created later starts on its notification, not on the tick.
    let second = df_db::create_task(
        &pool,
        df_db::NewTask {
            project_id: env.project_id,
            persona_id: env.persona_id,
            title: Some("Second".into()),
            description: String::new(),
            issue_number: None,
            created_by: df_core::Principal::system("test"),
            parent_id: None,
            depends_on: Vec::new(),
        },
    )
    .await
    .unwrap()
    .0;
    loop {
        let provisioned = env
            .provider
            .calls()
            .into_iter()
            .filter(|c| matches!(c, SandboxCall::Provision(_)))
            .count();
        if provisioned == 2 {
            break;
        }
        tokio::task::yield_now().await;
    }
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT status FROM tasks WHERE id = $1")
            .bind(second.id.as_uuid())
            .fetch_one(&pool)
            .await
            .unwrap(),
        "running"
    );
    stop_tx.send(()).ok();
    handle.await.unwrap();
}

/// Run 1 of the running task in `state`, as a replica left it when it stopped.
async fn active_run(pool: &PgPool, env: &Env, state: &str) -> RunId {
    let run_id = env.insert_run(env.task.id, 1, state).await;
    sqlx::query("UPDATE tasks SET status = 'running' WHERE id = $1")
        .bind(env.task.id.as_uuid())
        .execute(pool)
        .await
        .unwrap();
    run_id
}

fn teardowns(env: &Env) -> usize {
    env.provider
        .calls()
        .iter()
        .filter(|c| matches!(c, SandboxCall::Teardown(_)))
        .count()
}

#[tokio::test]
async fn sandbox_deleted_while_no_replica_ran_ends_the_run_when_a_replica_starts() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    // The fake recorded no `provision` of the run: its sandbox does not exist.
    let run_id = active_run(&pool, &env, "running").await;
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let scheduler = Scheduler::new(env.ctx.clone());
    let handle = tokio::spawn(async move {
        scheduler
            .run(async {
                stop_rx.await.ok();
            })
            .await;
    });

    let ended = async {
        loop {
            let run = get_run(&pool, run_id).await.unwrap().unwrap();
            if run.state.is_terminal() {
                break run;
            }
            tokio::task::yield_now().await;
        }
    };
    let run = tokio::time::timeout(Duration::from_secs(30), ended)
        .await
        .expect("the startup sweep ends the run");
    assert_eq!(
        (run.state, run.outcome, run.detail.as_str()),
        (
            RunState::Failed,
            Some(RunOutcome::SandboxLost),
            "sandbox pod no longer present after a control plane restart"
        )
    );
    assert_eq!(task_status(&pool, &env).await, "queued");
    assert_eq!(auto_resumes(&pool, &env).await, 1);
    stop_tx.send(()).ok();
    handle.await.unwrap();
}

#[tokio::test]
async fn sandbox_still_there_after_a_restart_keeps_its_run() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run_id = active_run(&pool, &env, "running").await;
    env.provider.push_exists_result(Ok(true));

    Scheduler::new(env.ctx.clone())
        .sweep_lost_sandboxes(Duration::ZERO)
        .await;

    let run = get_run(&pool, run_id).await.unwrap().unwrap();
    assert_eq!((run.state, run.outcome), (RunState::Running, None));
    assert_eq!(teardowns(&env), 0);
}

#[tokio::test]
async fn startup_sweep_leaves_a_provisioning_run_alone() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    // No sandbox yet: provisioning may still be creating it.
    let run_id = active_run(&pool, &env, "provisioning").await;

    Scheduler::new(env.ctx.clone())
        .sweep_lost_sandboxes(Duration::ZERO)
        .await;

    let run = get_run(&pool, run_id).await.unwrap().unwrap();
    assert_eq!((run.state, run.outcome), (RunState::Provisioning, None));
    assert_eq!(teardowns(&env), 0);
}

#[tokio::test]
async fn sandbox_check_failing_on_every_attempt_at_startup_leaves_the_run_alone_and_logs_it() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run_id = active_run(&pool, &env, "connecting").await;
    for _ in 0..SWEEP_ATTEMPTS {
        env.provider
            .push_exists_result(Err(ProviderError::Backend("api unavailable".into())));
    }
    let (logs, _guard) = df_telemetry::testing::capture("warn");

    Scheduler::new(env.ctx.clone())
        .sweep_lost_sandboxes(Duration::ZERO)
        .await;

    let run = get_run(&pool, run_id).await.unwrap().unwrap();
    assert_eq!((run.state, run.outcome), (RunState::Connecting, None));
    let captured = logs.text();
    assert!(captured.contains("api unavailable"), "{captured}");
    assert!(captured.contains(&run_id.to_string()), "{captured}");
    assert!(captured.contains("gave up"), "{captured}");
}

#[tokio::test]
async fn failed_sandbox_check_at_startup_is_retried() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run_id = active_run(&pool, &env, "running").await;
    // The second attempt finds the sandbox gone.
    env.provider
        .push_exists_result(Err(ProviderError::Backend("api unavailable".into())));

    Scheduler::new(env.ctx.clone())
        .sweep_lost_sandboxes(Duration::ZERO)
        .await;

    let run = get_run(&pool, run_id).await.unwrap().unwrap();
    assert_eq!(
        (run.state, run.outcome),
        (RunState::Failed, Some(RunOutcome::SandboxLost))
    );
}

#[tokio::test]
async fn startup_sweep_checks_the_runs_concurrently() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let mut env = Env::new(pool.clone()).await;
    let (entered, release) = GatedProvider::install(&mut env, Gate::SandboxExists);
    active_run(&pool, &env, "running").await;
    let df2 = env.second_task().await;
    env.insert_run(df2, 1, "running").await;
    let scheduler = Scheduler::new(env.ctx.clone());
    let sweep = tokio::spawn(async move { scheduler.sweep_lost_sandboxes(Duration::ZERO).await });

    // Both checks are in flight while the first one still waits for the API.
    entered.notified().await;
    tokio::time::timeout(Duration::from_secs(5), entered.notified())
        .await
        .expect("the second check starts before the first one finished");
    release.notify_waiters();
    sweep.await.unwrap();
}

#[tokio::test]
async fn stopping_a_run_that_is_provisioning_tears_it_down_and_keeps_the_volume() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let scheduler = Scheduler::new(env.ctx.clone());
    tick(&scheduler, Timestamp::now()).await.unwrap();
    let run = only_run(&pool).await;
    assert_eq!(run.state, RunState::Provisioning);

    df_db::stop_run(&pool, env.task.id, env.human())
        .await
        .unwrap();
    scheduler.enforce_timeouts(Timestamp::now()).await.unwrap();

    let run = only_run(&pool).await;
    assert_eq!(
        (run.state, run.outcome),
        (RunState::Cancelled, Some(RunOutcome::Cancelled))
    );
    assert_eq!(task_status(&pool, &env).await, "waiting");
    let calls = env.provider.calls();
    assert!(calls.contains(&SandboxCall::Teardown(run.id)));
    assert_eq!(
        calls
            .iter()
            .filter(|c| matches!(c, SandboxCall::EnsureTaskVolume(_)))
            .count(),
        1,
        "the volume is only ensured, never deleted"
    );
}

#[tokio::test]
async fn runtime_that_does_not_report_within_the_stop_timeout_is_torn_down() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run_id = env.insert_run(env.task.id, 1, "running").await;
    let scheduler = Scheduler::new(env.ctx.clone());
    df_db::stop_run(&pool, env.task.id, env.human())
        .await
        .unwrap();
    let stopped = Timestamp::now();

    scheduler
        .enforce_timeouts(stopped + SignedDuration::from_secs(110))
        .await
        .unwrap();
    assert_eq!(
        get_run(&pool, run_id).await.unwrap().unwrap().state,
        RunState::Finalizing
    );

    scheduler
        .enforce_timeouts(stopped + SignedDuration::from_secs(130))
        .await
        .unwrap();
    let run = get_run(&pool, run_id).await.unwrap().unwrap();
    assert_eq!(
        (run.state, run.outcome, run.detail.as_str()),
        (
            RunState::Cancelled,
            Some(RunOutcome::Cancelled),
            "stop-timeout"
        )
    );
    assert!(
        env.provider
            .calls()
            .contains(&SandboxCall::Teardown(run_id))
    );
}

#[tokio::test]
async fn a_stop_while_the_sandbox_is_created_tears_it_down_afterwards() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let mut env = Env::new(pool.clone()).await;
    let (entered, release) = GatedProvider::install(&mut env, Gate::Provision);
    let scheduler = Scheduler::new(env.ctx.clone());
    let run_id = env.insert_run(env.task.id, 1, "pending").await;
    let run = get_run(&pool, run_id).await.unwrap().unwrap();
    let provisioning = tokio::spawn({
        let scheduler = scheduler.clone();
        async move { scheduler.provision(run).await }
    });
    entered.notified().await;

    // The stop ends the run while `provision` is still creating the sandbox.
    df_db::stop_run(&pool, env.task.id, env.human())
        .await
        .unwrap();
    scheduler.enforce_timeouts(Timestamp::now()).await.unwrap();
    release.notify_one();
    provisioning.await.unwrap().unwrap();

    let run = only_run(&pool).await;
    assert_eq!(run.state, RunState::Cancelled);
    let teardowns = env
        .provider
        .calls()
        .into_iter()
        .filter(|c| *c == SandboxCall::Teardown(run_id))
        .count();
    assert_eq!(teardowns, 2, "once by the stop, once after the creation");
}

#[tokio::test]
async fn a_task_that_becomes_due_starts_within_the_configured_tick() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let mut ctx = env.ctx.clone();
    ctx.config = Arc::new(crate::OrchestratorConfig {
        scheduling: df_core::config::SchedulingConfig {
            tick_millis: 50,
            ..df_core::config::SchedulingConfig::default()
        },
        ..(*ctx.config).clone()
    });
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let scheduler = Scheduler::new(ctx);
    // Nothing notifies when the resume time passes: only a tick finds the task. Set right before
    // the start, so the first tick (immediate) runs while the task is not due yet and a later tick
    // of the configured interval has to start it.
    sqlx::query("UPDATE tasks SET resume_at = now() + interval '300 milliseconds' WHERE id = $1")
        .bind(env.task.id.as_uuid())
        .execute(&pool)
        .await
        .unwrap();
    let running = tokio::spawn(async move {
        scheduler
            .run(async {
                stopped.await.ok(); // a dropped sender stops it as well
            })
            .await;
    });

    // The default tick of 5 s would not get there in time.
    let started = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if !list_runs(&pool).await.is_empty() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await;
    stop.send(()).ok(); // the scheduler is gone if it panicked; the join below reports that
    running.await.unwrap();

    assert!(started.is_ok(), "no run started within 3 s");
}
