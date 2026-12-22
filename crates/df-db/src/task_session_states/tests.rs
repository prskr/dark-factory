//! Tests of the session state storage: overwrite, deletion and the rule of which state a run gets.

use df_core::{ProjectKey, RunId, TaskId, UserId};
use sqlx::PgPool;

use super::*;
use crate::blob_store::BlobStoreError;
use crate::chats::{NewChat, create_chat};
use crate::tasks::tests::{insert_run, seed_project_and_persona};

/// A chat with a read-only workspace and its first run (number 1).
async fn chat_with_a_run(pool: &PgPool) -> (TaskId, RunId) {
    let key: ProjectKey = "DF".parse().unwrap();
    let (project_id, persona_id) = seed_project_and_persona(pool, &key, "Grace").await.unwrap();
    let (chat, _) = create_chat(
        pool,
        NewChat {
            project_id,
            persona_id,
            author: df_core::Principal::human(UserId::new(), "Ada"),
            text: "Plan".into(),
        },
    )
    .await
    .unwrap();
    let run = insert_run(pool, chat.id).await;
    (chat.id, run)
}

async fn turn_started(pool: &PgPool, task: TaskId, run: RunId) {
    let event = df_proto::transcript::v1::Event {
        schema_version: 1,
        kind: Some(df_proto::transcript::v1::event::Kind::TurnStarted(
            df_proto::transcript::v1::TurnStarted::default(),
        )),
        ..Default::default()
    };
    crate::transcript::testing::store_event(pool, task, run, 1, event)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_stored_state_is_overwritten_by_the_next_one() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (task, first) = chat_with_a_run(&pool).await;
    let second = insert_run(&pool, task).await;

    store(&pool, task, first, "session-1", b"one")
        .await
        .unwrap();
    store(&pool, task, second, "session-2", b"two!")
        .await
        .unwrap();

    let state = for_assign(&pool, task, 3).await.unwrap().expect("a state");
    assert_eq!(state.harness_session_id, "session-2");
    assert_eq!(state.data, b"two!");
    let (rows, size): (i64, i32) =
        sqlx::query_as("SELECT count(*), max(size_bytes) FROM task_session_states")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!((rows, size), (1, 4));
}

#[tokio::test]
async fn a_deleted_state_is_gone_and_deleting_twice_is_harmless() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (task, run) = chat_with_a_run(&pool).await;
    store(&pool, task, run, "session-1", b"one").await.unwrap();

    delete(&pool, task).await.unwrap();
    delete(&pool, task).await.unwrap();

    assert!(for_assign(&pool, task, 2).await.unwrap().is_none());
}

#[tokio::test]
async fn a_later_run_without_a_started_turn_still_gets_the_state() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (task, first) = chat_with_a_run(&pool).await;
    store(&pool, task, first, "session-1", b"one")
        .await
        .unwrap();
    // Run 2 failed before its first turn: no `turn_started` event.
    insert_run(&pool, task).await;

    let state = for_assign(&pool, task, 3).await.unwrap();

    assert_eq!(
        state.map(|s| s.harness_session_id).as_deref(),
        Some("session-1")
    );
}

#[tokio::test]
async fn a_later_run_with_a_started_turn_makes_the_state_stale() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (task, first) = chat_with_a_run(&pool).await;
    store(&pool, task, first, "session-1", b"one")
        .await
        .unwrap();
    // Run 2 started a turn but its report was lost: the state misses that turn.
    let lost = insert_run(&pool, task).await;
    turn_started(&pool, task, lost).await;

    assert!(for_assign(&pool, task, 3).await.unwrap().is_none());
}

#[tokio::test]
async fn the_turns_of_the_run_that_asks_do_not_make_the_state_stale() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (task, first) = chat_with_a_run(&pool).await;
    store(&pool, task, first, "session-1", b"one")
        .await
        .unwrap();
    let current = insert_run(&pool, task).await;
    turn_started(&pool, task, current).await;

    // Run 2 asks again after a reconnect: the answer is the one of its first `Assign`.
    assert!(for_assign(&pool, task, 2).await.unwrap().is_some());
}

#[tokio::test]
async fn a_state_newer_than_the_started_turn_is_not_stale() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (task, first) = chat_with_a_run(&pool).await;
    turn_started(&pool, task, first).await;
    let second = insert_run(&pool, task).await;
    store(&pool, task, second, "session-2", b"two")
        .await
        .unwrap();

    assert!(for_assign(&pool, task, 3).await.unwrap().is_some());
}

/// Whether the `data` column is NULL and the `blob_key` of the stored state of `task`.
async fn row_key(pool: &PgPool, task: TaskId) -> (bool, Option<String>) {
    sqlx::query_as("SELECT data IS NULL, blob_key FROM task_session_states WHERE task_id = $1")
        .bind(task.as_uuid())
        .fetch_one(pool)
        .await
        .unwrap()
}

/// The stored blob keys of a task's session snapshots.
async fn stored_keys(pool: &PgPool, task: TaskId) -> Vec<String> {
    sqlx::query_scalar("SELECT key FROM stored_blobs WHERE key LIKE $1 ORDER BY key")
        .bind(format!("tasks/{task}/session-state/%"))
        .fetch_all(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_resent_report_of_the_same_run_keeps_the_snapshot_readable() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (task, run) = chat_with_a_run(&pool).await;

    // The runtime resends its RunReport until it is acknowledged; each application writes.
    for _ in 0..2 {
        let mut tx = pool.begin().await.unwrap();
        record_report(&mut tx, task, run, "session-1", Some(b"archive"))
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }

    let state = for_assign(&pool, task, 2)
        .await
        .unwrap()
        .expect("the state");
    assert_eq!(state.data, b"archive");
    let (data_null, key) = row_key(&pool, task).await;
    assert!(data_null, "a write through the seam stores no data column");
    assert_eq!(
        stored_keys(&pool, task).await,
        vec![key.unwrap()],
        "the replaced key is deleted"
    );
}

#[tokio::test]
async fn writing_the_same_archive_again_replaces_its_key_and_keeps_the_state_readable() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (task, run) = chat_with_a_run(&pool).await;
    store(&pool, task, run, "session-1", b"archive")
        .await
        .unwrap();
    let (_, first) = row_key(&pool, task).await;

    store(&pool, task, run, "session-1", b"archive")
        .await
        .unwrap();

    let state = for_assign(&pool, task, 2)
        .await
        .unwrap()
        .expect("the state");
    assert_eq!(state.data, b"archive");
    let (data_null, second) = row_key(&pool, task).await;
    assert!(data_null);
    assert_ne!(first, second, "every write gets a fresh key");
    assert_eq!(stored_keys(&pool, task).await, vec![second.unwrap()]);
}

#[tokio::test]
async fn a_failure_after_the_put_leaves_no_row_without_content() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (task, _) = chat_with_a_run(&pool).await;

    // A run id no run row has: the metadata transaction fails on its foreign key, after the put.
    let err = store(&pool, task, RunId::new(), "session-1", b"archive")
        .await
        .unwrap_err();
    assert!(matches!(err, DbError::Sqlx(_)));

    let row: Option<Option<String>> =
        sqlx::query_scalar("SELECT blob_key FROM task_session_states WHERE task_id = $1")
            .bind(task.as_uuid())
            .fetch_optional(&pool)
            .await
            .unwrap();
    assert_eq!(row, None, "no row points at the put key");
    assert_eq!(
        stored_keys(&pool, task).await.len(),
        1,
        "the put landed before the failure; the sweep removes the orphan"
    );
}

#[tokio::test]
async fn two_concurrent_writers_leave_one_readable_state_and_no_orphaned_key() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (task, first) = chat_with_a_run(&pool).await;
    let second = insert_run(&pool, task).await;

    let (a, b) = tokio::join!(
        store(&pool, task, first, "s1", b"one"),
        store(&pool, task, second, "s2", b"two")
    );
    a.unwrap();
    b.unwrap();

    let state = for_assign(&pool, task, 3)
        .await
        .unwrap()
        .expect("the state");
    assert!(
        state.data == b"one" || state.data == b"two",
        "one of the two archives: {:?}",
        state.data
    );
    let (_, key) = row_key(&pool, task).await;
    assert_eq!(
        stored_keys(&pool, task).await,
        vec![key.unwrap()],
        "each writer deleted the key it replaced"
    );
}

#[tokio::test]
async fn a_row_with_only_data_from_the_previous_release_stays_readable() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (task, run) = chat_with_a_run(&pool).await;
    sqlx::query(
        "INSERT INTO task_session_states (task_id, run_id, harness_session_id, data, size_bytes, updated_at)\n         VALUES ($1, $2, 'session-1', $3, 7, now())",
    )
    .bind(task.as_uuid())
    .bind(run.as_uuid())
    .bind(&b"archive"[..])
    .execute(&pool)
    .await
    .unwrap();

    let state = for_assign(&pool, task, 2)
        .await
        .unwrap()
        .expect("the state");
    assert_eq!(state.data, b"archive");
    assert_eq!(state.harness_session_id, "session-1");
}

#[tokio::test]
async fn a_reader_whose_key_was_replaced_between_its_metadata_read_and_get_returns_the_new_content()
{
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (task, run) = chat_with_a_run(&pool).await;
    store(&pool, task, run, "session-1", b"one").await.unwrap();
    let (_, stale) = row_key(&pool, task).await;
    let stale = stale.unwrap();

    // The replacement commits between the reader's metadata read and its get; the old key is
    // deleted with it.
    store(&pool, task, run, "session-2", b"two").await.unwrap();

    let store = PgBlobStore::new(pool.clone());
    let data = state_content(&store, &pool, task, Some(&stale))
        .await
        .unwrap();
    assert_eq!(data, b"two");
}

/// A store that removes the key of its first `put` again, as the sweep of unreferenced keys
/// would (design D13, step 3).
struct SweepingStore {
    inner: PgBlobStore,
    swept: std::sync::atomic::AtomicBool,
}

#[async_trait::async_trait]
impl BlobStore for SweepingStore {
    async fn put(&self, key: &BlobKey, data: bytes::Bytes) -> Result<(), BlobStoreError> {
        self.inner.put(key, data).await?;
        if !self.swept.swap(true, std::sync::atomic::Ordering::SeqCst) {
            self.inner.delete(key).await?;
        }
        Ok(())
    }

    async fn get(&self, key: &BlobKey) -> Result<Option<bytes::Bytes>, BlobStoreError> {
        self.inner.get(key).await
    }

    async fn delete(&self, key: &BlobKey) -> Result<(), BlobStoreError> {
        self.inner.delete(key).await
    }
}

// Design D13, step 2: the metadata transaction locks its new key `FOR SHARE`; a key the sweep
// removed fails the commit instead of leaving a row without content.
#[tokio::test]
async fn a_writer_whose_key_was_swept_fails_its_metadata_commit() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (task, run) = chat_with_a_run(&pool).await;
    // The put landed, then the sweep removed the key before the metadata transaction.
    let key = BlobKey::session_state(task);
    crate::blob_store::put(&pool, &key, b"archive")
        .await
        .unwrap();
    crate::blob_store::delete(&pool, &key).await.unwrap();

    let mut tx = pool.begin().await.unwrap();
    let error = write_state_row(&mut tx, task, run, "session-1", 7, &key)
        .await
        .unwrap_err();

    assert!(
        matches!(&error, DbError::BlobKeyGone(k) if k == key.as_str()),
        "{error}"
    );
    let row: Option<Option<String>> =
        sqlx::query_scalar("SELECT blob_key FROM task_session_states WHERE task_id = $1")
            .bind(task.as_uuid())
            .fetch_optional(&pool)
            .await
            .unwrap();
    assert_eq!(row, None, "the failed commit wrote no row");
}

// Design D13, step 2: the writer puts again under a fresh key when the sweep took the first one.
#[tokio::test]
async fn a_writer_whose_key_was_swept_puts_again_under_a_fresh_key() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (task, run) = chat_with_a_run(&pool).await;
    let sweeping = SweepingStore {
        inner: PgBlobStore::new(pool.clone()),
        swept: std::sync::atomic::AtomicBool::new(false),
    };

    store_with(&sweeping, &pool, task, run, "session-1", b"archive")
        .await
        .unwrap();

    let state = for_assign(&pool, task, 2)
        .await
        .unwrap()
        .expect("the state");
    assert_eq!(state.data, b"archive");
    assert_eq!(
        stored_keys(&pool, task).await.len(),
        1,
        "the swept key is gone, the key of the retry stays"
    );
}
