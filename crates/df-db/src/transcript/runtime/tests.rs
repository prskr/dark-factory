//! Tests of the preparation of runtime events (container-backed).

use bytes::Bytes;
use df_core::{ProjectKey, TaskId};
use df_proto::transcript::v1::{
    AgentMessageChunk, ImageContent, ToolCall, ToolCallContent, tool_call_content::Kind as TcKind,
};
use sqlx::PgPool;

use super::*;
use crate::blobs::sha256_hex;
use crate::tasks::create_task;
use crate::tasks::tests::{new_task, seed_project_and_persona};
use crate::transcript::items::payload_of;
use df_proto::transcript::v1::{Item, item};

/// Seeds a project, persona and `n` tasks; returns the task ids.
async fn seed_tasks(pool: &PgPool, n: usize) -> Vec<TaskId> {
    let key: ProjectKey = "DF".parse().unwrap();
    let (project, persona) = seed_project_and_persona(pool, &key, "Linus").await.unwrap();
    let mut tasks = Vec::new();
    for _ in 0..n {
        let (task, _) = create_task(pool, new_task(project, persona, Some("T")))
            .await
            .unwrap();
        tasks.push(task.id);
    }
    tasks
}

/// Seeds a project, persona and task; returns the task id.
async fn seed_task(pool: &PgPool) -> TaskId {
    seed_tasks(pool, 1).await.pop().expect("one task")
}

/// An image block with inline bytes, as a runtime event carries it.
fn image_block(bytes: &'static [u8]) -> ContentBlock {
    ContentBlock {
        kind: Some(content_block::Kind::Image(ImageContent {
            mime_type: "image/png".into(),
            data: Some(BlobData {
                source: Some(blob_data::Source::Inline(Bytes::from_static(bytes))),
            }),
        })),
        ..Default::default()
    }
}

fn image_event(bytes: &'static [u8]) -> Event {
    Event {
        schema_version: 1,
        occurred_at: Some(df_proto::pbjson_types::Timestamp {
            seconds: 1_760_000_000,
            nanos: 0,
        }),
        turn_id: "t1".into(),
        kind: Some(event::Kind::AgentMessageChunk(AgentMessageChunk {
            message_id: "m1".into(),
            content: Some(image_block(bytes)),
        })),
    }
}

/// The references of `task` to `sha`.
async fn refs_of(pool: &PgPool, task: TaskId, sha: &str) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM blob_refs WHERE task_id = $1 AND sha256 = $2")
        .bind(task.as_uuid())
        .bind(sha)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn inline_image_is_replaced_by_its_hash() -> Result<(), DbError> {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let task = seed_task(&pool).await;
    let blobs = TranscriptBlobs::new(pool.clone());
    let prepared = prepare(&blobs, task, 1, image_event(b"png-bytes")).await?;

    let sha = sha256_hex(b"png-bytes");
    let payload = serde_json::to_value(&prepared.event).unwrap();
    let data = &payload["agentMessageChunk"]["content"]["image"]["data"];
    assert_eq!(data["sha256"], sha.as_str());
    assert!(data.get("inline").is_none());
    assert_eq!(
        blobs.get(&sha).await?.expect("blob stored").data,
        b"png-bytes"
    );
    // The blob and its reference were written in one transaction (design D6).
    assert_eq!(refs_of(&pool, task, &sha).await, 1);
    Ok(())
}

#[tokio::test]
async fn tool_call_content_blobs_are_externalized_too() -> Result<(), DbError> {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let task = seed_task(&pool).await;
    let blobs = TranscriptBlobs::new(pool.clone());
    let mut event = image_event(b"shot");
    let Some(event::Kind::AgentMessageChunk(chunk)) = event.kind.take() else {
        panic!("built by image_event")
    };
    event.kind = Some(event::Kind::ToolCall(ToolCall {
        tool_call_id: "tc".into(),
        content: vec![ToolCallContent {
            kind: Some(TcKind::Content(chunk.content.expect("content"))),
        }],
        ..Default::default()
    }));
    let prepared = prepare(&blobs, task, 1, event).await?;
    let payload = serde_json::to_value(&prepared.event).unwrap();
    let data = &payload["toolCall"]["content"][0]["content"]["image"]["data"];
    assert_eq!(data["sha256"], sha256_hex(b"shot").as_str());
    assert_eq!(refs_of(&pool, task, &sha256_hex(b"shot")).await, 1);
    Ok(())
}

/// No `blob_refs` row references a missing blob.
async fn assert_no_dangling_refs(pool: &PgPool) {
    let dangling: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM blob_refs r\n         WHERE NOT EXISTS (SELECT 1 FROM blobs b WHERE b.sha256 = r.sha256)",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(dangling, 0, "no reference to a missing blob");
}

/// The purge's per-hash blob delete of design D6, in the caller's transaction: the task's
/// reference row, then the blob when no reference is left. (The purge of this release deletes
/// no blob; the test drives the contract-release step to race it against a writer.)
async fn purge_blob_delete(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    task: TaskId,
    sha: &str,
) -> u64 {
    sqlx::query("DELETE FROM blob_refs WHERE task_id = $1 AND sha256 = $2")
        .bind(task.as_uuid())
        .bind(sha)
        .execute(&mut **tx)
        .await
        .unwrap();
    sqlx::query(
        "DELETE FROM blobs WHERE sha256 = $1\n         AND NOT EXISTS (SELECT 1 FROM blob_refs WHERE sha256 = $1)",
    )
    .bind(sha)
    .execute(&mut **tx)
    .await
    .unwrap()
    .rows_affected()
}

// Design D6, first commit order: the writer's reference commits first, so the purge's blob
// delete finds a reference and keeps the blob.
#[tokio::test]
async fn a_reference_that_commits_first_keeps_the_blob_from_the_purge_delete() -> Result<(), DbError>
{
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let tasks = seed_tasks(&pool, 2).await;
    let (task_a, task_b) = (tasks[0], tasks[1]);
    let blobs = TranscriptBlobs::new(pool.clone());
    let sha = blobs.put("image/png", b"png-bytes").await?;
    sqlx::query("INSERT INTO blob_refs (task_id, sha256) VALUES ($1, $2)")
        .bind(task_a.as_uuid())
        .bind(&sha)
        .execute(&pool)
        .await?;

    // The writer of task B externalizes the same content: the blob put is a no-op, the
    // reference is new.
    let mut block = image_block(b"png-bytes");
    externalize_block(&blobs, task_b, &mut block).await?;
    assert_eq!(refs_of(&pool, task_b, &sha).await, 1);

    let mut tx = pool.begin().await?;
    let deleted = purge_blob_delete(&mut tx, task_a, &sha).await;
    tx.commit().await?;

    assert_eq!(deleted, 0, "B's reference keeps the blob");
    assert!(blobs.get(&sha).await?.is_some());
    assert_eq!(refs_of(&pool, task_a, &sha).await, 0);
    assert_eq!(refs_of(&pool, task_b, &sha).await, 1);
    assert_no_dangling_refs(&pool).await;
    Ok(())
}

// Design D6, second commit order: the purge's blob delete commits between the writer's put and
// its reference insert. The reference fails its foreign key check, and the writer retries the
// put once, which re-creates the blob.
#[tokio::test]
async fn a_blob_deleted_between_the_put_and_the_reference_is_put_again() -> Result<(), DbError> {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let tasks = seed_tasks(&pool, 2).await;
    let (task_a, task_b) = (tasks[0], tasks[1]);
    let blobs = TranscriptBlobs::new(pool.clone());
    let sha = blobs.put("image/png", b"png-bytes").await?;
    sqlx::query("INSERT INTO blob_refs (task_id, sha256) VALUES ($1, $2)")
        .bind(task_a.as_uuid())
        .bind(&sha)
        .execute(&pool)
        .await?;

    // The purge holds the blob_refs table lock, so the writer's reference insert has not taken
    // its snapshot yet when the delete commits.
    let mut purge = pool.begin().await?;
    sqlx::query("LOCK TABLE blob_refs IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *purge)
        .await?;

    let writer_pool = pool.clone();
    let writing = tokio::spawn(async move {
        let blobs = TranscriptBlobs::new(writer_pool);
        let mut block = image_block(b"png-bytes");
        externalize_block(&blobs, task_b, &mut block).await
    });
    // The writer's put is a no-op (the blob exists); its reference insert waits for the table
    // lock, before its snapshot.
    df_test_postgres::wait_for_lock_wait(&pool).await;

    // The purge deletes A's reference and the blob, and commits.
    let deleted = purge_blob_delete(&mut purge, task_a, &sha).await;
    assert_eq!(deleted, 1);
    purge.commit().await?;

    // The writer's reference insert now fails its foreign key check; the retried put re-creates
    // the blob and the reference stands.
    writing.await.unwrap()?;

    assert!(
        blobs.get(&sha).await?.is_some(),
        "the retried put re-created the blob"
    );
    assert_eq!(refs_of(&pool, task_a, &sha).await, 0);
    assert_eq!(refs_of(&pool, task_b, &sha).await, 1);
    assert_no_dangling_refs(&pool).await;
    Ok(())
}

#[test]
fn a_nul_in_any_string_of_a_payload_becomes_the_replacement_character() {
    let item = Item {
        kind: Some(item::Kind::Notice(df_proto::transcript::v1::Notice {
            code: "c\0".into(),
            message: "a\0b".into(),
            ..Default::default()
        })),
        truncated: false,
    };

    let payload = payload_of(&item).unwrap().to_string();

    assert!(!payload.contains("\\u0000"), "{payload}");
    assert!(
        payload.contains("a\u{FFFD}b") && payload.contains("c\u{FFFD}"),
        "{payload}"
    );
}

#[test]
fn only_the_control_plane_may_write_forge_and_factory_activity() {
    let event = |kind| Event {
        kind: Some(kind),
        ..Default::default()
    };
    assert!(allowed_from_runtime(&event(event::Kind::Notice(
        df_proto::transcript::v1::Notice::default()
    ))));
    assert!(!allowed_from_runtime(&event(event::Kind::ForgeActivity(
        df_proto::transcript::v1::ForgeActivity::default()
    ))));
    assert!(!allowed_from_runtime(&event(event::Kind::FactoryActivity(
        df_proto::transcript::v1::FactoryActivity::default()
    ))));
}
