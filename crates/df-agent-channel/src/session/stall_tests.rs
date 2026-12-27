//! Tests of the `df.agent.stalls` counter (design D6 of the change
//! `wake-parent-on-stopped-subtask`): the transition reports a stall, `set_idle_tx` returns it
//! and the session records it after the transaction committed, with the project, the persona and
//! the model of the run's persona. The scenario names refer to the telemetry spec of the change.
//! Container-backed.

use df_core::{Principal, RunId, TaskId, system_reason};
use df_db::TaskRow;
use df_telemetry::testing::Probe;

use super::tests::{hello, metrics_env, msg, phase, run_session, session_for};
use super::*;
use crate::testing::Env;

/// A run of `task` in `running`, the task `running`, all its messages delivered.
async fn running_run_of(env: &Env, task: &TaskRow) -> RunId {
    let run = env.insert_run(task.id, 1, "running").await;
    env.bind_pod(run);
    sqlx::query("UPDATE tasks SET status = 'running' WHERE id = $1")
        .bind(task.id.as_uuid())
        .execute(&env.ctx.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE task_messages SET delivered_at = now() WHERE task_id = $1")
        .bind(task.id.as_uuid())
        .execute(&env.ctx.pool)
        .await
        .unwrap();
    run
}

/// The `df.agent.stalls` total with the labels of the seeded project, persona and model.
fn stalls(probe: &Probe) -> f64 {
    probe.total(
        "df.agent.stalls",
        &[
            ("project", "DF"),
            ("persona", "linus"),
            ("model", "claude-sonnet-5-5"),
        ],
    )
}

/// The `task.child_stalled` messages waiting on `task`.
async fn stall_messages(env: &Env, task: TaskId) -> usize {
    df_db::list_undelivered_messages(&env.ctx.pool, task)
        .await
        .unwrap()
        .iter()
        .filter(|m| m.author == Principal::system(system_reason::CHILD_STALLED))
        .count()
}

// Scenario "Stall counted".
#[tokio::test]
async fn a_stall_counts_df_agent_stalls_with_project_persona_and_model() {
    let (env, probe) = metrics_env().await;
    let child = env.subtask_of(&env.task).await;
    let run = running_run_of(&env, &child).await;

    run_session(
        &env,
        run,
        vec![hello(), msg(1, phase(RunPhase::AwaitingInput))],
    )
    .await
    .unwrap();

    assert_eq!(stalls(&probe), 1.0);
    assert_eq!(
        stall_messages(&env, env.task.id).await,
        1,
        "the parent is told of the stall"
    );
}

// Scenario "Stall that the parent is not told of" (telemetry): the counter increases although
// no message is queued on the parent — the third stall in a row, or a parent that is Done. The
// message rule itself is covered in df-core (`third_stall_tells_the_parent_only_twice`,
// `a_final_or_archived_parent_is_not_told`).
#[tokio::test]
async fn a_stall_counts_even_when_the_parent_is_not_told() {
    for (case, setup) in [
        (
            "third stall in a row",
            "UPDATE tasks SET stalls_in_a_row = 2 WHERE id = $1",
        ),
        (
            "parent Done",
            "UPDATE tasks SET status = 'completed' \
             WHERE id = (SELECT parent_id FROM tasks WHERE id = $1)",
        ),
    ] {
        let (env, probe) = metrics_env().await;
        let child = env.subtask_of(&env.task).await;
        sqlx::query(setup)
            .bind(child.id.as_uuid())
            .execute(&env.ctx.pool)
            .await
            .unwrap();
        let run = running_run_of(&env, &child).await;

        run_session(
            &env,
            run,
            vec![hello(), msg(1, phase(RunPhase::AwaitingInput))],
        )
        .await
        .unwrap();

        assert_eq!(stalls(&probe), 1.0, "{case}: every stall counts");
        assert_eq!(
            stall_messages(&env, env.task.id).await,
            0,
            "{case}: no message is queued on the parent"
        );
    }
}

// Scenario "Turn end without a stall": the turn ends while a blocking question is pending. A
// sibling child that stalls proves the counter works.
#[tokio::test]
async fn a_turn_end_with_a_pending_question_counts_no_stall() {
    let (env, probe) = metrics_env().await;
    let stalling = env.subtask_of(&env.task).await;
    let asked = env.subtask_of(&env.task).await;
    let run = running_run_of(&env, &stalling).await;
    run_session(
        &env,
        run,
        vec![hello(), msg(1, phase(RunPhase::AwaitingInput))],
    )
    .await
    .unwrap();
    assert_eq!(stalls(&probe), 1.0, " the sibling's stall counts");

    let agent = Principal::agent(env.persona_id, "Linus", None, asked.id);
    df_db::requests::raise_question(
        &env.ctx.pool,
        df_db::requests::Raise {
            task_id: asked.id,
            run_id: None,
            actor: &agent,
            blocking: true,
        },
        df_core::QuestionSpec::text_question("Should I continue?"),
        df_db::requests::Addressee::Human,
    )
    .await
    .unwrap();
    let run = running_run_of(&env, &asked).await;
    run_session(
        &env,
        run,
        vec![hello(), msg(1, phase(RunPhase::AwaitingInput))],
    )
    .await
    .unwrap();

    assert_eq!(stalls(&probe), 1.0, "the pending question blocks the stall");
}

// A replayed phase message does not count again: the batch is already persisted.
#[tokio::test]
async fn a_replayed_phase_message_counts_no_stall_again() {
    let (env, probe) = metrics_env().await;
    let child = env.subtask_of(&env.task).await;
    let run = running_run_of(&env, &child).await;
    let (mut session, _rx) = session_for(&env, run).await;
    let batch = vec![msg(1, phase(RunPhase::AwaitingInput))];

    session.handle_batch(batch.clone()).await.unwrap();
    // A reconnect replays the batch.
    session.handle_batch(batch).await.unwrap();

    assert_eq!(stalls(&probe), 1.0);
}
