//! Tests of the transcript writes of the control plane (container-backed).

use df_core::RunOutcome;
use df_proto::transcript::v1::{
    ArtifactKind, ArtifactWritten, BranchPushed, FactoryActivity, ForgeActivity, PushVerdict,
    ToolCallStatus, event::Kind, factory_activity, forge_activity,
};
use serde_json::Value;
use sqlx::PgPool;
use uuid::Uuid;

use super::*;
use crate::blobs::TranscriptBlobs;
use crate::tasks::tests::seed_project_and_persona;

mod continuation_range;

/// Seeds a project, persona and task; returns the task and a function-local run factory input.
async fn seed_task(pool: &PgPool) -> TaskId {
    let (project, persona, task) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    sqlx::query(
        "INSERT INTO projects (id, key, name, repo_url, image, base_branch)
         VALUES ($1, 'DF', 'DF', 'https://forge.example.test/o/r.git', 'img', 'main')",
    )
    .bind(project)
    .execute(pool)
    .await
    .unwrap();
    crate::model_providers::tests::seed_provider(pool).await;
    sqlx::query(
        "INSERT INTO personas (id, display_name, handle, commit_email, system_prompt, harness, model, model_provider_id) VALUES ($1, 'Linus', 'linus', 'linus@example.org', '', 'claude-code', 'test-model', (SELECT id FROM model_providers LIMIT 1))",
    )
    .bind(persona)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO tasks (id, project_id, number, key, title, title_source, persona_id, created_by)
         VALUES ($1, $2, 1, 'DF-1', 't', 'user', $3, '{\"kind\":\"system\",\"reason\":\"test\"}')",
    )
    .bind(task)
    .bind(project)
    .bind(persona)
    .execute(pool)
    .await
    .unwrap();
    TaskId::from_uuid(task)
}

async fn seed_run(pool: &PgPool, task: TaskId, number: i32) -> RunId {
    let run = Uuid::now_v7();
    sqlx::query("INSERT INTO runs (id, task_id, number) VALUES ($1, $2, $3)")
        .bind(run)
        .bind(task.as_uuid())
        .bind(number)
        .execute(pool)
        .await
        .unwrap();
    RunId::from_uuid(run)
}

fn pushed() -> Event {
    forge_event(ForgeActivity {
        kind: Some(forge_activity::Kind::BranchPushed(BranchPushed {
            r#ref: "refs/heads/factory/task/DF-1".into(),
            old_sha: "0".repeat(40),
            new_sha: "a".repeat(40),
            verdict: PushVerdict::Accepted.into(),
            reason: String::new(),
        })),
    })
}

/// One control-plane event in its own writer, published at once.
async fn append_control_event(
    tx: &mut Transaction<'_, Postgres>,
    lock: &RunTaskLock,
    source_key: &str,
    event: &Event,
) -> Result<Option<i64>, DbError> {
    let mut writer = ItemWriter::new(lock);
    let id = writer.append_control(tx, source_key, event).await?;
    writer.finish(tx).await?;
    Ok(id)
}

async fn count(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM transcript_items")
        .fetch_one(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn transcript_row_needs_exactly_one_of_seq_and_source_key() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let task = seed_task(&pool).await;
    let run = seed_run(&pool, task, 1).await;
    let insert = |seq: Option<i64>, key: Option<&'static str>| {
        let pool = pool.clone();
        async move {
            sqlx::query(
                "INSERT INTO transcript_items (task_id, run_id, revision, first_seq, source_key,
                     schema_version, occurred_at, updated_at, kind, state, payload)
                 VALUES ($1, $2, nextval('transcript_item_revisions'), $3, $4, 1, now(), now(),
                         'notice', 'complete', '{}')",
            )
            .bind(task.as_uuid())
            .bind(run.as_uuid())
            .bind(seq)
            .bind(key)
            .execute(&pool)
            .await
        }
    };

    assert!(insert(Some(1), None).await.is_ok());
    assert!(insert(None, Some("k")).await.is_ok());
    assert!(insert(Some(2), Some("k2")).await.is_err(), "both set");
    assert!(insert(None, None).await.is_err(), "neither set");
    assert!(insert(None, Some("k")).await.is_err(), "duplicate key");
}

#[tokio::test]
async fn control_event_is_stored_once_per_source_key_as_forge_activity() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let task = seed_task(&pool).await;
    let run = seed_run(&pool, task, 1).await;

    let mut tx = pool.begin().await.unwrap();
    let lock = lock_run_and_task(&mut tx, run, task).await.unwrap();
    let first = append_control_event(&mut tx, &lock, "push:1", &pushed())
        .await
        .unwrap();
    let again = append_control_event(&mut tx, &lock, "push:1", &pushed())
        .await
        .unwrap();
    tx.commit().await.unwrap();

    assert!(first.is_some());
    assert_eq!(again, None);
    assert_eq!(count(&pool).await, 1);
    let (kind, key, seq, payload): (String, Option<String>, Option<i64>, Value) =
        sqlx::query_as("SELECT kind, source_key, first_seq, payload FROM transcript_items")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        (kind.as_str(), key.as_deref(), seq),
        ("forge_activity", Some("push:1"), None)
    );
    let stored: Item = serde_json::from_value(payload).unwrap();
    assert!(matches!(stored.kind, Some(item::Kind::ForgeActivity(_))));
}

#[tokio::test]
async fn control_event_publishes_its_id_only_when_inserted() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let task = seed_task(&pool).await;
    let run = seed_run(&pool, task, 1).await;
    let mut listener = sqlx::postgres::PgListener::connect_with(&pool)
        .await
        .unwrap();
    listener
        .listen(crate::notify::CHANNEL_TRANSCRIPT_ITEM)
        .await
        .unwrap();

    let mut tx = pool.begin().await.unwrap();
    let lock = lock_run_and_task(&mut tx, run, task).await.unwrap();
    append_control_event(&mut tx, &lock, "push:1", &pushed())
        .await
        .unwrap()
        .unwrap();
    tx.commit().await.unwrap();
    let revision: i64 = sqlx::query_scalar("SELECT revision FROM transcript_items")
        .fetch_one(&pool)
        .await
        .unwrap();
    let mut tx = pool.begin().await.unwrap();
    let lock = lock_run_and_task(&mut tx, run, task).await.unwrap();
    append_control_event(&mut tx, &lock, "push:1", &pushed())
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let first = listener.recv().await.unwrap();
    let payload: Value = serde_json::from_str(first.payload()).unwrap();
    assert_eq!(payload["revision"], revision);
    // The duplicate published nothing: the next notification is a marker we publish ourselves.
    sqlx::query("SELECT pg_notify($1, 'marker')")
        .bind(crate::notify::CHANNEL_TRANSCRIPT_ITEM)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(listener.recv().await.unwrap().payload(), "marker");
}

#[tokio::test]
async fn control_event_waits_for_the_task_lock_so_ids_become_visible_in_order() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let task = seed_task(&pool).await;
    let run = seed_run(&pool, task, 1).await;

    let mut blocker = pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM tasks WHERE id = $1 FOR UPDATE")
        .bind(task.as_uuid())
        .execute(&mut *blocker)
        .await
        .unwrap();
    let writer = {
        let pool = pool.clone();
        tokio::spawn(async move {
            let mut tx = pool.begin().await.unwrap();
            let lock = lock_run_and_task(&mut tx, run, task).await.unwrap();
            let id = append_control_event(&mut tx, &lock, "push:1", &pushed())
                .await
                .unwrap();
            tx.commit().await.unwrap();
            id
        })
    };
    df_test_postgres::wait_for_lock_wait(&pool).await;
    assert_eq!(count(&pool).await, 0);
    blocker.commit().await.unwrap();

    assert!(writer.await.unwrap().is_some());
    assert_eq!(count(&pool).await, 1);
}

fn artifact_written() -> Event {
    factory_event(FactoryActivity {
        kind: Some(factory_activity::Kind::ArtifactWritten(ArtifactWritten {
            name: "findings.md".into(),
            kind: ArtifactKind::Text.into(),
            mime_type: "text/markdown".into(),
            size: 12,
        })),
    })
}

#[tokio::test]
async fn factory_activity_is_stored_once_per_source_key_and_published() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let task = seed_task(&pool).await;
    let run = seed_run(&pool, task, 1).await;

    let mut tx = pool.begin().await.unwrap();
    let lock = lock_run_and_task(&mut tx, run, task).await.unwrap();
    let first = append_control_event(&mut tx, &lock, "artifact:1", &artifact_written())
        .await
        .unwrap();
    let again = append_control_event(&mut tx, &lock, "artifact:1", &artifact_written())
        .await
        .unwrap();
    tx.commit().await.unwrap();

    assert!(first.is_some());
    assert_eq!(again, None);
    let (kind, key, payload): (String, Option<String>, Value) =
        sqlx::query_as("SELECT kind, source_key, payload FROM transcript_items")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        (kind.as_str(), key.as_deref()),
        ("factory_activity", Some("artifact:1"))
    );
    let stored: Item = serde_json::from_value(payload).unwrap();
    assert!(matches!(stored.kind, Some(item::Kind::FactoryActivity(_))));
}

#[tokio::test]
async fn a_control_plane_item_is_stored_for_a_run_that_has_ended() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let task = seed_task(&pool).await;
    let run = seed_run(&pool, task, 1).await;
    sqlx::query("UPDATE runs SET state = 'failed' WHERE id = $1")
        .bind(run.as_uuid())
        .execute(&pool)
        .await
        .unwrap();

    let mut tx = pool.begin().await.unwrap();
    let lock = lock_run_and_task(&mut tx, run, task).await.unwrap();
    let id = append_control_event(&mut tx, &lock, "pr-opened:1", &pushed())
        .await
        .unwrap();
    tx.commit().await.unwrap();

    assert!(id.is_some());
    assert_eq!(count(&pool).await, 1);
}

#[tokio::test]
async fn a_nul_in_a_control_plane_item_is_stored_as_the_replacement_character() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let task = seed_task(&pool).await;
    let run = seed_run(&pool, task, 1).await;
    // The artifact table refuses such a name; the item writer must not fail on one that gets
    // past the checks of another caller.
    let event = factory_event(FactoryActivity {
        kind: Some(factory_activity::Kind::ArtifactWritten(ArtifactWritten {
            name: "fin\0dings.md".into(),
            kind: ArtifactKind::Text.into(),
            mime_type: "text/markdown".into(),
            size: 12,
        })),
    });

    let mut tx = pool.begin().await.unwrap();
    let lock = lock_run_and_task(&mut tx, run, task).await.unwrap();
    append_control_event(&mut tx, &lock, "artifact:1", &event)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let name: String = sqlx::query_scalar(
        "SELECT payload #>> '{factoryActivity,artifactWritten,name}' FROM transcript_items",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(name, "fin\u{FFFD}dings.md");
}

#[tokio::test]
async fn control_event_of_another_kind_is_refused() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let task = seed_task(&pool).await;
    let run = seed_run(&pool, task, 1).await;
    let event = Event {
        kind: Some(Kind::TurnStarted(
            df_proto::transcript::v1::TurnStarted::default(),
        )),
        ..Default::default()
    };

    let mut tx = pool.begin().await.unwrap();
    let lock = lock_run_and_task(&mut tx, run, task).await.unwrap();
    let refused = append_control_event(&mut tx, &lock, "x", &event).await;

    assert!(matches!(refused, Err(DbError::InvalidData(_))));
}

/// A task with its undelivered assignment prompt and a first run.
struct Fixture {
    pool: PgPool,
    task: TaskId,
    prompt: df_core::PromptId,
    run: RunId,
}

impl Fixture {
    async fn new() -> Self {
        let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
        let (project_id, persona_id) =
            seed_project_and_persona(&pool, &"DF".parse().unwrap(), "Linus")
                .await
                .unwrap();
        let (task, prompt) = create_task_of(&pool, project_id, persona_id, "Mine").await;
        let run = seed_run(&pool, task, 1).await;
        Self {
            pool,
            task,
            prompt,
            run,
        }
    }

    async fn other_task(&self) -> (TaskId, df_core::PromptId) {
        let row: (Uuid, Uuid) = sqlx::query_as("SELECT project_id, persona_id FROM tasks LIMIT 1")
            .fetch_one(&self.pool)
            .await
            .unwrap();
        create_task_of(
            &self.pool,
            df_core::ProjectId::from_uuid(row.0),
            df_core::PersonaId::from_uuid(row.1),
            "Other",
        )
        .await
    }

    async fn prepared(&self, seq: u64, kind: Kind) -> PreparedEvent {
        let event = Event {
            schema_version: 1,
            kind: Some(kind),
            ..Default::default()
        };
        prepare(
            &TranscriptBlobs::new(self.pool.clone()),
            self.task,
            seq,
            event,
        )
        .await
        .unwrap()
    }

    /// Appends `events` (runtime) of `run` in one transaction with one writer and finishes it.
    async fn append_runtime(&self, run: RunId, events: &[PreparedEvent]) -> Vec<Option<i64>> {
        let mut tx = self.pool.begin().await.unwrap();
        let lock = lock_run_and_task(&mut tx, run, self.task).await.unwrap();
        let mut writer = ItemWriter::new(&lock);
        let mut ids = Vec::new();
        for event in events {
            ids.push(writer.append_runtime(&mut tx, event).await.unwrap());
        }
        writer.finish(&mut tx).await.unwrap();
        tx.commit().await.unwrap();
        ids
    }

    async fn undelivered(&self, task: TaskId) -> usize {
        crate::list_undelivered_messages(&self.pool, task)
            .await
            .unwrap()
            .len()
    }
}

async fn create_task_of(
    pool: &PgPool,
    project_id: df_core::ProjectId,
    persona_id: df_core::PersonaId,
    title: &str,
) -> (TaskId, df_core::PromptId) {
    let (task, message) = crate::create_task(
        pool,
        crate::NewTask {
            project_id,
            persona_id,
            title: Some(title.into()),
            description: String::new(),
            issue_number: None,
            created_by: df_core::Principal::system("test"),
            parent_id: None,
            depends_on: Vec::new(),
        },
    )
    .await
    .unwrap();
    (task.id, message.id)
}

fn chunk(text: &str) -> Kind {
    Kind::AgentMessageChunk(df_proto::transcript::v1::AgentMessageChunk {
        message_id: "m".into(),
        content: Some(df_proto::transcript::v1::ContentBlock::text(text)),
    })
}

fn thought_chunk(text: &str) -> Kind {
    Kind::AgentThoughtChunk(df_proto::transcript::v1::AgentThoughtChunk {
        message_id: "m".into(),
        content: Some(df_proto::transcript::v1::ContentBlock::text(text)),
    })
}

fn user_message(prompt: df_core::PromptId) -> Kind {
    Kind::UserMessage(df_proto::transcript::v1::UserMessage {
        prompt_id: prompt.to_string(),
        author: None,
        content: Vec::new(),
    })
}

#[tokio::test]
async fn runtime_events_are_stored_once_per_run_and_seq_and_ids_increase_across_runs() {
    let f = Fixture::new().await;
    sqlx::query("UPDATE runs SET state = 'succeeded' WHERE id = $1")
        .bind(f.run.as_uuid())
        .execute(&f.pool)
        .await
        .unwrap();
    let run2 = seed_run(&f.pool, f.task, 2).await;

    let first = f.prepared(1, notice("a")).await;
    let ids = f.append_runtime(f.run, &[first.clone(), first]).await;
    let later = f
        .append_runtime(run2, &[f.prepared(1, notice("b")).await])
        .await;

    assert!(ids[0].is_some());
    assert_eq!(ids[1], None);
    assert!(later[0].unwrap() > ids[0].unwrap());
    assert_eq!(count(&f.pool).await, 2);
}

fn notice(message: &str) -> Kind {
    Kind::Notice(Notice {
        level: NoticeLevel::Info.into(),
        code: "test".into(),
        message: message.into(),
    })
}

/// The kind, state and text of the items of the task, in id order.
async fn items_of(pool: &PgPool) -> Vec<(String, String, Option<String>)> {
    sqlx::query_as("SELECT kind, state, text FROM transcript_items ORDER BY id")
        .fetch_all(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_nul_in_the_text_of_a_runtime_event_is_stored_as_the_replacement_character() {
    let f = Fixture::new().await;

    testing::store_event(&f.pool, f.task, f.run, 1, event_of(chunk("a\0b")))
        .await
        .unwrap();

    let (payload, text): (Value, Option<String>) =
        sqlx::query_as("SELECT payload, text FROM transcript_items")
            .fetch_one(&f.pool)
            .await
            .unwrap();
    assert_eq!(
        payload["agentMessage"]["content"][0]["text"]["text"],
        "a\u{FFFD}b"
    );
    assert_eq!(text.as_deref(), Some("a\u{FFFD}b"));
}

fn event_of(kind: Kind) -> Event {
    Event {
        schema_version: 1,
        turn_id: "t1".into(),
        kind: Some(kind),
        ..Default::default()
    }
}

#[tokio::test]
async fn a_message_streamed_in_chunks_is_one_item_with_the_joined_text() {
    let f = Fixture::new().await;

    for (seq, text) in [(1, "the RB"), (2, "E failure"), (3, "!")] {
        testing::store_event(&f.pool, f.task, f.run, seq, event_of(chunk(text)))
            .await
            .unwrap();
    }

    assert_eq!(
        items_of(&f.pool).await,
        [(
            "agent_message".into(),
            "streaming".into(),
            Some("the RBE failure!".into())
        )]
    );
}

#[tokio::test]
async fn a_duplicate_chunk_adds_its_text_once() {
    let f = Fixture::new().await;

    for seq in [1, 2, 2] {
        testing::store_event(&f.pool, f.task, f.run, seq, event_of(chunk("ha")))
            .await
            .unwrap();
    }

    assert_eq!(items_of(&f.pool).await[0].2.as_deref(), Some("haha"));
}

/// The `created_revision` and `revision` of the item `id`.
async fn revisions_of(pool: &PgPool, id: i64) -> (i64, i64) {
    sqlx::query_as("SELECT created_revision, revision FROM transcript_items WHERE id = $1")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_message_that_starts_blank_moves_its_created_revision_to_the_write_with_text() {
    let f = Fixture::new().await;
    let id = testing::store_event(&f.pool, f.task, f.run, 1, event_of(chunk("\n\n")))
        .await
        .unwrap()
        .unwrap();
    let (created, revision) = revisions_of(&f.pool, id).await;
    assert_eq!(created, revision, "created blank, not yet shown anywhere");

    // The write that first holds text which is not whitespace is the one a reconnecting page
    // has not seen: from it on the page shows the message (D10).
    testing::store_event(&f.pool, f.task, f.run, 2, event_of(chunk("Hi")))
        .await
        .unwrap();
    let (created, revision) = revisions_of(&f.pool, id).await;
    assert_eq!(
        created, revision,
        "the write with text is the one that shows it"
    );

    // A later write keeps the created revision: a page that has seen it morphs the message.
    testing::store_event(&f.pool, f.task, f.run, 3, event_of(chunk(" there")))
        .await
        .unwrap();
    let (created_again, revision_again) = revisions_of(&f.pool, id).await;
    assert_eq!(created_again, created);
    assert!(revision_again > revision);
}

#[tokio::test]
async fn a_message_with_text_from_its_first_chunk_keeps_its_insert_revision() {
    let f = Fixture::new().await;
    let id = testing::store_event(&f.pool, f.task, f.run, 1, event_of(chunk("Hi")))
        .await
        .unwrap()
        .unwrap();
    let (created, _) = revisions_of(&f.pool, id).await;

    testing::store_event(&f.pool, f.task, f.run, 2, event_of(chunk(" there")))
        .await
        .unwrap();
    let (created_again, revision) = revisions_of(&f.pool, id).await;
    assert_eq!(
        created_again, created,
        "the page had the element from the insert on, so nothing moves"
    );
    assert!(revision > created);
}

#[tokio::test]
async fn a_thought_keeps_its_insert_created_revision_when_a_write_gives_it_text() {
    let f = Fixture::new().await;
    let id = testing::store_event(&f.pool, f.task, f.run, 1, event_of(thought_chunk("\n\n")))
        .await
        .unwrap()
        .unwrap();
    let (created, _) = revisions_of(&f.pool, id).await;

    testing::store_event(&f.pool, f.task, f.run, 2, event_of(thought_chunk("Hi")))
        .await
        .unwrap();
    let (created_again, revision) = revisions_of(&f.pool, id).await;
    assert_eq!(
        created_again, created,
        "only an agent message moves its created revision (D10)"
    );
    assert!(revision > created);
}

#[tokio::test]
async fn text_that_resumes_after_a_tool_call_is_a_second_message_item() {
    let f = Fixture::new().await;
    let call = Kind::ToolCall(ToolCall {
        tool_call_id: "c1".into(),
        title: "cargo test".into(),
        ..Default::default()
    });

    for (seq, kind) in [(1, chunk("before")), (2, call), (3, chunk("after"))] {
        testing::store_event(&f.pool, f.task, f.run, seq, event_of(kind))
            .await
            .unwrap();
    }

    let kinds: Vec<_> = items_of(&f.pool)
        .await
        .into_iter()
        .map(|(kind, state, _)| (kind, state))
        .collect();
    assert_eq!(
        kinds,
        [
            ("agent_message".into(), "complete".into()),
            ("tool_call".into(), "streaming".into()),
            ("agent_message".into(), "streaming".into()),
        ]
    );
}

#[tokio::test]
async fn tool_call_updates_merge_into_one_item_with_a_new_revision_each() {
    let f = Fixture::new().await;
    let update = |status: ToolCallStatus| {
        Kind::ToolCallUpdate(df_proto::transcript::v1::ToolCallUpdate {
            tool_call_id: "c1".into(),
            status: Some(status.into()),
            raw_output_json: Some("{\"ok\":false}".into()),
            ..Default::default()
        })
    };
    let call = Kind::ToolCall(ToolCall {
        tool_call_id: "c1".into(),
        title: "cargo test".into(),
        status: ToolCallStatus::Pending.into(),
        ..Default::default()
    });
    let mut revisions = Vec::new();

    for (seq, kind) in [
        (1, call),
        (2, update(ToolCallStatus::InProgress)),
        (3, update(ToolCallStatus::Failed)),
    ] {
        testing::store_event(&f.pool, f.task, f.run, seq, event_of(kind))
            .await
            .unwrap();
        revisions.push(
            sqlx::query_scalar::<_, i64>("SELECT revision FROM transcript_items")
                .fetch_one(&f.pool)
                .await
                .unwrap(),
        );
    }

    assert!(revisions.windows(2).all(|w| w[0] < w[1]), "{revisions:?}");
    let (state, payload): (String, Value) =
        sqlx::query_as("SELECT state, payload FROM transcript_items")
            .fetch_one(&f.pool)
            .await
            .unwrap();
    assert_eq!(state, "complete");
    assert_eq!(payload["toolCall"]["status"], "TOOL_CALL_STATUS_FAILED");
    assert_eq!(payload["toolCall"]["title"], "cargo test");
    assert_eq!(payload["toolCall"]["rawOutputJson"], "{\"ok\":false}");
}

#[tokio::test]
async fn an_update_before_its_call_creates_the_tool_call_item() {
    let f = Fixture::new().await;
    let update = Kind::ToolCallUpdate(df_proto::transcript::v1::ToolCallUpdate {
        tool_call_id: "t1".into(),
        title: Some("late".into()),
        ..Default::default()
    });

    testing::store_event(&f.pool, f.task, f.run, 1, event_of(update))
        .await
        .unwrap();

    let payload: Value = sqlx::query_scalar("SELECT payload FROM transcript_items")
        .fetch_one(&f.pool)
        .await
        .unwrap();
    assert_eq!(payload["toolCall"]["toolCallId"], "t1");
    assert_eq!(payload["toolCall"]["title"], "late");
}

#[tokio::test]
async fn a_control_plane_item_gets_an_id_after_the_message_that_streams() {
    let f = Fixture::new().await;
    testing::store_event(&f.pool, f.task, f.run, 1, event_of(chunk("hi")))
        .await
        .unwrap();

    let mut tx = f.pool.begin().await.unwrap();
    let lock = lock_run_and_task(&mut tx, f.run, f.task).await.unwrap();
    append_control_event(&mut tx, &lock, "push:1", &pushed())
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let kinds: Vec<_> = items_of(&f.pool).await.into_iter().map(|i| i.0).collect();
    assert_eq!(kinds, ["agent_message", "forge_activity"]);
}

#[tokio::test]
async fn a_cancelled_turn_interrupts_the_open_message_and_tool_call() {
    let f = Fixture::new().await;
    let call = Kind::ToolCall(ToolCall {
        tool_call_id: "c1".into(),
        status: ToolCallStatus::InProgress.into(),
        ..Default::default()
    });
    let ended = Kind::TurnEnded(df_proto::transcript::v1::TurnEnded {
        stop_reason: df_proto::transcript::v1::StopReason::Cancelled.into(),
        ..Default::default()
    });
    for (seq, kind) in [(1, call), (2, chunk("partial")), (3, ended)] {
        testing::store_event(&f.pool, f.task, f.run, seq, event_of(kind))
            .await
            .unwrap();
    }

    let states: Vec<_> = items_of(&f.pool)
        .await
        .into_iter()
        .map(|i| (i.0, i.1))
        .collect();
    assert_eq!(
        states,
        [
            ("tool_call".into(), "interrupted".into()),
            ("agent_message".into(), "interrupted".into()),
            ("turn_ended".into(), "complete".into()),
        ]
    );
}

#[tokio::test]
async fn a_run_end_interrupts_open_items_and_writes_the_run_ended_notice() {
    let f = Fixture::new().await;
    testing::store_event(&f.pool, f.task, f.run, 1, event_of(chunk("cut off")))
        .await
        .unwrap();

    let mut tx = f.pool.begin().await.unwrap();
    let lock = lock_run_and_task(&mut tx, f.run, f.task).await.unwrap();
    interrupt_at_run_end(
        &mut tx,
        &lock,
        RunOutcome::SandboxLost,
        "pod df-run-3 was evicted (node shutdown)",
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let items = items_of(&f.pool).await;
    assert_eq!(items[0].1, "interrupted");
    assert_eq!(items[0].2.as_deref(), Some("cut off"));
    let message: String = sqlx::query_scalar(
        "SELECT payload #>> '{notice,message}' FROM transcript_items WHERE kind = 'notice'",
    )
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert_eq!(
        message,
        "Sandbox lost: pod df-run-3 was evicted (node shutdown)"
    );
}

#[tokio::test]
async fn a_run_end_without_open_items_writes_no_notice() {
    let f = Fixture::new().await;
    f.append_runtime(f.run, &[f.prepared(1, notice("done")).await])
        .await;

    let mut tx = f.pool.begin().await.unwrap();
    let lock = lock_run_and_task(&mut tx, f.run, f.task).await.unwrap();
    interrupt_at_run_end(&mut tx, &lock, RunOutcome::Cancelled, "")
        .await
        .unwrap();
    tx.commit().await.unwrap();

    assert_eq!(count(&f.pool).await, 1);
}

#[tokio::test]
async fn writers_of_one_task_take_their_revisions_in_commit_order() {
    let f = Fixture::new().await;
    testing::store_event(&f.pool, f.task, f.run, 1, event_of(chunk("hi")))
        .await
        .unwrap();
    let mut control = f.pool.begin().await.unwrap();
    let lock = lock_run_and_task(&mut control, f.run, f.task)
        .await
        .unwrap();
    append_control_event(&mut control, &lock, "push:1", &pushed())
        .await
        .unwrap();
    let after_control: i64 = sqlx::query_scalar("SELECT last_value FROM transcript_item_revisions")
        .fetch_one(&mut *control)
        .await
        .unwrap();
    let draft = {
        let (pool, task, run) = (f.pool.clone(), f.task, f.run);
        tokio::spawn(async move {
            testing::store_event(&pool, task, run, 2, event_of(chunk(" more")))
                .await
                .unwrap();
        })
    };
    df_test_postgres::wait_for_lock_wait(&f.pool).await;
    let while_blocked: i64 = sqlx::query_scalar("SELECT last_value FROM transcript_item_revisions")
        .fetch_one(&f.pool)
        .await
        .unwrap();
    control.commit().await.unwrap();
    draft.await.unwrap();

    assert_eq!(
        while_blocked, after_control,
        "the draft took no revision yet"
    );
    let revisions: Vec<i64> =
        sqlx::query_scalar("SELECT revision FROM transcript_items ORDER BY id")
            .fetch_all(&f.pool)
            .await
            .unwrap();
    assert!(revisions[0] > after_control, "the draft update came last");
}

#[tokio::test]
async fn the_run_end_takes_its_revisions_after_a_control_plane_item_of_the_same_task() {
    let f = Fixture::new().await;
    testing::store_event(&f.pool, f.task, f.run, 1, event_of(chunk("cut off")))
        .await
        .unwrap();
    let mut control = f.pool.begin().await.unwrap();
    let lock = lock_run_and_task(&mut control, f.run, f.task)
        .await
        .unwrap();
    append_control_event(&mut control, &lock, "push:1", &pushed())
        .await
        .unwrap();
    let after_control: i64 = sqlx::query_scalar("SELECT last_value FROM transcript_item_revisions")
        .fetch_one(&mut *control)
        .await
        .unwrap();
    let run_end = {
        let (pool, task, run) = (f.pool.clone(), f.task, f.run);
        tokio::spawn(async move {
            let mut tx = pool.begin().await.unwrap();
            let lock = lock_run_and_task(&mut tx, run, task).await.unwrap();
            interrupt_at_run_end(&mut tx, &lock, RunOutcome::SandboxLost, "evicted")
                .await
                .unwrap();
            tx.commit().await.unwrap();
        })
    };
    df_test_postgres::wait_for_lock_wait(&f.pool).await;
    let while_blocked: i64 = sqlx::query_scalar("SELECT last_value FROM transcript_item_revisions")
        .fetch_one(&f.pool)
        .await
        .unwrap();
    control.commit().await.unwrap();
    run_end.await.unwrap();

    assert_eq!(
        while_blocked, after_control,
        "the run end took no revision yet"
    );
    let revisions: Vec<(String, i64)> =
        sqlx::query_as("SELECT kind, revision FROM transcript_items ORDER BY id")
            .fetch_all(&f.pool)
            .await
            .unwrap();
    let revision_of = |kind: &str| revisions.iter().find(|(k, _)| k == kind).unwrap().1;
    assert!(
        revision_of("agent_message") > after_control,
        "the interrupted message came last"
    );
    assert!(revision_of("notice") > revision_of("forge_activity"));
}

#[tokio::test]
async fn a_stored_user_message_marks_its_queued_prompt_delivered() {
    let f = Fixture::new().await;

    f.append_runtime(f.run, &[f.prepared(1, user_message(f.prompt)).await])
        .await;

    assert_eq!(f.undelivered(f.task).await, 0);
    let delivered_by: Option<Uuid> =
        sqlx::query_scalar("SELECT delivered_run_id FROM task_messages WHERE id = $1")
            .bind(f.prompt.as_uuid())
            .fetch_one(&f.pool)
            .await
            .unwrap();
    assert_eq!(delivered_by, Some(f.run.as_uuid()));
}

/// Queues a webhook message for `f.task` and returns its prompt id.
async fn queue_review(f: &Fixture) -> df_core::PromptId {
    let event = df_core::webhooks::WebhookEvent::ReviewSubmitted {
        number: 12,
        head: "factory/task/DF-1".into(),
        actor: "alice".into(),
        verdict: df_core::seams::ReviewVerdict::ChangesRequested,
    };
    let mut tx = f.pool.begin().await.unwrap();
    assert!(
        crate::webhooks::queue_event_tx(&mut tx, f.task, &event)
            .await
            .unwrap()
    );
    tx.commit().await.unwrap();
    crate::list_undelivered_messages(&f.pool, f.task)
        .await
        .unwrap()
        .last()
        .unwrap()
        .id
}

async fn webhook_event_keys(pool: &PgPool) -> Vec<String> {
    sqlx::query_scalar("SELECT source_key FROM transcript_items WHERE source_key LIKE 'webhook:%'")
        .fetch_all(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn delivering_a_webhook_message_appends_one_webhook_event() {
    let f = Fixture::new().await;
    let prompt = queue_review(&f).await;

    f.append_runtime(f.run, &[f.prepared(1, user_message(prompt)).await])
        .await;

    assert_eq!(
        webhook_event_keys(&f.pool).await,
        [format!("webhook:{prompt}")]
    );
    let (payload, run): (Value, Uuid) = sqlx::query_as(
        "SELECT payload, run_id FROM transcript_items WHERE kind = 'forge_activity'",
    )
    .fetch_one(&f.pool)
    .await
    .unwrap();
    let review = &payload["forgeActivity"]["webhookReceived"]["reviewSubmitted"];
    assert_eq!(review["actor"], "alice", "{payload}");
    assert_eq!(
        review["verdict"],
        "WEBHOOK_REVIEW_VERDICT_CHANGES_REQUESTED"
    );
    // 64-bit numbers are JSON strings in the proto JSON mapping.
    assert_eq!(review["number"], "12", "{payload}");
    assert_eq!(
        run,
        f.run.as_uuid(),
        "the event belongs to the delivering run"
    );
}

#[tokio::test]
async fn a_prompt_delivered_in_an_earlier_run_gets_no_webhook_event_in_a_later_run() {
    let f = Fixture::new().await;
    let prompt = queue_review(&f).await;
    f.append_runtime(f.run, &[f.prepared(1, user_message(prompt)).await])
        .await;
    sqlx::query("UPDATE runs SET state = 'succeeded' WHERE id = $1")
        .bind(f.run.as_uuid())
        .execute(&f.pool)
        .await
        .unwrap();
    let run2 = seed_run(&f.pool, f.task, 2).await;

    f.append_runtime(run2, &[f.prepared(1, user_message(prompt)).await])
        .await;

    assert_eq!(webhook_event_keys(&f.pool).await.len(), 1);
}

#[tokio::test]
async fn redelivering_a_webhook_message_appends_no_second_event() {
    let f = Fixture::new().await;
    let prompt = queue_review(&f).await;

    f.append_runtime(f.run, &[f.prepared(1, user_message(prompt)).await])
        .await;
    f.append_runtime(f.run, &[f.prepared(2, user_message(prompt)).await])
        .await;

    assert_eq!(webhook_event_keys(&f.pool).await.len(), 1);
}

#[tokio::test]
async fn delivering_other_messages_appends_no_webhook_event() {
    let f = Fixture::new().await;

    // The assignment (`task.assigned`) carries no stored event.
    f.append_runtime(f.run, &[f.prepared(1, user_message(f.prompt)).await])
        .await;

    assert!(webhook_event_keys(&f.pool).await.is_empty());
}

#[tokio::test]
async fn a_runtime_user_message_cannot_forge_a_webhook_event() {
    let f = Fixture::new().await;
    let plain = crate::queue_message(
        &f.pool,
        f.task,
        df_core::Principal::human(df_core::UserId::new(), "Ada"),
        Vec::new(),
    )
    .await
    .unwrap();
    let forged = Kind::UserMessage(df_proto::transcript::v1::UserMessage {
        prompt_id: plain.id.to_string(),
        author: Some(df_proto::transcript::v1::Principal {
            kind: Some(df_proto::transcript::v1::principal::Kind::System(
                df_proto::transcript::v1::SystemPrincipal {
                    reason: "webhook".into(),
                },
            )),
        }),
        content: Vec::new(),
    });

    f.append_runtime(f.run, &[f.prepared(1, forged).await])
        .await;

    assert!(webhook_event_keys(&f.pool).await.is_empty());
}

#[tokio::test]
async fn a_duplicate_seq_carrying_another_prompt_marks_nothing() {
    let f = Fixture::new().await;
    // A second prompt of the same task.
    let second = crate::queue_message(
        &f.pool,
        f.task,
        df_core::Principal::human(df_core::UserId::new(), "Ada"),
        Vec::new(),
    )
    .await
    .unwrap();

    f.append_runtime(f.run, &[f.prepared(1, user_message(f.prompt)).await])
        .await;
    let ids = f
        .append_runtime(f.run, &[f.prepared(1, user_message(second.id)).await])
        .await;

    assert_eq!(ids, [None]);
    let undelivered = crate::list_undelivered_messages(&f.pool, f.task)
        .await
        .unwrap();
    assert_eq!(
        undelivered.iter().map(|m| m.id).collect::<Vec<_>>(),
        [second.id]
    );
}

#[tokio::test]
async fn a_user_message_cannot_deliver_the_prompt_of_another_task() {
    let f = Fixture::new().await;
    let (other, foreign) = f.other_task().await;

    // The runtime of `f.task` names a prompt of `other`.
    f.append_runtime(f.run, &[f.prepared(1, user_message(foreign)).await])
        .await;

    assert_eq!(f.undelivered(other).await, 1);
}

#[tokio::test]
async fn runtime_events_refuse_forge_and_factory_activity() {
    let f = Fixture::new().await;
    let forged = f
        .prepared(1, Kind::ForgeActivity(ForgeActivity::default()))
        .await;

    let mut tx = f.pool.begin().await.unwrap();
    let lock = lock_run_and_task(&mut tx, f.run, f.task).await.unwrap();
    let refused = ItemWriter::new(&lock)
        .append_runtime(&mut tx, &forged)
        .await;

    assert!(matches!(refused, Err(DbError::InvalidData(_))));
}

#[tokio::test]
async fn control_events_are_keyed_by_source_key_not_by_seq() {
    let f = Fixture::new().await;
    let mut tx = f.pool.begin().await.unwrap();
    let lock = lock_run_and_task(&mut tx, f.run, f.task).await.unwrap();
    let mut writer = ItemWriter::new(&lock);
    // The same text under the key of another event is a new event.
    let a = writer
        .append_control(&mut tx, "k1", &pushed())
        .await
        .unwrap();
    let b = writer
        .append_control(&mut tx, "k2", &pushed())
        .await
        .unwrap();
    let dup = writer
        .append_control(&mut tx, "k1", &pushed())
        .await
        .unwrap();
    writer.finish(&mut tx).await.unwrap();
    tx.commit().await.unwrap();

    assert!(a.is_some() && b.is_some());
    assert_eq!(dup, None);
}

#[tokio::test]
async fn finish_publishes_one_notification_with_the_newest_id_and_none_without_a_stored_event() {
    let f = Fixture::new().await;
    let mut listener = sqlx::postgres::PgListener::connect_with(&f.pool)
        .await
        .unwrap();
    listener
        .listen(crate::notify::CHANNEL_TRANSCRIPT_ITEM)
        .await
        .unwrap();

    let events = [
        f.prepared(1, notice("a")).await,
        f.prepared(2, notice("b")).await,
    ];
    f.append_runtime(f.run, &events).await;
    // Nothing new: both are duplicates.
    f.append_runtime(f.run, &events).await;
    sqlx::query("SELECT pg_notify($1, 'marker')")
        .bind(crate::notify::CHANNEL_TRANSCRIPT_ITEM)
        .execute(&f.pool)
        .await
        .unwrap();
    let newest: i64 = sqlx::query_scalar("SELECT max(revision) FROM transcript_items")
        .fetch_one(&f.pool)
        .await
        .unwrap();

    let first = listener.recv().await.unwrap();
    let payload: Value = serde_json::from_str(first.payload()).unwrap();
    assert_eq!(payload["revision"], newest);
    assert_eq!(listener.recv().await.unwrap().payload(), "marker");
}

#[tokio::test]
async fn the_turn_state_follows_the_last_turn_event() {
    let f = Fixture::new().await;
    assert!(!turn_open(&f.pool, f.run).await.unwrap());
    assert_eq!(last_turn_end(&f.pool, f.run).await.unwrap(), None);

    f.append_runtime(
        f.run,
        &[f.prepared(
            1,
            Kind::TurnStarted(df_proto::transcript::v1::TurnStarted::default()),
        )
        .await],
    )
    .await;
    assert!(turn_open(&f.pool, f.run).await.unwrap());
    assert_eq!(last_turn_end(&f.pool, f.run).await.unwrap(), None);

    f.append_runtime(
        f.run,
        &[f.prepared(
            2,
            Kind::TurnEnded(df_proto::transcript::v1::TurnEnded::default()),
        )
        .await],
    )
    .await;
    assert!(!turn_open(&f.pool, f.run).await.unwrap());
    assert!(last_turn_end(&f.pool, f.run).await.unwrap().is_some());
    assert_eq!(
        last_turn_event(&f.pool, f.run).await.unwrap().unwrap().0,
        KIND_TURN_ENDED
    );
}

fn execute_call(id: &str, raw_input: &str) -> Kind {
    Kind::ToolCall(ToolCall {
        tool_call_id: id.into(),
        title: "Run".into(),
        kind: df_proto::transcript::v1::ToolKind::Execute.into(),
        status: ToolCallStatus::Completed.into(),
        locations: vec![df_proto::transcript::v1::Location {
            path: "/data/repo/src/lib.rs".into(),
            line: Some(3),
        }],
        raw_input_json: raw_input.into(),
        ..Default::default()
    })
}

/// The continuation rows of the task as seen from a run that does not exist yet.
async fn continuation_rows(f: &Fixture) -> Vec<ContinuationRow> {
    let range = ContinuationRange::all_of_other_runs(RunId::new());
    continuation_range(&f.pool, f.task, range).await.unwrap()
}

#[tokio::test]
async fn the_continuation_range_returns_kind_locations_and_the_known_input_keys_cut_to_1024_characters()
 {
    let f = Fixture::new().await;
    let raw = serde_json::json!({
        "command": "c".repeat(3000),
        "file_path": "src/a.rs",
        "content": "not a known key",
    })
    .to_string();
    testing::store_event(
        &f.pool,
        f.task,
        f.run,
        1,
        event_of(execute_call("c1", &raw)),
    )
    .await
    .unwrap();

    let rows = continuation_rows(&f).await;

    let [row] = rows.as_slice() else {
        panic!("{rows:?}")
    };
    assert_eq!(row.tool_kind.as_deref(), Some("TOOL_KIND_EXECUTE"));
    assert_eq!(row.locations, ["/data/repo/src/lib.rs"]);
    let Some(RawInput::Fields(fields)) = &row.input else {
        panic!("{row:?}")
    };
    assert_eq!(fields["command"], "c".repeat(1024));
    assert_eq!(fields["file_path"], "src/a.rs");
    assert!(!fields.contains_key("content"), "{fields:?}");
}

#[tokio::test]
async fn the_continuation_range_returns_the_first_512_characters_of_a_raw_input_that_is_not_valid_json()
 {
    let f = Fixture::new().await;
    let raw = format!("{{\"command\":\"{}", "ä".repeat(2000));
    testing::store_event(
        &f.pool,
        f.task,
        f.run,
        1,
        event_of(execute_call("c1", &raw)),
    )
    .await
    .unwrap();

    let rows = continuation_rows(&f).await;

    let [row] = rows.as_slice() else {
        panic!("{rows:?}")
    };
    assert_eq!(
        row.input,
        Some(RawInput::Text(raw.chars().take(512).collect()))
    );
}

#[tokio::test]
async fn the_continuation_range_joins_a_command_given_as_an_array_with_spaces() {
    let f = Fixture::new().await;
    let raw = r#"{"command":["cargo","test","-p","df-db"]}"#;
    testing::store_event(&f.pool, f.task, f.run, 1, event_of(execute_call("c1", raw)))
        .await
        .unwrap();

    let rows = continuation_rows(&f).await;

    let Some(RawInput::Fields(fields)) = rows.first().and_then(|r| r.input.clone()) else {
        panic!("{rows:?}")
    };
    assert_eq!(fields["command"], "cargo test -p df-db");
}

#[tokio::test]
async fn the_continuation_range_returns_the_start_of_a_raw_input_without_known_keys_as_text() {
    let f = Fixture::new().await;
    testing::store_event(
        &f.pool,
        f.task,
        f.run,
        1,
        event_of(execute_call("c1", r#"{"todos":[1,2]}"#)),
    )
    .await
    .unwrap();

    let rows = continuation_rows(&f).await;

    assert_eq!(
        rows.first().and_then(|r| r.input.clone()),
        Some(RawInput::Text(r#"{"todos":[1,2]}"#.into()))
    );
}

#[tokio::test]
async fn the_continuation_range_returns_interrupted_items_with_their_state_and_never_thoughts() {
    let f = Fixture::new().await;
    let thought = Kind::AgentThoughtChunk(df_proto::transcript::v1::AgentThoughtChunk {
        message_id: "t".into(),
        content: Some(df_proto::transcript::v1::ContentBlock::text("hmm")),
    });
    let open_call = Kind::ToolCall(ToolCall {
        tool_call_id: "c1".into(),
        title: "cargo test".into(),
        status: ToolCallStatus::InProgress.into(),
        ..Default::default()
    });
    for (seq, kind) in [(1, thought), (2, open_call)] {
        testing::store_event(&f.pool, f.task, f.run, seq, event_of(kind))
            .await
            .unwrap();
    }
    let mut tx = f.pool.begin().await.unwrap();
    let lock = lock_run_and_task(&mut tx, f.run, f.task).await.unwrap();
    interrupt_at_run_end(&mut tx, &lock, RunOutcome::SandboxLost, "")
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let rows = continuation_rows(&f).await;

    let [row] = rows.as_slice() else {
        panic!("{rows:?}")
    };
    assert_eq!(row.kind, KIND_TOOL_CALL);
    assert_eq!(row.state, ItemState::Interrupted);
    assert_eq!(row.status.as_deref(), Some("TOOL_CALL_STATUS_IN_PROGRESS"));
}

fn call_with_output(id: &str, text: &str, raw_output: &str) -> Kind {
    Kind::ToolCall(ToolCall {
        tool_call_id: id.into(),
        title: id.into(),
        status: ToolCallStatus::Completed.into(),
        content: vec![ToolCallContent {
            kind: Some(df_proto::transcript::v1::tool_call_content::Kind::Content(
                df_proto::transcript::v1::ContentBlock::text(text),
            )),
        }],
        raw_output_json: raw_output.into(),
        ..Default::default()
    })
}

#[tokio::test]
async fn the_continuation_range_returns_the_output_of_the_tool_calls_of_the_last_two_turns_only() {
    let f = Fixture::new().await;
    for (seq, turn) in [(1, "t1"), (2, "t2"), (3, "t3")] {
        let mut event = event_of(call_with_output(
            &format!("c{seq}"),
            &format!("out {turn}"),
            r#"{"raw":1}"#,
        ));
        event.turn_id = turn.into();
        testing::store_event(&f.pool, f.task, f.run, seq, event)
            .await
            .unwrap();
    }
    let mut message = event_of(chunk("said in the last turn"));
    message.turn_id = "t3".into();
    testing::store_event(&f.pool, f.task, f.run, 4, message)
        .await
        .unwrap();

    let rows = continuation_rows(&f).await;

    let outputs: Vec<_> = rows
        .iter()
        .map(|row| {
            (
                row.turn_id.as_str(),
                row.output.as_ref().map(|o| o.raw.as_str()),
            )
        })
        .collect();
    assert_eq!(
        outputs,
        [
            ("t1", None),
            ("t2", Some(r#"{"raw":1}"#)),
            ("t3", Some(r#"{"raw":1}"#)),
            ("t3", None),
        ]
    );
    let Some(output) = rows.get(2).and_then(|row| row.output.as_ref()) else {
        panic!("{rows:?}")
    };
    assert!(
        format!("{:?}", output.content).contains("out t3"),
        "{output:?}"
    );
}
