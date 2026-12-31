//! A question addressed to a task goes to humans when the task ends or is archived
//! (`agent-requests`, "Question readdressed").

use std::collections::HashMap;

use super::addressee::{ask, chat_and_subtask, keep_the_old_api, parent_and_subtask};
use super::{agent, human, raise_by};
use crate::chats::{archive_chat, unarchive_chat};
use crate::requests::{
    Addressee, RequestRow, RequestState, get_request, list_pending, pending_count,
    raise_question_in,
};
use crate::task_events::{apply_task_event, set_status_for_test};
use crate::tasks::tests::{audit_count, status_of};
use crate::tasks::{TaskRow, get_task, mark_task_done};
use crate::{Notification, Notifier};
use df_core::task_transition::{CancelledBy, DoneBy, RunEnded, TaskEvent};
use df_core::{Principal, RunId, RunOutcome, TaskStatus};
use jiff::{SignedDuration, Timestamp};
use sqlx::PgPool;

/// `subtask` asks `addressee` a question, which `addressee` has taken in already: its message is
/// delivered and the task waits.
async fn asked_and_taken_in(pool: &PgPool, addressee: &TaskRow, subtask: &TaskRow) -> RequestRow {
    let (question, _) = ask(pool, subtask, keep_the_old_api(), Addressee::Parent)
        .await
        .unwrap();
    sqlx::query("UPDATE task_messages SET delivered_at = now() WHERE task_id = $1")
        .bind(addressee.id.as_uuid())
        .execute(pool)
        .await
        .unwrap();
    set_status_for_test(pool, addressee.id, TaskStatus::Waiting).await;
    assert!(!question.addressed_to_humans());
    question
}

fn board_cancel() -> TaskEvent {
    TaskEvent::Cancelled {
        by: CancelledBy::Board,
    }
}

async fn apply(pool: &PgPool, task: &TaskRow, event: TaskEvent) {
    let mut tx = pool.begin().await.unwrap();
    apply_task_event(&mut tx, task.id, event, &human())
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

async fn readdressed(pool: &PgPool, question: &RequestRow) -> bool {
    get_request(pool, question.id)
        .await
        .unwrap()
        .unwrap()
        .addressed_to_humans()
}

#[tokio::test]
async fn a_cancelled_parent_readdresses_its_pending_question_to_humans() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (parent, subtask) = parent_and_subtask(&pool).await;
    let question = asked_and_taken_in(&pool, &parent, &subtask).await;

    apply(&pool, &parent, board_cancel()).await;

    let row = get_request(&pool, question.id).await.unwrap().unwrap();
    assert_eq!(row.state, RequestState::Pending);
    assert_eq!(row.addressee_task_id, Some(parent.id));
    assert!(row.readdressed_at.is_some());
    assert!(row.addressed_to_humans());
}

#[tokio::test]
async fn a_parent_marked_done_readdresses_with_an_audit_entry_and_a_notification() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let notifier = Notifier::start(&pool).await.unwrap();
    let mut changes = notifier.subscribe();
    let (parent, subtask) = parent_and_subtask(&pool).await;
    let question = asked_and_taken_in(&pool, &parent, &subtask).await;

    mark_task_done(&pool, parent.id, &HashMap::new(), true, human())
        .await
        .unwrap();

    assert!(readdressed(&pool, &question).await);
    assert_eq!(audit_count(&pool, "request.readdress").await, 1);
    // The raise sent one notice, the readdress sends another for the asking task.
    let wanted = Notification::RequestChanged {
        task_id: subtask.id,
        request_id: question.id,
    };
    let mut notices = 0;
    while notices < 2 {
        let notice = tokio::time::timeout(std::time::Duration::from_secs(5), changes.recv())
            .await
            .unwrap()
            .unwrap();
        if notice == wanted {
            notices += 1;
        }
    }
}

#[tokio::test]
async fn a_parent_in_review_keeps_the_question_addressed_to_it() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (parent, subtask) = parent_and_subtask(&pool).await;
    let question = asked_and_taken_in(&pool, &parent, &subtask).await;
    set_status_for_test(&pool, parent.id, TaskStatus::Running).await;
    let completion = RunEnded {
        run_id: RunId::new(),
        outcome: RunOutcome::Completed,
        detail: String::new(),
        retry_after: None,
        task_branch_pushed: false,
        stop_requested_at: None,
        max_auto_resumes: 3,
        resume_backoff: SignedDuration::from_mins(2),
        now: Timestamp::now(),
    };

    apply(&pool, &parent, TaskEvent::RunEnded(completion)).await;

    assert_eq!(status_of(&pool, parent.id).await, TaskStatus::InReview);
    assert!(!readdressed(&pool, &question).await);
    assert_eq!(audit_count(&pool, "request.readdress").await, 0);
}

#[tokio::test]
async fn an_answered_question_is_not_readdressed() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (parent, subtask) = parent_and_subtask(&pool).await;
    let question = asked_and_taken_in(&pool, &parent, &subtask).await;
    sqlx::query("UPDATE agent_requests SET state = 'answered' WHERE id = $1")
        .bind(question.id.as_uuid())
        .execute(&pool)
        .await
        .unwrap();

    mark_task_done(
        &pool,
        parent.id,
        &HashMap::new(),
        true,
        Principal::system("test"),
    )
    .await
    .unwrap();

    let row = get_request(&pool, question.id).await.unwrap().unwrap();
    assert_eq!(row.readdressed_at, None);
    assert_eq!(audit_count(&pool, "request.readdress").await, 0);
}

#[tokio::test]
async fn an_archived_chat_readdresses_the_question_addressed_to_it() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (chat, subtask) = chat_and_subtask(&pool).await;
    let question = asked_and_taken_in(&pool, &chat, &subtask).await;

    archive_chat(&pool, chat.id, human()).await.unwrap();

    let row = get_request(&pool, question.id).await.unwrap().unwrap();
    assert_eq!(row.state, RequestState::Pending);
    assert!(row.addressed_to_humans());
    assert_eq!(audit_count(&pool, "request.readdress").await, 1);
    let chat = get_task(&pool, chat.id).await.unwrap().unwrap();
    assert!(chat.archived_at.is_some());
}

#[tokio::test]
async fn unarchiving_a_chat_does_not_give_the_readdressed_question_back() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (chat, subtask) = chat_and_subtask(&pool).await;
    let question = asked_and_taken_in(&pool, &chat, &subtask).await;
    archive_chat(&pool, chat.id, human()).await.unwrap();
    let archived = get_request(&pool, question.id).await.unwrap().unwrap();

    unarchive_chat(&pool, chat.id, human()).await.unwrap();

    let row = get_request(&pool, question.id).await.unwrap().unwrap();
    assert!(row.addressed_to_humans());
    assert_eq!(row.readdressed_at, archived.readdressed_at);
    assert_eq!(audit_count(&pool, "request.readdress").await, 1);
}

#[tokio::test]
async fn a_question_raised_while_its_parent_is_being_cancelled_waits_and_goes_to_humans() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (parent, subtask) = parent_and_subtask(&pool).await;
    let mut cancelling = pool.begin().await.unwrap();
    apply_task_event(&mut cancelling, parent.id, board_cancel(), &human())
        .await
        .unwrap();

    let asking = {
        let (pool, subtask) = (pool.clone(), subtask.clone());
        tokio::spawn(async move {
            ask(&pool, &subtask, keep_the_old_api(), Addressee::Parent)
                .await
                .unwrap()
                .0
        })
    };
    df_test_postgres::wait_for_lock_wait(&pool).await;
    assert!(
        !asking.is_finished(),
        "the raise waits for the parent's lock"
    );
    cancelling.commit().await.unwrap();

    let question = asking.await.unwrap();
    assert_eq!(question.addressee_task_id, None);
    assert!(readdressed(&pool, &question).await);
}

#[tokio::test]
async fn a_parent_cancelled_while_a_question_to_it_is_being_raised_readdresses_the_stored_question()
{
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (parent, subtask) = parent_and_subtask(&pool).await;
    // The raise, held open after it stored the question.
    let actor = agent(&subtask);
    let mut raising = pool.begin().await.unwrap();
    let (question, new) = raise_question_in(
        &mut raising,
        raise_by(subtask.id, &actor, true),
        keep_the_old_api(),
        Addressee::Parent,
    )
    .await
    .unwrap();
    assert!(new);

    let cancelling = {
        let (pool, parent) = (pool.clone(), parent.clone());
        tokio::spawn(async move { apply(&pool, &parent, board_cancel()).await })
    };
    df_test_postgres::wait_for_lock_wait(&pool).await;
    assert!(
        !cancelling.is_finished(),
        "the cancellation waits for the parent's lock"
    );
    raising.commit().await.unwrap();
    cancelling.await.unwrap();

    assert_eq!(question.addressee_task_id, Some(parent.id));
    assert!(readdressed(&pool, &question).await);
}

#[tokio::test]
async fn the_inbox_lists_and_counts_only_questions_addressed_to_humans() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (parent, subtask) = parent_and_subtask(&pool).await;
    let question = asked_and_taken_in(&pool, &parent, &subtask).await;
    let (human_question, _) = ask(
        &pool,
        &subtask,
        super::question(serde_json::json!({"text": "Which crate?", "kind": "text"})),
        Addressee::Human,
    )
    .await
    .unwrap();

    let listed: Vec<_> = list_pending(&pool).await.unwrap();
    assert_eq!(
        listed.iter().map(|(row, _)| row.id).collect::<Vec<_>>(),
        vec![human_question.id]
    );
    assert_eq!(pending_count(&pool).await.unwrap(), 1);

    apply(&pool, &parent, board_cancel()).await;

    let listed = list_pending(&pool).await.unwrap();
    assert_eq!(listed.len(), 2);
    assert_eq!(pending_count(&pool).await.unwrap(), 2);
    let (readdressed, _) = listed
        .iter()
        .find(|(row, _)| row.id == question.id)
        .unwrap();
    assert_eq!(
        readdressed.addressee.as_ref().unwrap().key,
        parent.key.to_string()
    );
}

#[tokio::test]
async fn a_task_done_by_merge_readdresses_too() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (parent, subtask) = parent_and_subtask(&pool).await;
    let question = asked_and_taken_in(&pool, &parent, &subtask).await;
    let merged = DoneBy::Merge {
        login: "ada".into(),
    };

    apply(&pool, &parent, TaskEvent::MarkedDone(merged)).await;

    assert!(readdressed(&pool, &question).await);
}
