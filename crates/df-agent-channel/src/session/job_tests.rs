//! Jobs of a run on the control plane (change `run-job-tool`, design D3 and D4):
//! the `awaiting_job` phase and the `JobEnded` report, container-backed.

use df_core::RunId;
use df_proto::agent::v1::{JobEnd, JobEnded};
use df_proto::transcript::v1 as wire;

use super::tests::{
    hello, msg, phase, run_of_running_task, run_session, sent_prompt_ids, session_for,
    state_and_status, turn_ended, turn_started,
};
use super::*;
use crate::testing::Env;

fn job_ended() -> agent_message::Body {
    agent_message::Body::JobEnded(JobEnded {
        job_id: "job-1".into(),
        command: "cargo test".into(),
        end: JobEnd::Exited.into(),
        exit_code: Some(0),
        log_path: "/tmp/df-jobs/job-1/output.log".into(),
        ..JobEnded::default()
    })
}

/// The reasons of the system principals that authored the prompts sent so far.
fn sent_reasons(rx: &mut mpsc::Receiver<Result<ControlMessage, Status>>) -> Vec<String> {
    let mut reasons = Vec::new();
    while let Ok(Ok(message)) = rx.try_recv() {
        if let Some(control_message::Body::Prompts(batch)) = message.body {
            reasons.extend(batch.prompts.into_iter().filter_map(
                |prompt| match prompt.author?.kind? {
                    wire::principal::Kind::System(system) => Some(system.reason),
                    _ => None,
                },
            ));
        }
    }
    reasons
}

/// Lets the session react to the message the batch before queued.
async fn notify_message_queued(env: &Env, session: &mut Session) {
    let note = Notification::TaskMessageQueued {
        task_id: env.task.id,
    };
    assert!(session.handle_notification(Ok(note)).await.unwrap());
}

async fn job_messages(env: &Env) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM task_messages
         WHERE task_id = $1 AND author->>'reason' = 'job.ended'",
    )
    .bind(env.task.id.as_uuid())
    .fetch_one(&env.ctx.pool)
    .await
    .unwrap()
}

async fn new_env() -> Env {
    Env::new(df_test_postgres::migrated_pool(&df_db::MIGRATOR).await).await
}

async fn waiting_for_a_job() -> (Env, RunId) {
    let env = new_env().await;
    let run_id = run_of_running_task(&env, "awaiting_job").await;
    (env, run_id)
}

#[tokio::test]
async fn awaiting_a_job_makes_the_run_awaiting_job_and_keeps_the_task_running() {
    let env = new_env().await;
    let run_id = run_of_running_task(&env, "running").await;

    run_session(
        &env,
        run_id,
        vec![hello(), msg(1, phase(RunPhase::AwaitingJob))],
    )
    .await
    .unwrap();

    assert_eq!(
        state_and_status(&env, run_id).await,
        (RunState::AwaitingJob, "running".to_string())
    );
}

#[tokio::test]
async fn the_job_message_wakes_the_run_that_waits_for_it() {
    let (env, run_id) = waiting_for_a_job().await;
    let (mut session, mut rx) = session_for(&env, run_id).await;

    assert!(
        session
            .handle_batch(vec![msg(1, job_ended())])
            .await
            .unwrap()
    );
    notify_message_queued(&env, &mut session).await;
    assert_eq!(sent_reasons(&mut rx), ["job.ended"]);

    let turn = vec![msg(2, phase(RunPhase::Running)), msg(3, turn_started())];
    assert!(session.handle_batch(turn).await.unwrap());
    assert_eq!(
        state_and_status(&env, run_id).await,
        (RunState::Running, "running".to_string())
    );
}

// Scenario "Follow-up while a job runs" of `run-orchestration`; that the job keeps running is the
// runtime's side (`factory-agent`, `runner_idle`).
#[tokio::test]
async fn a_message_to_a_run_waiting_for_a_job_is_sent_as_a_prompt_and_no_run_is_provisioned() {
    let (env, run_id) = waiting_for_a_job().await;
    let (mut session, mut rx) = session_for(&env, run_id).await;
    let prompt = df_db::queue_message(
        &env.ctx.pool,
        env.task.id,
        df_core::Principal::human(df_core::UserId::new(), "Ada"),
        vec![wire::ContentBlock::text("how far is it?")],
    )
    .await
    .unwrap();

    notify_message_queued(&env, &mut session).await;

    assert_eq!(sent_prompt_ids(&mut rx), [prompt.id.to_string()]);
    let started = df_db::runs::start_queued_runs(
        &env.ctx.pool,
        10,
        100,
        100,
        &df_core::ImageSources::default(),
    )
    .await
    .unwrap();
    assert!(started.is_empty(), "{started:?}");
    let turn = vec![msg(1, phase(RunPhase::Running)), msg(2, turn_started())];
    assert!(session.handle_batch(turn).await.unwrap());
    assert_eq!(
        state_and_status(&env, run_id).await,
        (RunState::Running, "running".to_string())
    );
}

#[tokio::test]
async fn the_message_of_a_job_that_ended_during_a_turn_is_held_back_until_the_turn_ends() {
    let env = new_env().await;
    let run_id = run_of_running_task(&env, "running").await;
    let (mut session, mut rx) = session_for(&env, run_id).await;

    let during = vec![msg(1, turn_started()), msg(2, job_ended())];
    assert!(session.handle_batch(during).await.unwrap());
    notify_message_queued(&env, &mut session).await;
    assert!(sent_reasons(&mut rx).is_empty());

    // The runtime reports the job wait, not `AwaitingInput`, after this turn.
    let after = vec![msg(3, turn_ended()), msg(4, phase(RunPhase::AwaitingJob))];
    assert!(session.handle_batch(after).await.unwrap());
    assert_eq!(sent_reasons(&mut rx), ["job.ended"]);
    assert_eq!(
        state_and_status(&env, run_id).await,
        (RunState::AwaitingJob, "running".to_string())
    );
}

#[tokio::test]
async fn a_job_end_replayed_after_a_reconnect_queues_its_message_once() {
    let (env, run_id) = waiting_for_a_job().await;

    for _ in 0..2 {
        run_session(&env, run_id, vec![hello(), msg(1, job_ended())])
            .await
            .unwrap();
        // Delivered: a second message would not be refused as a repetition.
        sqlx::query("UPDATE task_messages SET delivered_at = now() WHERE task_id = $1")
            .bind(env.task.id.as_uuid())
            .execute(&env.ctx.pool)
            .await
            .unwrap();
    }

    assert_eq!(job_messages(&env).await, 1);
}

#[tokio::test]
async fn a_job_end_of_a_run_that_ended_meanwhile_is_stored_as_a_notice_and_acked() {
    let (env, run_id) = waiting_for_a_job().await;
    let (mut session, mut rx) = session_for(&env, run_id).await;
    sqlx::query("UPDATE runs SET state = 'failed' WHERE id = $1")
        .bind(run_id.as_uuid())
        .execute(&env.ctx.pool)
        .await
        .unwrap();

    assert!(
        session
            .handle_batch(vec![msg(1, job_ended())])
            .await
            .unwrap()
    );

    assert_eq!(rx.try_recv().unwrap().unwrap().ack, 1);
    assert_eq!(job_messages(&env).await, 0);
    let notices: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM transcript_items
         WHERE run_id = $1 AND kind = 'notice' AND source_key = 'job.ended:job-1'",
    )
    .bind(run_id.as_uuid())
    .fetch_one(&env.ctx.pool)
    .await
    .unwrap();
    assert_eq!(notices, 1);
}
