//! A subtask on its parent's branch: the messages of the parent's agent wait for the parent's
//! turn in an open run (`run-orchestration`, "Messages of the parent's agent wait in an open
//! run"; design D9), container-backed.

use df_core::{Principal, PromptId, RunId, TaskId};
use df_db::{TaskMessageRow, TaskRow};

use super::tests::session_for;
use super::*;
use crate::testing::Env;

/// A read-only subtask of the seeded task `DF-1` whose base task is `DF-1` too, with its
/// assignment prompt delivered.
async fn subtask(env: &Env) -> TaskRow {
    let task = env.read_only_subtask(&env.task, &env.task).await;
    deliver_all(env, task.id).await;
    task
}

async fn deliver_all(env: &Env, task: TaskId) {
    sqlx::query("UPDATE task_messages SET delivered_at = now() WHERE task_id = $1")
        .bind(task.as_uuid())
        .execute(&env.ctx.pool)
        .await
        .unwrap();
}

/// The parent works: its assignment is delivered and it has a run in `state`.
async fn parent_at_work(env: &Env, state: &str) -> RunId {
    deliver_all(env, env.task.id).await;
    env.insert_run(env.task.id, 1, state).await
}

/// A message of the parent's agent on the subtask; returns the queued prompt.
async fn agent_message(
    env: &Env,
    subtask: &TaskRow,
    parent_run: RunId,
    text: &str,
) -> TaskMessageRow {
    let author = Principal::agent(env.persona_id, "Linus", Some(parent_run), env.task.id);
    df_db::queue_message(
        &env.ctx.pool,
        subtask.id,
        author,
        vec![df_db::text_block(text.into(), false)],
    )
    .await
    .unwrap()
}

/// Sets the state of a run directly.
async fn set_run_state(env: &Env, run: RunId, state: &str) {
    sqlx::query("UPDATE runs SET state = $2 WHERE id = $1")
        .bind(run.as_uuid())
        .bind(state)
        .execute(&env.ctx.pool)
        .await
        .unwrap();
}

/// The state of a run as stored.
async fn run_state_of(env: &Env, run: RunId) -> RunState {
    get_run(&env.ctx.pool, run).await.unwrap().unwrap().state
}

/// Whether the prompt is still undelivered and not forwarded (held back).
async fn still_held_back(env: &Env, prompt: PromptId) -> bool {
    let row: (bool, bool) =
        sqlx::query_as("SELECT undelivered, forwarded_at IS NULL FROM task_messages WHERE id = $1")
            .bind(prompt.as_uuid())
            .fetch_one(&env.ctx.pool)
            .await
            .unwrap();
    row.0 && row.1
}

/// The prompt ids of the `Prompts` control messages the session has sent so far.
fn sent_prompt_ids(rx: &mut mpsc::Receiver<Result<ControlMessage, Status>>) -> Vec<String> {
    let mut ids = Vec::new();
    while let Ok(Ok(message)) = rx.try_recv() {
        if let Some(control_message::Body::Prompts(batch)) = message.body {
            ids.extend(batch.prompts.iter().map(|p| p.prompt_id.clone()));
        }
    }
    ids
}

/// An `awaiting_input` run of `task` whose turn ended just now.
async fn idle_run(env: &Env, task: TaskId) -> RunId {
    let run = env.insert_run(task, 1, "awaiting_input").await;
    let ended = Event {
        schema_version: 1,
        kind: Some(event::Kind::TurnEnded(
            df_proto::transcript::v1::TurnEnded::default(),
        )),
        ..Default::default()
    };
    transcript::testing::store_event(&env.ctx.pool, task, run, 1, ended)
        .await
        .unwrap();
    run
}

// Scenario "Second round in the open run": the run of the subtask gets the message of the
// parent's agent right after the turn of the parent has ended, and not before.
#[tokio::test]
async fn the_message_of_the_parents_agent_waits_for_the_turn_of_its_parent() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    let sub = subtask(&env).await;
    let parent_run = parent_at_work(&env, "running").await;
    let run = env.insert_run(sub.id, 1, "awaiting_input").await;
    let first = agent_message(&env, &sub, parent_run, "please look again").await;

    let (mut session, mut rx) = session_for(&env, run).await;
    assert!(session.send_new_prompts().await.unwrap());
    assert!(
        sent_prompt_ids(&mut rx).is_empty(),
        "held back while the parent works"
    );
    assert!(still_held_back(&env, first.id).await);

    // The turn of the parent ends: its run is `awaiting_input` without an undelivered message.
    set_run_state(&env, parent_run, "awaiting_input").await;
    let cont = session
        .handle_notification(Ok(Notification::RunChanged {
            run_id: parent_run,
            task_id: env.task.id,
        }))
        .await
        .unwrap();
    assert!(cont);
    assert_eq!(sent_prompt_ids(&mut rx), [first.id.to_string()]);

    // The same when the run of the parent ends instead of its turn: a new message waits for the
    // new turn, and the end of the run releases it.
    session.busy = false; // the runtime's turn for the first message ended
    let second = agent_message(&env, &sub, parent_run, "and once more").await;
    set_run_state(&env, parent_run, "running").await;
    assert!(session.send_new_prompts().await.unwrap());
    assert!(
        sent_prompt_ids(&mut rx).is_empty(),
        "held back in the new turn"
    );
    assert!(still_held_back(&env, second.id).await);

    set_run_state(&env, parent_run, "succeeded").await;
    session
        .handle_notification(Ok(Notification::RunChanged {
            run_id: parent_run,
            task_id: env.task.id,
        }))
        .await
        .unwrap();
    assert_eq!(sent_prompt_ids(&mut rx), [second.id.to_string()]);
}

// The parent is `awaiting_input` with an undelivered message, so it is at work and the message
// of its agent on the subtask waits. A board member removes that last undelivered message: the
// parent is no longer at work, and the `TaskMessageChanged` of the parent releases the held
// message (`run-orchestration`, "Messages of the parent's agent wait in an open run").
#[tokio::test]
async fn the_removal_of_the_parents_last_undelivered_message_releases_the_held_message() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    let sub = subtask(&env).await;
    let parent_run = parent_at_work(&env, "awaiting_input").await;
    let waiting = df_db::queue_message(
        &env.ctx.pool,
        env.task.id,
        env.human(),
        vec![df_db::text_block("hold the turn".into(), false)],
    )
    .await
    .unwrap();
    let run = env.insert_run(sub.id, 1, "awaiting_input").await;
    let held = agent_message(&env, &sub, parent_run, "please look again").await;

    let (mut session, mut rx) = session_for(&env, run).await;
    assert!(session.send_new_prompts().await.unwrap());
    assert!(
        sent_prompt_ids(&mut rx).is_empty(),
        "held back while the parent works"
    );
    assert!(still_held_back(&env, held.id).await);

    // The board member removes the parent's last undelivered message: the parent is no longer
    // at work, and its `TaskMessageChanged` releases the held message.
    df_db::remove_queued_message(&env.ctx.pool, env.task.id, waiting.id, env.human())
        .await
        .unwrap();
    let cont = session
        .handle_notification(Ok(Notification::TaskMessageChanged {
            task_id: env.task.id,
        }))
        .await
        .unwrap();
    assert!(cont);
    assert_eq!(sent_prompt_ids(&mut rx), [held.id.to_string()]);
    assert!(!still_held_back(&env, held.id).await);
}

// A run change of another task, or of the parent when the parent is not the base task, releases
// nothing.
#[tokio::test]
async fn a_run_change_of_an_unrelated_task_releases_nothing() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    let sub = subtask(&env).await;
    let parent_run = parent_at_work(&env, "running").await;
    let run = env.insert_run(sub.id, 1, "awaiting_input").await;
    let message = agent_message(&env, &sub, parent_run, "please look again").await;
    let (mut session, mut rx) = session_for(&env, run).await;

    // A run change of another task of the project.
    let other_task = env.task_based_on(&env.task).await;
    let other_run = env.insert_run(other_task.id, 1, "running").await;
    session
        .handle_notification(Ok(Notification::RunChanged {
            run_id: other_run,
            task_id: other_task.id,
        }))
        .await
        .unwrap();
    assert!(sent_prompt_ids(&mut rx).is_empty());
    assert!(still_held_back(&env, message.id).await);

    // The parent is not the base task of the subtask: its run changes release nothing.
    let sub2 = env.read_only_subtask(&env.task, &other_task).await;
    deliver_all(&env, sub2.id).await;
    let run2 = env.insert_run(sub2.id, 1, "awaiting_input").await;
    let message2 = agent_message(&env, &sub2, parent_run, "look again").await;
    let (mut session2, mut rx2) = session_for(&env, run2).await;
    session2
        .handle_notification(Ok(Notification::RunChanged {
            run_id: parent_run,
            task_id: env.task.id,
        }))
        .await
        .unwrap();
    assert!(sent_prompt_ids(&mut rx2).is_empty());
    assert!(still_held_back(&env, message2.id).await);
}

// Scenario "Board member writes meanwhile": the board member's message starts a turn of the
// subtask at once, and the message of the parent's agent stays held back.
#[tokio::test]
async fn a_board_members_message_goes_to_the_run_at_once() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    let sub = subtask(&env).await;
    let parent_run = parent_at_work(&env, "running").await;
    let run = env.insert_run(sub.id, 1, "awaiting_input").await;
    let waiting = agent_message(&env, &sub, parent_run, "please look again").await;
    let human = df_db::queue_message(
        &env.ctx.pool,
        sub.id,
        env.human(),
        vec![df_db::text_block("look at this".into(), false)],
    )
    .await
    .unwrap();

    let (mut session, mut rx) = session_for(&env, run).await;
    assert!(session.send_new_prompts().await.unwrap());

    assert_eq!(sent_prompt_ids(&mut rx), [human.id.to_string()]);
    assert!(still_held_back(&env, waiting.id).await);
}

// Scenario "Answer to a question": the answer goes to the run at once, while the parent is in a
// turn.
#[tokio::test]
async fn an_answer_to_a_question_goes_to_the_run_at_once() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    let sub = subtask(&env).await;
    parent_at_work(&env, "running").await;
    let run = env.insert_run(sub.id, 1, "awaiting_input").await;
    let answer = df_db::queue_message(
        &env.ctx.pool,
        sub.id,
        Principal::system("request.decided"),
        vec![df_db::text_block("the answer".into(), false)],
    )
    .await
    .unwrap();

    let (mut session, mut rx) = session_for(&env, run).await;
    assert!(session.send_new_prompts().await.unwrap());

    assert_eq!(sent_prompt_ids(&mut rx), [answer.id.to_string()]);
}

// Scenario "Keep-alive window passes": the run stays open while the message of the parent's agent
// is held back, and gets the message after the turn of the parent.
#[tokio::test]
async fn the_keep_alive_does_not_end_the_run_while_a_message_waits() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    let sub = subtask(&env).await;
    let parent_run = parent_at_work(&env, "running").await;
    let run = idle_run(&env, sub.id).await;
    let message = agent_message(&env, &sub, parent_run, "please look again").await;

    let (mut session, mut rx) = session_for(&env, run).await;
    session.refresh_idle().await.unwrap();
    assert!(session.idle_at.is_some(), "an idle deadline");

    // The keep-alive window passes: the run stays open, the undelivered message blocks the
    // release.
    assert!(session.release_if_idle().await.unwrap());
    assert_eq!(run_state_of(&env, run).await, RunState::AwaitingInput);
    assert!(still_held_back(&env, message.id).await);

    // The turn of the parent ends: the run gets the message.
    set_run_state(&env, parent_run, "awaiting_input").await;
    assert!(session.send_new_prompts().await.unwrap());
    assert_eq!(sent_prompt_ids(&mut rx), [message.id.to_string()]);
}

// Scenario "Parent works again while the subtask starts": a run that starts gets all its
// messages, also the ones of the parent's agent, while the parent is in a new turn.
#[tokio::test]
async fn a_run_that_starts_gets_all_its_messages() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    // The subtask keeps its undelivered assignment prompt.
    let sub = env.read_only_subtask(&env.task, &env.task).await;
    let parent_run = parent_at_work(&env, "running").await;
    // The run was created while the parent was not at work; a new turn of the parent starts
    // before the runtime connects, so the run is still `preparing`.
    let run = env.insert_run(sub.id, 1, "preparing").await;
    let message = agent_message(&env, &sub, parent_run, "please look again").await;

    let (mut session, mut rx) = session_for(&env, run).await;
    assert!(session.send_new_prompts().await.unwrap());

    let sent = sent_prompt_ids(&mut rx);
    assert_eq!(sent.len(), 2, "the assignment and the message: {sent:?}");
    assert!(sent.contains(&message.id.to_string()), "{sent:?}");
}
