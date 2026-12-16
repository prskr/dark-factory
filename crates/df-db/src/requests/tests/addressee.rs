//! Who a question is addressed to: the schema (`agent-requests`, "Question addressee").

use super::{
    Raised, agent, human, insert_old_question, question, raise_by, seed_project_and_persona, task,
    types,
};
use crate::chats::{NewChat, archive_chat, create_chat, unarchive_chat};
use crate::requests::{
    Addressee, RequestError, RequestKind, RequestRow, RequestState, get_request, raise_approval,
    raise_question,
};
use crate::task_events::set_status_for_test;
use crate::tasks::tests::system_messages;
use crate::tasks::{NewTask, TaskRow, create_task, get_task};
use df_core::{QuestionSpec, RequestId, TaskId, TaskStatus};
use jiff::Timestamp;
use serde_json::json;
use sqlx::PgPool;

#[tokio::test]
async fn a_request_from_before_addressees_reads_as_addressed_to_humans() {
    let pool = df_test_postgres::empty_pool().await;
    let before = crate::MIGRATOR
        .iter()
        .find(|m| m.description.contains("question addressee"))
        .map(|m| m.version - 1)
        .unwrap();
    crate::MIGRATOR.run_to(before, &pool).await.unwrap();
    let task = task(&pool).await;
    let old = insert_old_question(&pool, task.id, "q", &[], "pending", None).await;

    crate::MIGRATOR.run(&pool).await.unwrap();

    let row = get_request(&pool, old).await.unwrap().unwrap();
    assert_eq!(row.addressee_task_id, None);
    assert_eq!(row.readdressed_at, None);
    assert!(row.addressed_to_humans());
}

#[tokio::test]
async fn the_database_rejects_an_approval_with_an_addressee() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let task = task(&pool).await;
    let Raised::Request { request, .. } = raise_approval(
        &pool,
        &types(),
        raise_by(task.id, &agent(&task), false),
        "fake",
        json!({"what": "x"}),
        "needed",
    )
    .await
    .unwrap() else {
        panic!("not stored")
    };

    let result = sqlx::query("UPDATE agent_requests SET addressee_task_id = $2 WHERE id = $1")
        .bind(request.id.as_uuid())
        .bind(task.id.as_uuid())
        .execute(&pool)
        .await;

    assert!(result.is_err());
}

#[tokio::test]
async fn the_database_rejects_a_readdress_of_a_question_without_an_addressee() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let task = task(&pool).await;
    let id = insert_old_question(&pool, task.id, "q", &[], "pending", None).await;

    let result = sqlx::query("UPDATE agent_requests SET readdressed_at = now() WHERE id = $1")
        .bind(id.as_uuid())
        .execute(&pool)
        .await;

    assert!(result.is_err());
}

#[test]
fn a_question_is_addressed_to_humans_without_an_addressee_or_once_readdressed() {
    let row = |addressee_task_id, readdressed_at| RequestRow {
        id: RequestId::new(),
        task_id: TaskId::new(),
        run_id: None,
        kind: RequestKind::Question,
        approval_type: None,
        payload: json!({}),
        reason: String::new(),
        blocking: true,
        state: RequestState::Pending,
        decision: None,
        decided_by: None,
        decided_at: None,
        close_reason: None,
        created_at: Timestamp::now(),
        held_until: None,
        addressee_task_id,
        readdressed_at,
        addressee: None,
        decider_task: None,
    };
    let parent = Some(TaskId::new());
    let now = Some(Timestamp::now());

    assert!(row(None, None).addressed_to_humans());
    assert!(!row(parent, None).addressed_to_humans());
    assert!(row(parent, now).addressed_to_humans());
}

fn new_task(
    project_id: df_core::ProjectId,
    persona_id: df_core::PersonaId,
    parent_id: Option<TaskId>,
) -> NewTask {
    NewTask {
        project_id,
        persona_id,
        title: Some("Implement login".into()),
        description: "d".into(),
        issue_number: None,
        created_by: df_core::Principal::system("test"),
        parent_id,
        depends_on: Vec::new(),
    }
}

/// A task and its subtask, both `waiting`.
pub(super) async fn parent_and_subtask(pool: &PgPool) -> (TaskRow, TaskRow) {
    let (project_id, persona_id) = seed_project_and_persona(pool).await;
    let parent = create_task(pool, new_task(project_id, persona_id, None))
        .await
        .unwrap()
        .0;
    let subtask = create_task(pool, new_task(project_id, persona_id, Some(parent.id)))
        .await
        .unwrap()
        .0;
    set_status_for_test(pool, parent.id, TaskStatus::Waiting).await;
    (parent, subtask)
}

/// A waiting chat and a subtask of it.
pub(super) async fn chat_and_subtask(pool: &PgPool) -> (TaskRow, TaskRow) {
    let (project_id, persona_id) = seed_project_and_persona(pool).await;
    let chat = create_chat(
        pool,
        NewChat {
            project_id,
            persona_id,
            author: human(),
            text: "Hello".into(),
        },
    )
    .await
    .unwrap()
    .0;
    let subtask = create_task(pool, new_task(project_id, persona_id, Some(chat.id)))
        .await
        .unwrap()
        .0;
    set_status_for_test(pool, chat.id, TaskStatus::Waiting).await;
    (chat, subtask)
}

pub(super) fn keep_the_old_api() -> QuestionSpec {
    question(json!({
        "text": "Keep the old API?", "kind": "single_choice",
        "options": [
            {"id": "yes", "label": "Yes, keep it"},
            {"id": "no", "label": "No, remove it"},
        ],
    }))
}

pub(super) async fn ask(
    pool: &PgPool,
    subtask: &TaskRow,
    spec: QuestionSpec,
    to: Addressee,
) -> Result<(RequestRow, bool), RequestError> {
    raise_question(pool, raise_by(subtask.id, &agent(subtask), true), spec, to).await
}

async fn addressee_of(pool: &PgPool, subtask: &TaskRow) -> Option<TaskId> {
    ask(pool, subtask, keep_the_old_api(), Addressee::Parent)
        .await
        .unwrap()
        .0
        .addressee_task_id
}

#[tokio::test]
async fn a_question_to_a_running_parent_is_addressed_to_it() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (parent, subtask) = parent_and_subtask(&pool).await;
    set_status_for_test(&pool, parent.id, TaskStatus::Running).await;

    let (request, new) = ask(&pool, &subtask, keep_the_old_api(), Addressee::Parent)
        .await
        .unwrap();

    assert!(new);
    assert_eq!(request.addressee_task_id, Some(parent.id));
    assert_eq!(request.readdressed_at, None);
    assert!(!request.addressed_to_humans());
}

// The row `raise_question` returns names its addressee, as the loading functions do.
#[tokio::test]
async fn the_raised_row_of_a_question_to_the_parent_names_the_addressee() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (parent, subtask) = parent_and_subtask(&pool).await;
    set_status_for_test(&pool, parent.id, TaskStatus::Running).await;

    let (request, _) = ask(&pool, &subtask, keep_the_old_api(), Addressee::Parent)
        .await
        .unwrap();

    let addressee = request.addressee.expect("the addressee is named");
    assert_eq!(addressee.id, parent.id);
    assert_eq!(addressee.key, parent.key.to_string());
}

#[tokio::test]
async fn a_question_to_a_parent_in_review_is_addressed_to_it() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (parent, subtask) = parent_and_subtask(&pool).await;
    set_status_for_test(&pool, parent.id, TaskStatus::InReview).await;

    assert_eq!(addressee_of(&pool, &subtask).await, Some(parent.id));
}

#[tokio::test]
async fn a_question_to_a_parent_that_is_done_cancelled_or_failed_is_addressed_to_humans() {
    for status in [
        TaskStatus::Completed,
        TaskStatus::Cancelled,
        TaskStatus::Failed,
    ] {
        let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
        let (parent, subtask) = parent_and_subtask(&pool).await;
        set_status_for_test(&pool, parent.id, status).await;

        let (request, _) = ask(&pool, &subtask, keep_the_old_api(), Addressee::Parent)
            .await
            .unwrap();

        assert_eq!(request.addressee_task_id, None, "{status:?}");
        assert!(request.addressed_to_humans(), "{status:?}");
        assert!(
            system_messages(&pool, parent.id, "question.asked")
                .await
                .is_empty(),
            "{status:?}"
        );
    }
}

#[tokio::test]
async fn a_question_to_an_archived_chat_parent_is_addressed_to_humans() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (chat, subtask) = chat_and_subtask(&pool).await;
    archive_chat(&pool, chat.id, human()).await.unwrap();

    assert_eq!(addressee_of(&pool, &subtask).await, None);
}

#[tokio::test]
async fn a_question_to_the_parent_of_a_task_without_one_is_refused_and_stores_nothing() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let task = task(&pool).await;

    let error = ask(&pool, &task, keep_the_old_api(), Addressee::Parent)
        .await
        .unwrap_err();

    assert!(matches!(error, RequestError::NoParent), "{error:?}");
    assert_eq!(crate::requests::pending_count(&pool).await.unwrap(), 0);
}

#[tokio::test]
async fn a_question_to_humans_queues_no_message_on_the_parent() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (parent, subtask) = parent_and_subtask(&pool).await;

    let (request, _) = ask(&pool, &subtask, keep_the_old_api(), Addressee::Human)
        .await
        .unwrap();

    assert_eq!(request.addressee_task_id, None);
    assert!(
        system_messages(&pool, parent.id, "question.asked")
            .await
            .is_empty()
    );
}

#[tokio::test]
async fn a_new_question_wakes_the_parent_with_one_message_naming_the_question() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (parent, subtask) = parent_and_subtask(&pool).await;

    let (request, _) = ask(&pool, &subtask, keep_the_old_api(), Addressee::Parent)
        .await
        .unwrap();

    let messages = system_messages(&pool, parent.id, "question.asked").await;
    assert_eq!(
        messages,
        [format!(
            "{key} \"Implement login\" asks you a question (request {id}). It is waiting for your answer.\n\
             Kind: single_choice, Other allowed. Options (id: label):\n\
             - yes: Yes, keep it\n\
             - no: No, remove it\n\
             Answer with answer_question (selected: option ids, other: your own text).\n\
             \n\
             Question from the agent of {key}:\n\
             > Keep the old API?",
            key = subtask.key,
            id = request.id,
        )]
    );
    let parent = get_task(&pool, parent.id).await.unwrap().unwrap();
    assert_eq!(parent.status, TaskStatus::Queued);
}

#[tokio::test]
async fn the_message_of_a_multiple_choice_question_names_its_limits_and_a_non_blocking_one_continues()
 {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (parent, subtask) = parent_and_subtask(&pool).await;
    let spec = question(json!({
        "text": "Which parts?", "kind": "multi_choice", "min_selected": 1, "max_selected": 3,
        "allow_other": false,
        "options": [
            {"id": "api", "label": "API"},
            {"id": "ui", "label": "UI", "description": "Web board only"},
            {"id": "cli", "label": "CLI"},
        ],
    }));

    raise_question(
        &pool,
        raise_by(subtask.id, &agent(&subtask), false),
        spec,
        Addressee::Parent,
    )
    .await
    .unwrap();

    let message = &system_messages(&pool, parent.id, "question.asked").await[0];
    assert!(message.contains("It continues meanwhile."), "{message}");
    assert!(
        message.contains("Kind: multi_choice, Choose 1 to 3. Options (id: label):"),
        "{message}"
    );
    assert!(
        message.contains("- api: API\n- ui: UI (Web board only)\n- cli: CLI"),
        "{message}"
    );
}

#[tokio::test]
async fn the_message_of_a_text_question_names_the_text_answer() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (parent, subtask) = parent_and_subtask(&pool).await;

    ask(
        &pool,
        &subtask,
        QuestionSpec::text_question("Why?\nReally?"),
        Addressee::Parent,
    )
    .await
    .unwrap();

    let message = &system_messages(&pool, parent.id, "question.asked").await[0];
    assert!(
        message.contains("Kind: text. Answer with answer_question (text: Markdown)."),
        "{message}"
    );
    assert!(message.ends_with("> Why?\n> Really?"), "{message}");
}

#[tokio::test]
async fn a_merged_duplicate_returns_the_existing_addressee_and_queues_no_second_message() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (parent, subtask) = parent_and_subtask(&pool).await;
    let (first, _) = ask(&pool, &subtask, keep_the_old_api(), Addressee::Parent)
        .await
        .unwrap();

    let (second, new) = ask(&pool, &subtask, keep_the_old_api(), Addressee::Human)
        .await
        .unwrap();

    assert!(!new);
    assert_eq!(second.id, first.id);
    assert_eq!(second.addressee_task_id, Some(parent.id));
    assert_eq!(
        system_messages(&pool, parent.id, "question.asked")
            .await
            .len(),
        1
    );
}

#[tokio::test]
async fn the_message_to_an_archived_chat_waits_for_the_chat() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (chat, subtask) = chat_and_subtask(&pool).await;
    ask(&pool, &subtask, keep_the_old_api(), Addressee::Parent)
        .await
        .unwrap();
    // The chat got a run for something else, which ended without delivering the message: a
    // queued chat cannot be archived.
    set_status_for_test(&pool, chat.id, TaskStatus::Waiting).await;

    archive_chat(&pool, chat.id, human()).await.unwrap();

    assert_eq!(
        system_messages(&pool, chat.id, "question.asked")
            .await
            .len(),
        1
    );
    let chat = get_task(&pool, chat.id).await.unwrap().unwrap();
    assert!(chat.archived_at.is_some());
    assert_ne!(chat.status, TaskStatus::Running);
    let started = |runs: Vec<crate::runs::RunRow>| runs.iter().any(|run| run.task_id == chat.id);
    assert!(!started(
        crate::runs::start_queued_runs(&pool, 10, 10, 10, &df_core::ImageSources::default())
            .await
            .unwrap()
    ));

    unarchive_chat(&pool, chat.id, human()).await.unwrap();

    let chat = get_task(&pool, chat.id).await.unwrap().unwrap();
    assert_eq!(chat.status, TaskStatus::Queued);
    assert!(started(
        crate::runs::start_queued_runs(&pool, 10, 10, 10, &df_core::ImageSources::default())
            .await
            .unwrap()
    ));
}
