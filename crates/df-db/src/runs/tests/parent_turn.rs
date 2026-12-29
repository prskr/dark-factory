//! A subtask on its parent's branch waits for the parent's turn (`run-orchestration`, "Subtasks
//! on the parent's branch wait for the parent's turn"; design D9), container-backed.

use df_core::{Principal, RunState};

use super::*;
use crate::tasks::tests::text;
use crate::{TaskPlacement, create_task_on, queue_message};

/// A subtask of `env.task` whose base task is `env.task`, created with the real `create_task_on`,
/// so its assignment prompt has its real author `task.assigned`. It is `queued` with only that
/// prompt undelivered.
async fn subtask_on_parent(env: &Env) -> TaskRow {
    let mut input = new_task_input(env.project_id, env.persona_id, "Review the work");
    input.parent_id = Some(env.task.id);
    let (task, _) = create_task_on(
        &env.pool,
        input,
        TaskPlacement {
            base_task: Some(env.task.key.clone()),
            ..TaskPlacement::default()
        },
    )
    .await
    .unwrap();
    task
}

/// The parent works: its assignment is delivered, its status is `running` (so it is not itself
/// due) and it has a run in `state`.
async fn parent_at_work(env: &Env, state: &str) -> RunId {
    deliver_all(&env.pool, env.task.id).await;
    sqlx::query("UPDATE tasks SET status = 'running' WHERE id = $1")
        .bind(env.task.id.as_uuid())
        .execute(&env.pool)
        .await
        .unwrap();
    env.insert_run(env.task.id, 1, state).await
}

/// Runs the scheduler and returns the runs it started.
async fn started_runs(pool: &PgPool) -> Vec<RunRow> {
    start_queued_runs(pool, 10, 100, 100, &ImageSources::default())
        .await
        .unwrap()
}

/// Runs the scheduler and returns whether a run started for `task`.
async fn starts(pool: &PgPool, task: &TaskRow) -> bool {
    started_runs(pool)
        .await
        .iter()
        .any(|run| run.task_id == task.id)
}

/// The parent's run state, set directly.
async fn set_parent_run_state(pool: &PgPool, run: RunId, state: &str) {
    sqlx::query("UPDATE runs SET state = $2 WHERE id = $1")
        .bind(run.as_uuid())
        .bind(state)
        .execute(pool)
        .await
        .unwrap();
}

// One test over every run state of the parent, so a new state needs a decision (design D9).
#[tokio::test]
async fn the_run_state_of_the_parent_decides_whether_the_subtask_waits() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let parent_run = parent_at_work(&env, "pending").await;
    let subtask = subtask_on_parent(&env).await;

    for state in RunState::ALL {
        set_parent_run_state(&pool, parent_run, state.as_str()).await;
        // Reset the subtask: no run, `queued`, only its assignment undelivered.
        sqlx::query("DELETE FROM runs WHERE task_id = $1")
            .bind(subtask.id.as_uuid())
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("UPDATE tasks SET status = 'queued' WHERE id = $1")
            .bind(subtask.id.as_uuid())
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "UPDATE task_messages SET delivered_at = NULL, forwarded_at = NULL WHERE task_id = $1",
        )
        .bind(subtask.id.as_uuid())
        .execute(&pool)
        .await
        .unwrap();

        // A turn is open or about to start in these states; `awaiting_input` and `awaiting_job`
        // without an undelivered message of the parent and the final states let the subtask start.
        let holds = match state {
            RunState::Pending
            | RunState::Provisioning
            | RunState::Connecting
            | RunState::Preparing
            | RunState::Running
            | RunState::Finalizing => true,
            RunState::AwaitingInput
            | RunState::AwaitingJob
            | RunState::Succeeded
            | RunState::Failed
            | RunState::Cancelled => false,
        };
        assert_eq!(starts(&pool, &subtask).await, !holds, "{state}");
    }
}

// Scenario "Review of the agent's own work": the subtask is `queued` until the turn of its
// parent has ended.
#[tokio::test]
async fn a_subtask_on_the_parents_branch_waits_for_the_turn_of_its_parent() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let parent_run = parent_at_work(&env, "running").await;
    let subtask = subtask_on_parent(&env).await;

    assert!(!starts(&pool, &subtask).await);
    assert_eq!(status_of(&pool, subtask.id).await, "queued");

    // The turn ends: the run of the parent is `awaiting_input` without an undelivered message.
    set_parent_run_state(&pool, parent_run, "awaiting_input").await;
    assert!(starts(&pool, &subtask).await);
}

// Scenario "Second round without an open run": a completed subtask that the parent's agent
// messages while the parent works starts a new run only after the turn has ended.
#[tokio::test]
async fn a_second_round_without_an_open_run_waits_for_the_turn_of_its_parent() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let parent_run = parent_at_work(&env, "running").await;
    let subtask = subtask_on_parent(&env).await;
    deliver_all(&pool, subtask.id).await;
    sqlx::query("UPDATE tasks SET status = 'completed' WHERE id = $1")
        .bind(subtask.id.as_uuid())
        .execute(&pool)
        .await
        .unwrap();

    // The parent's agent sends "please look again" while it goes on working in the same turn.
    let author = Principal::agent(env.persona_id, "Linus", Some(parent_run), env.task.id);
    queue_message(&pool, subtask.id, author, text("please look again"))
        .await
        .unwrap();
    assert_eq!(status_of(&pool, subtask.id).await, "queued");
    assert!(!starts(&pool, &subtask).await);

    // The turn of the parent ends: the new run starts.
    set_parent_run_state(&pool, parent_run, "awaiting_input").await;
    assert!(starts(&pool, &subtask).await);
}

// Scenario "Parent gets its next turn at once": an undelivered message of the parent while its
// run is `awaiting_input` holds the subtask back until the next turn of the parent has ended.
#[tokio::test]
async fn an_undelivered_message_of_the_parent_holds_the_subtask_back() {
    for state in ["awaiting_input", "awaiting_job"] {
        let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
        let env = Env::new(pool.clone()).await;
        parent_at_work(&env, state).await;
        let subtask = subtask_on_parent(&env).await;

        // A message is queued between the turns of the parent: its next turn is about to start.
        queue_message(
            &pool,
            env.task.id,
            Principal::system("push.rejected"),
            text("the push was rejected"),
        )
        .await
        .unwrap();
        assert!(!starts(&pool, &subtask).await, "{state}");
        assert_eq!(status_of(&pool, subtask.id).await, "queued", "{state}");

        // The next turn of the parent ran and delivered its message: the subtask starts.
        deliver_all(&pool, env.task.id).await;
        assert!(starts(&pool, &subtask).await, "{state}");
    }
}

// Scenarios "Push fails without a new turn" and "Parent waits for a job": the run of the parent
// is between turns without an undelivered message and the subtask starts on the commits that are
// on the forge.
#[tokio::test]
async fn a_parent_between_turns_without_a_message_lets_the_subtask_start() {
    for state in ["awaiting_input", "awaiting_job"] {
        let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
        let env = Env::new(pool.clone()).await;
        parent_at_work(&env, state).await;
        let subtask = subtask_on_parent(&env).await;

        assert!(starts(&pool, &subtask).await, "{state}");
    }
}

// Scenario "Parent's run ends": the subtask stays `queued` while the run of its parent is
// `finalizing` and starts after it has ended.
#[tokio::test]
async fn the_subtask_waits_while_the_run_of_its_parent_is_finalizing() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let parent_run = parent_at_work(&env, "finalizing").await;
    let subtask = subtask_on_parent(&env).await;

    assert!(!starts(&pool, &subtask).await);
    assert_eq!(status_of(&pool, subtask.id).await, "queued");

    set_parent_run_state(&pool, parent_run, "succeeded").await;
    assert!(starts(&pool, &subtask).await);
}

// Scenario "Board member's message": a board member's message to a subtask that waits for its
// first start starts a run at once, with the assignment and the message.
#[tokio::test]
async fn a_board_members_message_starts_the_subtask_at_once() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    parent_at_work(&env, "running").await;
    let subtask = subtask_on_parent(&env).await;

    queue_message(&pool, subtask.id, env.human(), text("look at this"))
        .await
        .unwrap();

    assert!(starts(&pool, &subtask).await);
    let undelivered: i64 =
        sqlx::query_scalar("SELECT count(*) FROM task_messages WHERE task_id = $1 AND undelivered")
            .bind(subtask.id.as_uuid())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(undelivered, 2, "the assignment and the message");
}

// Scenario "Another base task": a task whose base task is not its parent starts without waiting
// for the turn of its parent; the same holds for a subtask without a base task.
#[tokio::test]
async fn a_subtask_with_another_base_task_or_none_does_not_wait() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    parent_at_work(&env, "running").await;
    let other_base = new_task(&env.pool, env.project_id, env.persona_id, "Other base").await;

    let mut input = new_task_input(env.project_id, env.persona_id, "On another base");
    input.parent_id = Some(env.task.id);
    let (based, _) = create_task_on(
        &env.pool,
        input,
        TaskPlacement {
            base_task: Some(other_base.key.clone()),
            ..TaskPlacement::default()
        },
    )
    .await
    .unwrap();
    let mut input = new_task_input(env.project_id, env.persona_id, "Without a base task");
    input.parent_id = Some(env.task.id);
    let (plain, _) = create_task(&env.pool, input).await.unwrap();

    let started = started_runs(&pool).await;
    assert!(
        started.iter().any(|run| run.task_id == based.id),
        "{started:?}"
    );
    assert!(
        started.iter().any(|run| run.task_id == plain.id),
        "{started:?}"
    );
}

// A task that resumes without an undelivered message does not wait for the parent's turn
// (`run-orchestration`, "Who does not wait").
#[tokio::test]
async fn a_resume_without_an_undelivered_message_does_not_wait() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    parent_at_work(&env, "running").await;
    let subtask = subtask_on_parent(&env).await;
    deliver_all(&pool, subtask.id).await;
    sqlx::query(
        "UPDATE tasks SET status = 'rate_limited', resume_at = now() - interval '1 minute' WHERE id = $1",
    )
    .bind(subtask.id.as_uuid())
    .execute(&pool)
    .await
    .unwrap();

    assert!(starts(&pool, &subtask).await);
}
