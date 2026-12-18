//! Tests of the migration that folds `transcript_events` into `transcript_items`
//! (`specs/transcript-storage/spec.md`, design D12): the SQL fold must give what the Rust builder
//! gives for the same events.

use df_core::{RunId, TaskId};
use df_proto::transcript::v1::{
    AgentMessageChunk, AgentThoughtChunk, BlobData, ContentBlock, Event, ImageContent, Item,
    Notice, Plan, PlanEntry, StopReason, ToolCall, ToolCallContent, ToolCallContentList,
    ToolCallStatus, ToolCallUpdate, TurnEnded, TurnStarted, UserMessage, blob_data, content_block,
    event, tool_call_content,
};
use sqlx::PgPool;
use uuid::Uuid;

use super::items::{RunEnd, fold};
use crate::tasks::tests::seed_project_and_persona;

const MIGRATION: &str = include_str!("../../migrations/20261217000001_transcript_items.sql");

/// A database at the schema before the migration with one task and its runs 1 (ended) and 2.
async fn before_the_migration() -> (PgPool, TaskId, RunId, RunId) {
    let pool = df_test_postgres::empty_pool().await;
    let versions: Vec<_> = crate::MIGRATOR.iter().collect();
    let at = versions
        .iter()
        .position(|m| m.description.contains("transcript items"))
        .unwrap();
    crate::MIGRATOR
        .run_to(versions[at - 1].version, &pool)
        .await
        .unwrap();
    let (project, persona) = seed_project_and_persona(&pool, &"DF".parse().unwrap(), "Linus")
        .await
        .unwrap();
    let task = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO tasks (id, project_id, number, key, title, title_source, persona_id, created_by)
         VALUES ($1, $2, 1, 'DF-1', 'Flaky test', 'user', $3, '{\"kind\":\"system\",\"reason\":\"test\"}')",
    )
    .bind(task)
    .bind(project.as_uuid())
    .bind(persona.as_uuid())
    .execute(&pool)
    .await
    .unwrap();
    let mut runs = Vec::new();
    for (number, state) in [(1, "failed"), (2, "running")] {
        let run = Uuid::now_v7();
        sqlx::query("INSERT INTO runs (id, task_id, number, state) VALUES ($1, $2, $3, $4)")
            .bind(run)
            .bind(task)
            .bind(number)
            .bind(state)
            .execute(&pool)
            .await
            .unwrap();
        runs.push(RunId::from_uuid(run));
    }
    (pool, TaskId::from_uuid(task), runs[0], runs[1])
}

fn event(kind: event::Kind) -> Event {
    Event {
        schema_version: 1,
        occurred_at: None,
        turn_id: "t1".into(),
        kind: Some(kind),
    }
}

fn agent(message_id: &str, text: &str) -> Event {
    event(event::Kind::AgentMessageChunk(AgentMessageChunk {
        message_id: message_id.into(),
        content: Some(ContentBlock::text(text)),
    }))
}

fn image() -> Event {
    event(event::Kind::AgentMessageChunk(AgentMessageChunk {
        message_id: "m1".into(),
        content: Some(ContentBlock {
            kind: Some(content_block::Kind::Image(ImageContent {
                mime_type: "image/png".into(),
                data: Some(BlobData {
                    source: Some(blob_data::Source::Sha256("ab".repeat(32))),
                }),
            })),
            hidden: false,
        }),
    }))
}

fn thought(text: &str) -> Event {
    event(event::Kind::AgentThoughtChunk(AgentThoughtChunk {
        message_id: "m0".into(),
        content: Some(ContentBlock::text(text)),
    }))
}

fn call(id: &str, status: ToolCallStatus) -> Event {
    event(event::Kind::ToolCall(ToolCall {
        tool_call_id: id.into(),
        title: "cargo test".into(),
        status: status.into(),
        ..ToolCall::default()
    }))
}

fn update(id: &str, status: ToolCallStatus, content: Option<&str>) -> Event {
    event(event::Kind::ToolCallUpdate(ToolCallUpdate {
        tool_call_id: id.into(),
        status: Some(status.into()),
        content: content.map(|text| ToolCallContentList {
            items: vec![ToolCallContent {
                kind: Some(tool_call_content::Kind::Content(ContentBlock::text(text))),
            }],
        }),
        raw_output_json: (status == ToolCallStatus::Completed).then(|| "{\"ok\":true}".into()),
        ..ToolCallUpdate::default()
    }))
}

fn plan(entries: &[&str]) -> Event {
    event(event::Kind::Plan(Plan {
        entries: entries
            .iter()
            .map(|content| PlanEntry {
                content: (*content).into(),
                ..PlanEntry::default()
            })
            .collect(),
    }))
}

/// What the runtime sent in run 1 (ended without a last `TurnEnded`).
fn ended_run_events() -> Vec<(u64, Event)> {
    let events = vec![
        event(event::Kind::TurnStarted(TurnStarted::default())),
        event(event::Kind::UserMessage(UserMessage {
            prompt_id: Uuid::now_v7().to_string(),
            author: None,
            content: vec![
                ContentBlock::text("hello"),
                ContentBlock::hidden_text("secret"),
            ],
        })),
        thought("think"),
        thought("ing"),
        agent("m1", "the RB"),
        agent("m1", "E failure"),
        image(),
        agent("m1", " tail"),
        call("c1", ToolCallStatus::Pending),
        update("c1", ToolCallStatus::InProgress, Some("a")),
        update("c1", ToolCallStatus::Completed, Some("b")),
        agent("m1", "after"),
        plan(&["a"]),
        plan(&["a", "b"]),
        update("c2", ToolCallStatus::InProgress, None),
        event(event::Kind::Notice(Notice {
            message: "careful".into(),
            ..Notice::default()
        })),
        event(event::Kind::TurnEnded(TurnEnded {
            stop_reason: StopReason::EndTurn.into(),
            ..TurnEnded::default()
        })),
        // A message and a call still open when a board member interrupts the turn, and a call
        // still open when the harness fails the turn.
        agent("m7", "cut by the interrupt"),
        call("c3", ToolCallStatus::InProgress),
        event(event::Kind::TurnEnded(TurnEnded {
            stop_reason: StopReason::Cancelled.into(),
            interrupted_by: "Peter Kurfer".into(),
            ..TurnEnded::default()
        })),
        call("c4", ToolCallStatus::InProgress),
        agent("m8", "cut by the error"),
        event(event::Kind::TurnEnded(TurnEnded {
            stop_reason: StopReason::Error.into(),
            ..TurnEnded::default()
        })),
        agent("m9", "cut off"),
    ];
    (1..).zip(events).collect()
}

/// What the runtime sent in run 2, which is still active.
fn active_run_events() -> Vec<(u64, Event)> {
    let events = vec![
        event(event::Kind::TurnStarted(TurnStarted::default())),
        call("c1", ToolCallStatus::InProgress),
        agent("m1", "live"),
    ];
    (1..).zip(events).collect()
}

/// Stores `events` the way the writer before this change did: one row per event.
async fn store_old(pool: &PgPool, task: TaskId, run: RunId, events: &[(u64, Event)]) {
    for (seq, event) in events {
        let kind = super::runtime::kind_of(event);
        let mut payload = serde_json::to_value(event).unwrap();
        if kind == "turn_ended" {
            // Turn ends stored before the gateway measured usage carry fields that are gone.
            payload["turnEnded"]["usage"] = serde_json::json!([{"modelId": "opus"}]);
            payload["turnEnded"]["usageSource"] = serde_json::json!(1);
        }
        sqlx::query(
            "INSERT INTO transcript_events (task_id, run_id, seq, occurred_at, kind, payload)
             VALUES ($1, $2, $3, now(), $4, $5)",
        )
        .bind(task.as_uuid())
        .bind(run.as_uuid())
        .bind(i64::try_from(*seq).unwrap())
        .bind(kind)
        .bind(payload)
        .execute(pool)
        .await
        .unwrap();
    }
}

type Row = (
    String,
    String,
    String,
    Option<i64>,
    Option<i64>,
    serde_json::Value,
    Option<String>,
);

async fn migrated_items(pool: &PgPool, run: RunId) -> Vec<Row> {
    sqlx::query_as(
        "SELECT kind, state, turn_id, first_seq, last_seq, payload, text FROM transcript_items
         WHERE run_id = $1 AND first_seq IS NOT NULL ORDER BY id",
    )
    .bind(run.as_uuid())
    .fetch_all(pool)
    .await
    .unwrap()
}

fn expected_items(events: &[(u64, Event)], end: RunEnd) -> Vec<Row> {
    fold(events, end)
        .into_iter()
        .map(|built| {
            let payload = serde_json::to_value(&built.item).unwrap();
            (
                built.kind().to_owned(),
                built.state.as_str().to_owned(),
                built.turn_id.clone(),
                Some(i64::try_from(built.first_seq).unwrap()),
                Some(i64::try_from(built.last_seq).unwrap()),
                payload,
                built.text(),
            )
        })
        .collect()
}

/// Rows compare by value of the decoded item: JSON of one message can differ in key order or
/// in default fields only.
fn same_items(migrated: &[Row], expected: &[Row]) {
    assert_eq!(migrated.len(), expected.len(), "{migrated:#?}");
    for (migrated, expected) in migrated.iter().zip(expected) {
        assert_eq!(
            (
                &migrated.0,
                &migrated.1,
                &migrated.2,
                migrated.3,
                migrated.4,
                &migrated.6
            ),
            (
                &expected.0,
                &expected.1,
                &expected.2,
                expected.3,
                expected.4,
                &expected.6
            ),
        );
        let decode =
            |value: &serde_json::Value| -> Item { serde_json::from_value(value.clone()).unwrap() };
        assert_eq!(decode(&migrated.5), decode(&expected.5), "{}", migrated.0);
    }
}

#[tokio::test]
async fn the_migration_folds_events_into_the_items_the_builder_builds() {
    let (pool, task, ended, active) = before_the_migration().await;
    let ended_events = ended_run_events();
    let active_events = active_run_events();
    store_old(&pool, task, ended, &ended_events).await;
    store_old(&pool, task, active, &active_events).await;
    sqlx::query(
        "INSERT INTO transcript_events (task_id, run_id, source_key, occurred_at, kind, payload)
         VALUES ($1, $2, 'push:1', now(), 'forge_activity', '{\"forgeActivity\":{\"pullRequestReady\":{\"number\":\"4\"}}}')",
    )
    .bind(task.as_uuid())
    .bind(ended.as_uuid())
    .execute(&pool)
    .await
    .unwrap();

    crate::MIGRATOR.run(&pool).await.unwrap();

    same_items(
        &migrated_items(&pool, ended).await,
        &expected_items(&ended_events, RunEnd::Ended),
    );
    same_items(
        &migrated_items(&pool, active).await,
        &expected_items(&active_events, RunEnd::Active),
    );
    let control: (String, Option<i64>) = sqlx::query_as(
        "SELECT source_key, first_seq FROM transcript_items WHERE kind = 'forge_activity'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(control, ("push:1".to_owned(), None));
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT table_name::text FROM information_schema.tables
         WHERE table_name IN ('transcript_events', 'transcript_messages')",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert!(tables.is_empty(), "{tables:?}");
}

#[tokio::test]
async fn an_item_stored_after_the_migration_gets_a_new_id_and_revision() {
    let (pool, task, ended, active) = before_the_migration().await;
    store_old(&pool, task, ended, &ended_run_events()).await;
    store_old(&pool, task, active, &active_run_events()).await;
    crate::MIGRATOR.run(&pool).await.unwrap();
    let (max_id, max_revision): (i64, i64) =
        sqlx::query_as("SELECT max(id), max(revision) FROM transcript_items")
            .fetch_one(&pool)
            .await
            .unwrap();

    let stored = super::testing::store_event(&pool, task, active, 4, agent("m2", "next"))
        .await
        .unwrap()
        .unwrap();

    let revision: i64 = sqlx::query_scalar("SELECT revision FROM transcript_items WHERE id = $1")
        .bind(stored)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(stored > max_id && revision > max_revision);
}

/// Starts the migration in a transaction of its own that stays open.
async fn open_migration(pool: &PgPool) -> sqlx::Transaction<'static, sqlx::Postgres> {
    let mut tx = pool.begin().await.unwrap();
    sqlx::raw_sql(MIGRATION).execute(&mut *tx).await.unwrap();
    tx
}

#[tokio::test]
async fn an_old_insert_that_waits_for_the_migration_fails_instead_of_being_lost() {
    let (pool, task, ended, _active) = before_the_migration().await;
    let migration = open_migration(&pool).await;
    let old_writer = {
        let pool = pool.clone();
        tokio::spawn(async move {
            sqlx::query(
                "INSERT INTO transcript_events (task_id, run_id, seq, occurred_at, kind, payload)
                 VALUES ($1, $2, 1, now(), 'turn_started', '{}')",
            )
            .bind(task.as_uuid())
            .bind(ended.as_uuid())
            .execute(&pool)
            .await
        })
    };
    df_test_postgres::wait_for_lock_wait(&pool).await;
    migration.commit().await.unwrap();

    assert!(old_writer.await.unwrap().is_err(), "the table is gone");
    let items: i64 = sqlx::query_scalar("SELECT count(*) FROM transcript_items")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(items, 0, "the failed insert left nothing behind");
}

#[tokio::test]
async fn an_old_insert_committed_before_the_migration_locks_the_table_is_migrated() {
    let (pool, task, ended, _active) = before_the_migration().await;
    let mut old_writer = pool.begin().await.unwrap();
    sqlx::query(
        "INSERT INTO transcript_events (task_id, run_id, seq, occurred_at, kind, payload)
         VALUES ($1, $2, 1, now(), 'turn_started', '{}')",
    )
    .bind(task.as_uuid())
    .bind(ended.as_uuid())
    .execute(&mut *old_writer)
    .await
    .unwrap();
    let migration = {
        let pool = pool.clone();
        tokio::spawn(async move { open_migration(&pool).await.commit().await })
    };
    df_test_postgres::wait_for_lock_wait(&pool).await;
    old_writer.commit().await.unwrap();

    migration.await.unwrap().unwrap();

    let kinds: Vec<String> = sqlx::query_scalar("SELECT kind FROM transcript_items")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(kinds, ["turn_started"]);
}
