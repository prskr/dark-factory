//! Who makes the title of a task or chat without one: the minion through an outbox job while it
//! is on, the agent through the `set_task_title` request otherwise (factory-minion design D8,
//! D14). Every task without a title gets exactly one of the two.

use df_core::{Principal, ProjectKey, UserId};
use df_proto::transcript::v1::content_block::Kind;
use sqlx::PgPool;

use super::tests::{new_task, seed_project_and_persona};
use super::*;
use crate::catalog::Actor;
use crate::chats::{NewChat, create_chat};
use crate::minion::{MinionSetting, TASK_TITLE_KIND, set_minion};

async fn seeded(pool: &PgPool) -> (ProjectId, PersonaId) {
    let key: ProjectKey = "DF".parse().unwrap();
    seed_project_and_persona(pool, &key, "Linus").await.unwrap()
}

async fn minion_on(pool: &PgPool) {
    let provider = crate::model_providers::tests::seed_provider(pool).await;
    let principal = Principal::human(UserId::new(), "Peter");
    let actor = Actor {
        principal: &principal,
        roles: &[],
    };
    let setting = MinionSetting {
        provider_id: provider,
        model_id: "test-model".into(),
        reasoning_effort: None,
    };
    set_minion(pool, actor, Some(&setting)).await.unwrap();
}

async fn title_jobs(pool: &PgPool) -> Vec<serde_json::Value> {
    sqlx::query_scalar("SELECT payload FROM outbox WHERE kind = $1 ORDER BY id")
        .bind(TASK_TITLE_KIND)
        .fetch_all(pool)
        .await
        .unwrap()
}

fn asks_for_a_title(message: &TaskMessageRow) -> bool {
    message.content.iter().any(|block| {
        matches!(&block.kind, Some(Kind::Text(text)) if text.text.contains("set_task_title"))
    })
}

fn chat_input(project_id: ProjectId, persona_id: PersonaId) -> NewChat {
    NewChat {
        project_id,
        persona_id,
        author: Principal::human(UserId::new(), "Ada"),
        text: "Plan the Helm chart release".into(),
    }
}

#[tokio::test]
async fn a_task_without_a_title_gets_a_title_job_and_no_request_to_the_agent_while_the_minion_is_on()
 {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (project_id, persona_id) = seeded(&pool).await;
    minion_on(&pool).await;

    let (task, message) = create_task(&pool, new_task(project_id, persona_id, None))
        .await
        .unwrap();

    assert_eq!(task.title_source, TitleSource::Placeholder);
    assert_eq!(
        title_jobs(&pool).await,
        vec![serde_json::json!({ "task_id": task.id })]
    );
    assert!(!asks_for_a_title(&message));
}

#[tokio::test]
async fn a_task_without_a_title_asks_the_agent_and_gets_no_job_while_the_minion_is_off() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (project_id, persona_id) = seeded(&pool).await;

    let (_, message) = create_task(&pool, new_task(project_id, persona_id, None))
        .await
        .unwrap();

    assert!(title_jobs(&pool).await.is_empty());
    assert!(asks_for_a_title(&message));
}

#[tokio::test]
async fn a_task_with_a_title_from_a_board_member_gets_neither() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (project_id, persona_id) = seeded(&pool).await;
    minion_on(&pool).await;

    let (_, message) = create_task(&pool, new_task(project_id, persona_id, Some("Fix backups")))
        .await
        .unwrap();

    assert!(title_jobs(&pool).await.is_empty());
    assert!(!asks_for_a_title(&message));
}

#[tokio::test]
async fn a_task_without_a_description_gets_no_job_and_the_agent_is_asked() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (project_id, persona_id) = seeded(&pool).await;
    minion_on(&pool).await;
    let input = NewTask {
        description: "  ".into(),
        ..new_task(project_id, persona_id, None)
    };

    let (_, message) = create_task(&pool, input).await.unwrap();

    assert!(title_jobs(&pool).await.is_empty());
    assert!(asks_for_a_title(&message));
}

#[tokio::test]
async fn a_chat_gets_a_title_job_and_no_request_while_the_minion_is_on_and_the_request_otherwise() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (project_id, persona_id) = seeded(&pool).await;

    let (_, off) = create_chat(&pool, chat_input(project_id, persona_id))
        .await
        .unwrap();
    assert!(asks_for_a_title(&off));
    assert!(title_jobs(&pool).await.is_empty());

    minion_on(&pool).await;
    let (chat, on) = create_chat(&pool, chat_input(project_id, persona_id))
        .await
        .unwrap();

    assert!(!asks_for_a_title(&on));
    assert_eq!(
        title_jobs(&pool).await,
        vec![serde_json::json!({ "task_id": chat.id })]
    );
}
