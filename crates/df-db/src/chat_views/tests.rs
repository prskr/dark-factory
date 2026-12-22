//! Tests of the chat read models (container-backed).

use df_core::{PersonaId, Principal, ProjectId, ProjectKey, QuestionSpec, TaskId, UserId};
use sqlx::PgPool;

use super::*;
use crate::chats::{NewChat, archive_chat, create_chat};
use crate::requests::{Addressee, Raise, raise_question};
use crate::task_events::set_status_for_test;
use crate::tasks::tests::seed_project_and_persona;

struct Fixture {
    pool: PgPool,
    project_id: ProjectId,
    persona_id: PersonaId,
}

impl Fixture {
    async fn new() -> Self {
        let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
        let key: ProjectKey = "DF".parse().unwrap();
        let (project_id, persona_id) = seed_project_and_persona(&pool, &key, "Grace")
            .await
            .unwrap();
        Self {
            pool,
            project_id,
            persona_id,
        }
    }

    async fn chat(&self, text: &str) -> TaskId {
        let (chat, _) = create_chat(
            &self.pool,
            NewChat {
                project_id: self.project_id,
                persona_id: self.persona_id,
                author: Principal::human(UserId::new(), "Ada"),
                text: text.into(),
            },
        )
        .await
        .unwrap();
        set_status_for_test(&self.pool, chat.id, TaskStatus::Waiting).await;
        chat.id
    }

    async fn event(&self, chat: TaskId, kind: df_proto::transcript::v1::event::Kind) {
        let run: Option<Uuid> = sqlx::query_scalar("SELECT id FROM runs WHERE task_id = $1")
            .bind(chat.as_uuid())
            .fetch_optional(&self.pool)
            .await
            .unwrap();
        let run = if let Some(run) = run {
            run
        } else {
            let run = Uuid::now_v7();
            sqlx::query(
                "INSERT INTO runs (id, task_id, number, state) VALUES ($1, $2, 1, 'succeeded')",
            )
            .bind(run)
            .bind(chat.as_uuid())
            .execute(&self.pool)
            .await
            .unwrap();
            run
        };
        let seq: i64 = sqlx::query_scalar(
            "SELECT COALESCE(max(last_seq), 0) + 1 FROM transcript_items WHERE run_id = $1",
        )
        .bind(run)
        .fetch_one(&self.pool)
        .await
        .unwrap();
        let event = df_proto::transcript::v1::Event {
            schema_version: 1,
            kind: Some(kind),
            ..Default::default()
        };
        crate::transcript::testing::store_event(
            &self.pool,
            chat,
            df_core::RunId::from_uuid(run),
            u64::try_from(seq).unwrap(),
            event,
        )
        .await
        .unwrap();
    }

    async fn agent_says(&self, chat: TaskId, message_id: &str, chunks: &[&str]) {
        for chunk in chunks {
            self.event(
                chat,
                df_proto::transcript::v1::event::Kind::AgentMessageChunk(
                    df_proto::transcript::v1::AgentMessageChunk {
                        message_id: message_id.into(),
                        content: Some(df_proto::transcript::v1::ContentBlock::text(*chunk)),
                    },
                ),
            )
            .await;
        }
    }

    async fn user_says(&self, chat: TaskId, text: &str) {
        use df_proto::transcript::v1::{ContentBlock, UserMessage, event::Kind};
        self.event(
            chat,
            Kind::UserMessage(UserMessage {
                prompt_id: String::new(),
                author: None,
                content: vec![
                    ContentBlock::text(text),
                    ContentBlock::hidden_text("call set_task_title"),
                ],
            }),
        )
        .await;
    }

    async fn ask(&self, chat: TaskId) {
        let agent = Principal::system("test");
        let from = Raise {
            task_id: chat,
            run_id: None,
            actor: &agent,
            blocking: false,
        };
        raise_question(
            &self.pool,
            from,
            QuestionSpec::text_question("Which one?"),
            Addressee::Human,
        )
        .await
        .unwrap();
    }

    async fn keys(&self, filter: ChatFilter, search: Option<&str>) -> Vec<String> {
        list_chats(&self.pool, "DF", filter, search)
            .await
            .unwrap()
            .into_iter()
            .map(|chat| chat.key)
            .collect()
    }
}

#[tokio::test]
async fn chat_views_list_a_chat_that_needs_you_first_and_the_others_by_last_activity() {
    let f = Fixture::new().await;
    let quiet = f.chat("First").await;
    let needs = f.chat("Second").await;
    let recent = f.chat("Third").await;
    f.ask(needs).await;
    f.user_says(recent, "Latest word").await;
    f.user_says(quiet, "Old word").await;
    // `quiet` was touched last, so by activity alone it would be first.
    f.user_says(quiet, "Newest word").await;

    let listed = list_chats(&f.pool, "DF", ChatFilter::Active, None)
        .await
        .unwrap();

    let order: Vec<_> = listed
        .iter()
        .map(|c| (c.key.as_str(), c.needs_you))
        .collect();
    assert_eq!(
        order,
        [
            ("DF-2-CHAT", true),
            ("DF-1-CHAT", false),
            ("DF-3-CHAT", false)
        ]
    );
}

#[tokio::test]
async fn chat_views_show_the_last_visible_message_of_the_board_member_or_the_agent() {
    let f = Fixture::new().await;
    let human = f.chat("Human").await;
    let agent = f.chat("Agent").await;
    f.user_says(human, "Plan the release").await;
    f.user_says(agent, "Plan the release").await;
    f.agent_says(agent, "m1", &["Here is ", "the plan."]).await;
    f.agent_says(agent, "m2", &["Second ", "message."]).await;

    let listed = list_chats(&f.pool, "DF", ChatFilter::Active, None)
        .await
        .unwrap();

    let message = |key: &str| {
        listed
            .iter()
            .find(|c| c.key == key)
            .map(|c| c.last_message.clone())
            .unwrap()
    };
    assert_eq!(message("DF-1-CHAT"), "Plan the release");
    assert_eq!(message("DF-2-CHAT"), "Second message.");
}

async fn last_message_and_activity(f: &Fixture, key: &str) -> (String, Timestamp) {
    list_chats(&f.pool, "DF", ChatFilter::Active, None)
        .await
        .unwrap()
        .into_iter()
        .find(|c| c.key == key)
        .map(|c| (c.last_message, c.last_activity_at))
        .unwrap()
}

#[tokio::test]
async fn chat_views_show_the_start_of_a_reply_that_is_still_streaming() {
    let f = Fixture::new().await;
    let chat = f.chat("Streaming").await;
    f.user_says(chat, "Plan the release").await;

    // The reply has no end yet: its row is a draft.
    f.agent_says(chat, "m1", &["The plan ", "starts with"])
        .await;

    let (message, _) = last_message_and_activity(&f, "DF-1-CHAT").await;
    assert_eq!(message, "The plan starts with");
    let state: String = sqlx::query_scalar(
        "SELECT state FROM transcript_items WHERE kind = 'agent_message' AND task_id = $1",
    )
    .bind(chat.as_uuid())
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert_eq!(state, "streaming");
}

#[tokio::test]
async fn chat_views_count_the_write_of_a_long_reply_as_last_activity() {
    let f = Fixture::new().await;
    let chat = f.chat("Long reply").await;
    // The chat and the start of the reply are 5 minutes old; its draft was written just now.
    f.agent_says(chat, "m1", &["Still ", "going"]).await;
    sqlx::query("UPDATE tasks SET created_at = now() - interval '1 hour' WHERE id = $1")
        .bind(chat.as_uuid())
        .execute(&f.pool)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE transcript_items SET occurred_at = now() - interval '5 minutes' WHERE task_id = $1",
    )
    .bind(chat.as_uuid())
    .execute(&f.pool)
    .await
    .unwrap();

    let (_, activity) = last_message_and_activity(&f, "DF-1-CHAT").await;

    assert!(
        Timestamp::now().duration_since(activity) < jiff::SignedDuration::from_secs(10),
        "{activity}"
    );
}

#[tokio::test]
async fn chat_views_do_not_show_a_thought_as_the_last_message() {
    use df_proto::transcript::v1::{AgentThoughtChunk, ContentBlock, event::Kind};
    let f = Fixture::new().await;
    let chat = f.chat("Thinking").await;
    f.agent_says(chat, "m1", &["The reply"]).await;
    f.event(
        chat,
        Kind::AgentThoughtChunk(AgentThoughtChunk {
            message_id: "th1".into(),
            content: Some(ContentBlock::text("maybe the cache is stale")),
        }),
    )
    .await;

    let (message, _) = last_message_and_activity(&f, "DF-1-CHAT").await;

    assert_eq!(message, "The reply");
}

#[tokio::test]
async fn chat_views_mark_a_project_with_a_chat_that_needs_you_and_count_open_chats() {
    let f = Fixture::new().await;
    let needs = f.chat("One").await;
    let archived = f.chat("Two").await;
    f.chat("Three").await;
    f.ask(needs).await;
    archive_chat(&f.pool, archived, Principal::human(UserId::new(), "Ada"))
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO projects (id, key, name, repo_url, image, base_branch)
         VALUES (gen_random_uuid(), 'DOC', 'Docs', 'https://g/d.git', 'img', 'main')",
    )
    .execute(&f.pool)
    .await
    .unwrap();

    let projects = list_chat_projects(&f.pool).await.unwrap();

    let facts: Vec<_> = projects
        .iter()
        .map(|p| (p.key.as_str(), p.chats, p.archived, p.needs_you))
        .collect();
    // By name: "Docs" before "Project DF".
    assert_eq!(facts, [("DOC", 0, 0, false), ("DF", 2, 1, true)]);
}

#[tokio::test]
async fn chat_views_keep_archived_chats_out_of_the_list_and_search_them() {
    let f = Fixture::new().await;
    let topic = f.chat("Plan the Helm chart release").await;
    let agent_text = f.chat("Something else").await;
    let user_text = f.chat("Third topic").await;
    f.chat("Helm chart, still open").await;
    let human = Principal::human(UserId::new(), "Ada");
    for chat in [topic, agent_text, user_text] {
        archive_chat(&f.pool, chat, human.clone()).await.unwrap();
    }
    f.agent_says(agent_text, "m1", &["Run the he", "lm upgrade."])
        .await;
    f.user_says(user_text, "Mind the HELM values").await;

    assert_eq!(f.keys(ChatFilter::Active, None).await, ["DF-4-CHAT"]);
    assert_eq!(
        f.keys(ChatFilter::Archived, None).await,
        ["DF-3-CHAT", "DF-2-CHAT", "DF-1-CHAT"]
    );
    // Topic, agent text split over chunks and text of the board member all count.
    let found = f.keys(ChatFilter::Archived, Some("helm")).await;
    assert_eq!(found.len(), 3, "{found:?}");
    assert_eq!(
        f.keys(ChatFilter::Archived, Some("upgrade")).await,
        ["DF-2-CHAT"]
    );
    assert_eq!(
        f.keys(ChatFilter::Archived, Some("GRACE")).await.len(),
        3,
        "persona"
    );
    assert!(
        f.keys(ChatFilter::Archived, Some("100%")).await.is_empty(),
        "wildcards are literal"
    );
}

#[tokio::test]
async fn chat_views_find_the_project_of_the_chat_active_last() {
    let f = Fixture::new().await;
    assert_eq!(latest_chat_project(&f.pool).await.unwrap(), None);
    f.chat("Hello").await;
    sqlx::query(
        "INSERT INTO projects (id, key, name, repo_url, image, base_branch)
         VALUES (gen_random_uuid(), 'WEB', 'Web', 'https://g/w.git', 'img', 'main')",
    )
    .execute(&f.pool)
    .await
    .unwrap();
    let web: Uuid = sqlx::query_scalar("SELECT id FROM projects WHERE key = 'WEB'")
        .fetch_one(&f.pool)
        .await
        .unwrap();
    create_chat(
        &f.pool,
        NewChat {
            project_id: ProjectId::from_uuid(web),
            persona_id: f.persona_id,
            author: Principal::human(UserId::new(), "Ada"),
            text: "Later".into(),
        },
    )
    .await
    .unwrap();

    assert_eq!(
        latest_chat_project(&f.pool).await.unwrap().as_deref(),
        Some("WEB")
    );
}

#[test]
fn like_patterns_escape_wildcards() {
    assert_eq!(like_pattern("100%_a\\b"), "%100\\%\\_a\\\\b%");
}

/// Archives and deletes the chat (`task-retention` 7.5): a deletable chat is archived and has no
/// active run.
async fn delete_chat(f: &Fixture, chat: TaskId) {
    archive_chat(&f.pool, chat, Principal::human(UserId::new(), "Ada"))
        .await
        .unwrap();
    let key: String = sqlx::query_scalar("SELECT key FROM tasks WHERE id = $1")
        .bind(chat.as_uuid())
        .fetch_one(&f.pool)
        .await
        .unwrap();
    let mut tx = f.pool.begin().await.unwrap();
    crate::task_retention::delete_task(
        &mut tx,
        &key.parse().unwrap(),
        &Principal::human(UserId::new(), "Ada"),
        crate::task_retention::DeletePolicy::Manual,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
}

// A deleted chat is left out of the chat list and the archive and listed under "Deleted" with
// its deletion date (`task-retention` 7.5).
#[tokio::test]
async fn a_deleted_chat_is_listed_only_under_deleted() {
    let f = Fixture::new().await;
    f.chat("Live").await;
    let archived = f.chat("Archived").await;
    archive_chat(&f.pool, archived, Principal::human(UserId::new(), "Ada"))
        .await
        .unwrap();
    let deleted = f.chat("Deleted").await;
    delete_chat(&f, deleted).await;

    assert_eq!(f.keys(ChatFilter::Active, None).await, ["DF-1-CHAT"]);
    assert_eq!(f.keys(ChatFilter::Archived, None).await, ["DF-2-CHAT"]);
    let listed = list_chats(&f.pool, "DF", ChatFilter::Deleted, None)
        .await
        .unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].key, "DF-3-CHAT");
    assert!(listed[0].deleted_at.is_some(), "the deletion date is read");
    assert!(listed[0].archived_at.is_some(), "it was archived");
}

// The project counts leave out deleted chats and count them as deleted.
#[tokio::test]
async fn the_project_counts_exclude_deleted_chats() {
    let f = Fixture::new().await;
    f.chat("Live").await;
    let archived = f.chat("Archived").await;
    archive_chat(&f.pool, archived, Principal::human(UserId::new(), "Ada"))
        .await
        .unwrap();
    let deleted = f.chat("Deleted").await;
    delete_chat(&f, deleted).await;

    let projects = list_chat_projects(&f.pool).await.unwrap();
    let df = projects.iter().find(|p| p.key == "DF").unwrap();
    assert_eq!(df.chats, 1, "{df:?}");
    assert_eq!(df.archived, 1, "{df:?}");
    assert_eq!(df.deleted, 1, "{df:?}");
}

// A deleted chat is not the project of the chat active last.
#[tokio::test]
async fn a_deleted_chat_is_not_the_latest_active_chat() {
    let f = Fixture::new().await;
    let deleted = f.chat("Deleted").await;
    delete_chat(&f, deleted).await;

    assert_eq!(latest_chat_project(&f.pool).await.unwrap(), None);
}

// Spec "Manual delete": the content of a deleted chat is no longer served, also before the
// purge — the Deleted search matches the topic and the persona, never the transcript text.
#[tokio::test]
async fn the_deleted_search_matches_the_topic_and_persona_but_never_the_transcript() {
    let f = Fixture::new().await;
    let deleted = f.chat("unrelated opener").await;
    f.user_says(deleted, "xylophone lessons").await;
    sqlx::query("UPDATE tasks SET title = 'Release plan' WHERE id = $1")
        .bind(deleted.as_uuid())
        .execute(&f.pool)
        .await
        .unwrap();
    delete_chat(&f, deleted).await;
    // The transcript still holds the term (the purge has not run).
    let items: i64 = sqlx::query_scalar("SELECT count(*) FROM transcript_items WHERE task_id = $1")
        .bind(deleted.as_uuid())
        .fetch_one(&f.pool)
        .await
        .unwrap();
    assert!(items > 0, "the transcript is not purged yet");

    assert!(
        f.keys(ChatFilter::Deleted, Some("xylophone"))
            .await
            .is_empty(),
        "the transcript text of a deleted chat is never searched"
    );
    assert_eq!(
        f.keys(ChatFilter::Deleted, Some("Release plan")).await,
        ["DF-1-CHAT"],
        "the topic matches"
    );
    assert_eq!(
        f.keys(ChatFilter::Deleted, Some("Grace")).await,
        ["DF-1-CHAT"],
        "the persona matches"
    );
}
