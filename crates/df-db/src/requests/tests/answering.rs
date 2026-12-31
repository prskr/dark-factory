//! A task answers a question addressed to it (`agent-requests`, "Question decided by the
//! addressee").

use super::addressee::{ask, keep_the_old_api, parent_and_subtask};
use super::{agent, choice, human, types};
use crate::requests::{
    Addressee, Decision, DecisionInput, RequestError, RequestState, decide, get_request,
};
use crate::task_events::apply_task_event;
use crate::tasks::TaskRow;
use crate::tasks::tests::system_messages;
use df_core::task_transition::{CancelledBy, TaskEvent};
use sqlx::PgPool;

async fn answer_as(
    pool: &PgPool,
    asked: &crate::requests::RequestRow,
    answering: &TaskRow,
) -> Result<crate::requests::RequestRow, RequestError> {
    decide(DecisionInput {
        pool,
        types: &types(),
        request_id: asked.id,
        decider: &agent(answering),
        roles: &[],
        decision: Decision::Answer(choice(&["yes"], None)),
        addressee: Some(answering.id),
    })
    .await
}

#[tokio::test]
async fn the_addressed_parent_answers_its_question() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (parent, subtask) = parent_and_subtask(&pool).await;
    let (question, _) = ask(&pool, &subtask, keep_the_old_api(), Addressee::Parent)
        .await
        .unwrap();

    let decided = answer_as(&pool, &question, &parent).await.unwrap();

    assert_eq!(decided.state, RequestState::Answered);
}

async fn handle_of(pool: &PgPool, task: &TaskRow) -> String {
    sqlx::query_scalar(
        "SELECT p.handle FROM personas p JOIN tasks t ON t.persona_id = p.id WHERE t.id = $1",
    )
    .bind(task.id.as_uuid())
    .fetch_one(pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn the_decision_message_names_a_parent_that_answers_by_task_key_and_persona() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (parent, subtask) = parent_and_subtask(&pool).await;
    let (question, _) = ask(&pool, &subtask, keep_the_old_api(), Addressee::Parent)
        .await
        .unwrap();

    let decided = answer_as(&pool, &question, &parent).await.unwrap();

    let by = format!(" by {} ({})", parent.key, handle_of(&pool, &parent).await);
    assert_eq!(decided.by_decider(), by);
    let messages = system_messages(&pool, subtask.id, "request.decided").await;
    assert_eq!(messages.len(), 1);
    assert!(
        messages[0].contains(&format!("was answered{by}.")),
        "{}",
        messages[0]
    );
}

#[tokio::test]
async fn a_loaded_question_names_its_addressee_and_the_parent_that_answered() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (parent, subtask) = parent_and_subtask(&pool).await;
    let (question, _) = ask(&pool, &subtask, keep_the_old_api(), Addressee::Parent)
        .await
        .unwrap();
    let handle = handle_of(&pool, &parent).await;

    let pending = get_request(&pool, question.id).await.unwrap().unwrap();
    let addressee = pending.addressee.unwrap();
    assert_eq!(
        (addressee.key.as_str(), addressee.handle.as_str()),
        (parent.key.to_string().as_str(), handle.as_str())
    );

    answer_as(&pool, &question, &parent).await.unwrap();
    let answered = get_request(&pool, question.id).await.unwrap().unwrap();
    assert_eq!(answered.decider_task.unwrap().key, parent.key.to_string());
}

#[tokio::test]
async fn a_sibling_cannot_answer_a_question_addressed_to_the_parent() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (_, subtask) = parent_and_subtask(&pool).await;
    let (question, _) = ask(&pool, &subtask, keep_the_old_api(), Addressee::Parent)
        .await
        .unwrap();

    let result = answer_as(&pool, &question, &subtask).await;

    assert!(matches!(result, Err(RequestError::NotAddressed)));
    let row = get_request(&pool, question.id).await.unwrap().unwrap();
    assert_eq!(row.state, RequestState::Pending);
}

#[tokio::test]
async fn a_question_to_humans_cannot_be_answered_by_a_task() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (parent, subtask) = parent_and_subtask(&pool).await;
    let (question, _) = ask(&pool, &subtask, keep_the_old_api(), Addressee::Human)
        .await
        .unwrap();

    let result = answer_as(&pool, &question, &parent).await;

    assert!(matches!(result, Err(RequestError::NotAddressed)));
}

#[tokio::test]
async fn a_human_answers_a_question_addressed_to_the_parent() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (_, subtask) = parent_and_subtask(&pool).await;
    let (question, _) = ask(&pool, &subtask, keep_the_old_api(), Addressee::Parent)
        .await
        .unwrap();

    let decided = decide(DecisionInput {
        pool: &pool,
        types: &types(),
        request_id: question.id,
        decider: &human(),
        roles: &[],
        decision: Decision::Answer(choice(&["no"], None)),
        addressee: None,
    })
    .await
    .unwrap();

    assert_eq!(decided.state, RequestState::Answered);
}

#[tokio::test]
async fn an_answer_after_a_committed_readdress_is_refused_and_the_question_stays_pending() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (parent, subtask) = parent_and_subtask(&pool).await;
    let (question, _) = ask(&pool, &subtask, keep_the_old_api(), Addressee::Parent)
        .await
        .unwrap();
    let mut ending = pool.begin().await.unwrap();
    apply_task_event(
        &mut ending,
        parent.id,
        TaskEvent::Cancelled {
            by: CancelledBy::Board,
        },
        &human(),
    )
    .await
    .unwrap();

    let answering = {
        let (pool, question, parent) = (pool.clone(), question.clone(), parent.clone());
        tokio::spawn(async move { answer_as(&pool, &question, &parent).await })
    };
    df_test_postgres::wait_for_lock_wait(&pool).await;
    assert!(
        !answering.is_finished(),
        "the answer waits for the request row"
    );
    ending.commit().await.unwrap();

    assert!(matches!(
        answering.await.unwrap(),
        Err(RequestError::NotAddressed)
    ));
    let row = get_request(&pool, question.id).await.unwrap().unwrap();
    assert_eq!(row.state, RequestState::Pending);
    assert!(row.addressed_to_humans());
}

#[tokio::test]
async fn a_readdress_waits_for_a_decision_in_flight_and_skips_the_answered_question() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (parent, subtask) = parent_and_subtask(&pool).await;
    let (question, _) = ask(&pool, &subtask, keep_the_old_api(), Addressee::Parent)
        .await
        .unwrap();
    // A decision in flight: it holds the request row.
    let mut deciding = pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM agent_requests WHERE id = $1 FOR UPDATE")
        .bind(question.id.as_uuid())
        .execute(&mut *deciding)
        .await
        .unwrap();

    let ending = {
        let (pool, parent) = (pool.clone(), parent.clone());
        tokio::spawn(async move {
            let mut tx = pool.begin().await.unwrap();
            apply_task_event(
                &mut tx,
                parent.id,
                TaskEvent::Cancelled {
                    by: CancelledBy::Board,
                },
                &human(),
            )
            .await
            .unwrap();
            tx.commit().await.unwrap();
        })
    };
    df_test_postgres::wait_for_lock_wait(&pool).await;
    assert!(
        !ending.is_finished(),
        "the readdress waits for the decision"
    );
    sqlx::query("UPDATE agent_requests SET state = 'answered' WHERE id = $1")
        .bind(question.id.as_uuid())
        .execute(&mut *deciding)
        .await
        .unwrap();
    deciding.commit().await.unwrap();
    ending.await.unwrap();

    let row = get_request(&pool, question.id).await.unwrap().unwrap();
    assert_eq!(row.state, RequestState::Answered);
    assert_eq!(row.readdressed_at, None);
}
