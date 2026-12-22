//! Tests of the artifact storage, the related-task rule and the artifacts in the child-ended
//! message.

use std::io::Cursor;

use df_core::artifacts::{ArtifactError, check_artifact};
use df_core::{ArtifactsConfig, DependencyKind, PersonaId, ProjectId, RunId, TaskId};
use image::{ImageFormat, RgbImage};
use sqlx::PgPool;

use crate::artifacts::{
    NewArtifact, WriteArtifactError, artifact_content, list_artifacts, read_artifact_content,
    readable_task, text_previews, write_artifact,
};
use crate::blob_store::{BlobKey, BlobStore, BlobStoreError, PgBlobStore};
use crate::sha256_hex;
use crate::tasks::tests::child_ended_messages;
use crate::tasks::tests::{human, new_task, seed_project_and_persona};
use crate::tasks::{NewDependency, NewTask, TaskRow, cancel_task, create_task};
use df_core::ProjectKey;

struct Env {
    pool: PgPool,
    project: ProjectId,
    persona: PersonaId,
}

async fn env() -> Env {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let key: ProjectKey = "DF".parse().unwrap();
    let (project, persona) = seed_project_and_persona(&pool, &key, "Linus")
        .await
        .unwrap();
    Env {
        pool,
        project,
        persona,
    }
}

impl Env {
    async fn task(&self, parent: Option<TaskId>, depends_on: &[&str]) -> TaskRow {
        let input = NewTask {
            parent_id: parent,
            depends_on: depends_on
                .iter()
                .map(|key| NewDependency {
                    key: key.parse().unwrap(),
                    kind: DependencyKind::Completion,
                })
                .collect(),
            ..new_task(self.project, self.persona, Some("T"))
        };
        create_task(&self.pool, input).await.unwrap().0
    }

    /// The run `write` records its events under; created on first use.
    async fn run(&self, task: TaskId) -> RunId {
        sqlx::query(
            "INSERT INTO runs (id, task_id, number) VALUES ($1, $2, 1) ON CONFLICT DO NOTHING",
        )
        .bind(uuid::Uuid::now_v7())
        .bind(task.as_uuid())
        .execute(&self.pool)
        .await
        .unwrap();
        let id = sqlx::query_scalar("SELECT id FROM runs WHERE task_id = $1 AND number = 1")
            .bind(task.as_uuid())
            .fetch_one(&self.pool)
            .await
            .unwrap();
        RunId::from_uuid(id)
    }

    async fn write(
        &self,
        task: TaskId,
        name: &str,
        bytes: &[u8],
        max_per_task: u32,
    ) -> Result<super::ArtifactMeta, WriteArtifactError> {
        self.write_call(
            task,
            name,
            bytes,
            max_per_task,
            &uuid::Uuid::now_v7().to_string(),
        )
        .await
    }

    async fn write_call(
        &self,
        task: TaskId,
        name: &str,
        bytes: &[u8],
        max_per_task: u32,
        call_id: &str,
    ) -> Result<super::ArtifactMeta, WriteArtifactError> {
        let limits = ArtifactsConfig::default();
        let sniffed = check_artifact(name, bytes, &limits).unwrap();
        write_artifact(
            &self.pool,
            NewArtifact {
                task_id: task,
                run_id: self.run(task).await,
                call_id,
                name,
                sniffed: &sniffed,
                content: bytes,
                max_per_task,
            },
        )
        .await
    }

    /// The artifact-written payloads of the task's transcript, oldest first.
    async fn written_events(&self, task: TaskId) -> Vec<serde_json::Value> {
        sqlx::query_scalar(
            "SELECT payload #> '{factoryActivity,artifactWritten}' FROM transcript_items
             WHERE task_id = $1 AND kind = 'factory_activity' ORDER BY id",
        )
        .bind(task.as_uuid())
        .fetch_all(&self.pool)
        .await
        .unwrap()
    }
}

fn png() -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    RgbImage::new(3, 2)
        .write_to(&mut out, ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

#[tokio::test]
async fn replacing_a_text_artifact_by_an_image_drops_the_text_and_records_the_image_event() {
    let env = env().await;
    let task = env.task(None, &[]).await;
    env.write(task.id, "result.md", b"# text", 50)
        .await
        .unwrap();
    let meta = env.write(task.id, "result.md", &png(), 50).await.unwrap();

    assert_eq!(meta.kind, "image");
    assert_eq!((meta.width, meta.height), (Some(3), Some(2)));
    let all = list_artifacts(&env.pool, task.id).await.unwrap();
    assert_eq!(all.len(), 1);
    let stored = read_artifact_content(&env.pool, task.id, "result.md")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.content, png());
    assert_eq!(stored.meta.mime_type, "image/png");
    let events = env.written_events(task.id).await;
    assert_eq!(events.len(), 2);
    assert_eq!(events[0]["kind"], "ARTIFACT_KIND_TEXT");
    assert_eq!(events[1]["kind"], "ARTIFACT_KIND_IMAGE");
    assert_eq!(events[1]["mimeType"], "image/png");
    assert!(
        read_artifact_content(&env.pool, task.id, "other.md")
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn a_new_name_over_the_count_limit_is_rejected_but_a_replacement_is_not() {
    let env = env().await;
    let task = env.task(None, &[]).await;
    for name in ["a.md", "b.md"] {
        env.write(task.id, name, b"x", 2).await.unwrap();
    }

    let err = env.write(task.id, "c.md", b"x", 2).await.unwrap_err();
    assert!(matches!(
        err,
        WriteArtifactError::Rejected(ArtifactError::TooMany(2))
    ));
    assert!(err.to_string().contains("replace"));
    env.write(task.id, "a.md", b"new", 2).await.unwrap();
    let a = read_artifact_content(&env.pool, task.id, "a.md")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(a.content, b"new");
}

#[tokio::test]
async fn concurrent_writes_at_49_artifacts_let_exactly_one_succeed() {
    let env = env().await;
    let task = env.task(None, &[]).await;
    for i in 0..49 {
        env.write(task.id, &format!("f{i}.md"), b"x", 50)
            .await
            .unwrap();
    }

    let (a, b) = tokio::join!(
        env.write(task.id, "new-a.md", b"x", 50),
        env.write(task.id, "new-b.md", b"x", 50)
    );

    assert_eq!(usize::from(a.is_ok()) + usize::from(b.is_ok()), 1);
    assert_eq!(list_artifacts(&env.pool, task.id).await.unwrap().len(), 50);
}

#[tokio::test]
async fn artifacts_of_a_cancelled_task_stay_readable() {
    let env = env().await;
    let task = env.task(None, &[]).await;
    env.write(task.id, "findings.md", b"x", 50).await.unwrap();
    cancel_task(&env.pool, task.id, human()).await.unwrap();

    assert_eq!(list_artifacts(&env.pool, task.id).await.unwrap().len(), 1);
    let stored = read_artifact_content(&env.pool, task.id, "findings.md")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.content, b"x");
}

#[tokio::test]
async fn artifacts_are_listed_newest_update_first() {
    let env = env().await;
    let task = env.task(None, &[]).await;
    env.write(task.id, "a.md", b"x", 50).await.unwrap();
    env.write(task.id, "b.md", b"x", 50).await.unwrap();
    env.write(task.id, "a.md", b"y", 50).await.unwrap();

    let names: Vec<_> = list_artifacts(&env.pool, task.id)
        .await
        .unwrap()
        .into_iter()
        .map(|m| m.name)
        .collect();
    assert_eq!(names, ["a.md", "b.md"]);
}

async fn readable(env: &Env, reader: &TaskRow, key: &str) -> bool {
    readable_task(&env.pool, reader.id, key)
        .await
        .unwrap()
        .is_some()
}

#[tokio::test]
async fn related_tasks_are_own_ancestors_descendants_and_dependencies() {
    let env = env().await;
    // DF-1 is a chat-like root; DF-2 its child, DF-3 the grandchild, DF-4 a sibling of DF-3.
    let root = env.task(None, &[]).await;
    let child = env.task(Some(root.id), &[]).await;
    let grandchild = env.task(Some(child.id), &[]).await;
    env.task(Some(child.id), &[]).await; // DF-4, a sibling of DF-3
    let reviewer = env.task(None, &["DF-3"]).await;
    let stranger = env.task(None, &[]).await;

    assert!(readable(&env, &grandchild, "DF-3").await, "own task");
    assert!(readable(&env, &child, "DF-3").await, "child");
    assert!(readable(&env, &root, "DF-3").await, "grandchild");
    assert!(readable(&env, &grandchild, "DF-1").await, "three levels up");
    assert!(readable(&env, &grandchild, "DF-2").await, "parent");
    assert!(readable(&env, &reviewer, "DF-3").await, "dependency");
    assert!(!readable(&env, &grandchild, "DF-5").await, "dependent");
    assert!(!readable(&env, &grandchild, "DF-4").await, "sibling");
    assert!(!readable(&env, &stranger, "DF-1").await, "unrelated");
    // An unknown key looks like an unrelated task.
    assert_eq!(
        readable_task(&env.pool, stranger.id, "DF-999")
            .await
            .unwrap(),
        readable_task(&env.pool, stranger.id, "DF-1").await.unwrap()
    );
}

// Scenario of `iter3-task-tree`: a reviewer based on the implementation reads its artifacts.
#[tokio::test]
async fn a_task_reads_the_artifacts_of_its_base_task_but_not_the_reverse() {
    let env = env().await;
    let implementation = env.task(None, &[]).await;
    let reviewer = env.task(None, &[]).await;
    let other = env.task(None, &[]).await;
    sqlx::query("UPDATE tasks SET base_task_id = $2 WHERE id = $1")
        .bind(reviewer.id.as_uuid())
        .bind(implementation.id.as_uuid())
        .execute(&env.pool)
        .await
        .unwrap();

    assert!(readable(&env, &reviewer, "DF-1").await, "base task");
    assert!(!readable(&env, &implementation, "DF-2").await, "dependent");
    assert!(!readable(&env, &other, "DF-1").await, "unrelated");
}

#[tokio::test]
async fn the_child_ended_message_lists_the_artifacts_of_the_child_only() {
    let env = env().await;
    let parent = env.task(None, &[]).await;
    let child = env.task(Some(parent.id), &[]).await;
    let grandchild = env.task(Some(child.id), &[]).await;
    env.write(child.id, "findings.md", b"x", 50).await.unwrap();
    env.write(grandchild.id, "raw.md", b"x", 50).await.unwrap();
    let silent = env.task(Some(parent.id), &[]).await;

    cancel_task(&env.pool, child.id, human()).await.unwrap();
    cancel_task(&env.pool, silent.id, human()).await.unwrap();

    let messages = child_ended_messages(&env.pool, parent.id).await;
    assert_eq!(messages.len(), 2, "{messages:?}");
    let with = messages.iter().find(|m| m.contains("DF-2 ")).unwrap();
    assert!(
        with.contains("Artifacts: DF-2/findings.md\n")
            || with.ends_with("Artifacts: DF-2/findings.md"),
        "{with}"
    );
    assert!(!with.contains("raw.md"), "{with}");
    let without = messages.iter().find(|m| m.contains("DF-4 ")).unwrap();
    assert!(without.contains("Artifacts: none"), "{without}");
}

#[tokio::test]
async fn a_stored_artifact_appends_one_written_event_to_the_runs_transcript() {
    let env = env().await;
    let task = env.task(None, &[]).await;
    env.write(task.id, "findings.md", b"# Findings", 50)
        .await
        .unwrap();

    let events = env.written_events(task.id).await;

    assert_eq!(
        events,
        vec![serde_json::json!({
            "name": "findings.md", "kind": "ARTIFACT_KIND_TEXT", "mimeType": "text/markdown", "size": "10"
        })]
    );
}

#[tokio::test]
async fn replacing_an_artifact_appends_a_second_event_with_the_new_size() {
    let env = env().await;
    let task = env.task(None, &[]).await;
    env.write(task.id, "findings.md", b"# Findings", 50)
        .await
        .unwrap();
    env.write(task.id, "findings.md", b"# Findings 2", 50)
        .await
        .unwrap();

    let events = env.written_events(task.id).await;

    assert_eq!(events.len(), 2);
    assert_eq!(events[1]["size"], "12");
}

#[tokio::test]
async fn the_same_call_id_stores_one_event() {
    let env = env().await;
    let task = env.task(None, &[]).await;
    let call = uuid::Uuid::now_v7().to_string();
    env.write_call(task.id, "a.md", b"x", 50, &call)
        .await
        .unwrap();
    env.write_call(task.id, "a.md", b"x", 50, &call)
        .await
        .unwrap();

    assert_eq!(env.written_events(task.id).await.len(), 1);
}

#[tokio::test]
async fn text_previews_hold_the_first_640_bytes_of_text_artifacts_only() {
    let env = env().await;
    let task = env.task(None, &[]).await;
    let long = "a".repeat(700);
    env.write(task.id, "long.md", long.as_bytes(), 50)
        .await
        .unwrap();
    env.write(task.id, "short.md", b"hi", 50).await.unwrap();
    env.write(task.id, "pic.png", &png(), 50).await.unwrap();

    let previews = text_previews(&env.pool, task.id).await.unwrap();

    assert_eq!(previews.len(), 2);
    assert_eq!(previews["long.md"], long.as_bytes()[..640]);
    assert_eq!(previews["short.md"], b"hi");
}

#[tokio::test]
async fn a_write_rejected_by_the_count_limit_stores_no_event() {
    let env = env().await;
    let task = env.task(None, &[]).await;
    env.write(task.id, "a.md", b"x", 1).await.unwrap();
    env.write(task.id, "b.md", b"x", 1).await.unwrap_err();

    assert_eq!(env.written_events(task.id).await.len(), 1);
}

/// Whether the `content` column is NULL and the `blob_key` of one artifact row.
async fn row_key(pool: &PgPool, task: TaskId, name: &str) -> (bool, Option<String>) {
    sqlx::query_as(
        "SELECT content IS NULL, blob_key FROM task_artifacts WHERE task_id = $1 AND name = $2",
    )
    .bind(task.as_uuid())
    .bind(name)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// The stored blob keys of one artifact name.
async fn stored_keys(pool: &PgPool, task: TaskId, name: &str) -> Vec<String> {
    sqlx::query_scalar("SELECT key FROM stored_blobs WHERE key LIKE $1 ORDER BY key")
        .bind(format!("tasks/{task}/artifacts/{name}/%"))
        .fetch_all(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn writing_the_same_content_again_keeps_the_artifact_readable_and_replaces_its_key() {
    let env = env().await;
    let task = env.task(None, &[]).await;
    env.write(task.id, "findings.md", b"# Findings", 50)
        .await
        .unwrap();
    let (_, first_key) = row_key(&env.pool, task.id, "findings.md").await;

    env.write(task.id, "findings.md", b"# Findings", 50)
        .await
        .unwrap();

    let stored = read_artifact_content(&env.pool, task.id, "findings.md")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.content, b"# Findings");
    let (content_null, second_key) = row_key(&env.pool, task.id, "findings.md").await;
    assert!(
        content_null,
        "a write through the seam stores no content column"
    );
    assert_ne!(first_key, second_key, "every write gets a fresh key");
    assert_eq!(
        stored_keys(&env.pool, task.id, "findings.md").await,
        vec![second_key.unwrap()],
        "the replaced key is deleted"
    );
}

#[tokio::test]
async fn a_write_rejected_after_its_put_leaves_no_row_without_content() {
    let env = env().await;
    let task = env.task(None, &[]).await;
    env.write(task.id, "a.md", b"x", 1).await.unwrap();

    let err = env.write(task.id, "b.md", b"y", 1).await.unwrap_err();
    assert!(matches!(
        err,
        WriteArtifactError::Rejected(ArtifactError::TooMany(1))
    ));

    // The put landed before the metadata transaction refused the write: an unreferenced key
    // remains, which the sweep removes (design D13), and no row points at missing content.
    assert_eq!(stored_keys(&env.pool, task.id, "b.md").await.len(), 1);
    let referenced: Option<Option<String>> = sqlx::query_scalar(
        "SELECT blob_key FROM task_artifacts WHERE task_id = $1 AND name = 'b.md'",
    )
    .bind(task.id.as_uuid())
    .fetch_optional(&env.pool)
    .await
    .unwrap();
    assert_eq!(referenced, None, "no row for the rejected name");
    let still = read_artifact_content(&env.pool, task.id, "a.md")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(still.content, b"x");
}

#[tokio::test]
async fn two_concurrent_writers_of_one_name_leave_one_readable_artifact_and_no_orphaned_key() {
    let env = env().await;
    let task = env.task(None, &[]).await;

    let (a, b) = tokio::join!(
        env.write(task.id, "f.md", b"one", 50),
        env.write(task.id, "f.md", b"two", 50)
    );
    a.unwrap();
    b.unwrap();

    let stored = read_artifact_content(&env.pool, task.id, "f.md")
        .await
        .unwrap()
        .unwrap();
    assert!(
        stored.content == b"one" || stored.content == b"two",
        "one of the two contents: {:?}",
        stored.content
    );
    let (_, key) = row_key(&env.pool, task.id, "f.md").await;
    assert_eq!(
        stored_keys(&env.pool, task.id, "f.md").await,
        vec![key.unwrap()],
        "each writer deleted the key it replaced"
    );
}

#[tokio::test]
async fn a_row_with_only_content_from_the_previous_release_stays_readable() {
    let env = env().await;
    let task = env.task(None, &[]).await;
    sqlx::query(
        "INSERT INTO task_artifacts (task_id, name, kind, mime_type, size, content, sha256)\n         VALUES ($1, 'legacy.md', 'text', 'text/markdown', 6, $2, $3)",
    )
    .bind(task.id.as_uuid())
    .bind(&b"legacy"[..])
    .bind(sha256_hex(b"legacy"))
    .execute(&env.pool)
    .await
    .unwrap();

    let stored = read_artifact_content(&env.pool, task.id, "legacy.md")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.content, b"legacy");
    let previews = text_previews(&env.pool, task.id).await.unwrap();
    assert_eq!(previews["legacy.md"], b"legacy");
}

#[tokio::test]
async fn a_reader_whose_key_was_replaced_between_its_metadata_read_and_get_returns_the_new_content()
{
    let env = env().await;
    let task = env.task(None, &[]).await;
    env.write(task.id, "f.md", b"one", 50).await.unwrap();
    let (_, stale) = row_key(&env.pool, task.id, "f.md").await;
    let stale = stale.unwrap();

    // The replacement commits between the reader's metadata read and its get; the old key is
    // deleted with it.
    env.write(task.id, "f.md", b"two", 50).await.unwrap();

    let store = PgBlobStore::new(env.pool.clone());
    let content = artifact_content(&store, &env.pool, task.id, "f.md", Some(&stale))
        .await
        .unwrap();
    assert_eq!(content, b"two");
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
    let env = env().await;
    let task = env.task(None, &[]).await;
    let limits = ArtifactsConfig::default();
    let sniffed = check_artifact("findings.md", b"# Findings", &limits).unwrap();
    let new = NewArtifact {
        task_id: task.id,
        run_id: env.run(task.id).await,
        call_id: "call-1",
        name: "findings.md",
        sniffed: &sniffed,
        content: b"# Findings",
        max_per_task: 50,
    };
    // The put landed, then the sweep removed the key before the metadata transaction.
    let key = BlobKey::artifact(task.id, "findings.md");
    crate::blob_store::put(&env.pool, &key, b"# Findings")
        .await
        .unwrap();
    crate::blob_store::delete(&env.pool, &key).await.unwrap();

    let error = super::write_artifact_tx(&env.pool, &new, &key)
        .await
        .unwrap_err();

    assert!(
        matches!(
            &error,
            WriteArtifactError::Db(crate::pool::DbError::BlobKeyGone(k)) if k == key.as_str()
        ),
        "{error}"
    );
    assert!(
        list_artifacts(&env.pool, task.id).await.unwrap().is_empty(),
        "the failed commit wrote no row"
    );
}

// Design D13, step 2: the writer puts again under a fresh key when the sweep took the first one.
#[tokio::test]
async fn a_writer_whose_key_was_swept_puts_again_under_a_fresh_key() {
    let env = env().await;
    let task = env.task(None, &[]).await;
    let store = SweepingStore {
        inner: PgBlobStore::new(env.pool.clone()),
        swept: std::sync::atomic::AtomicBool::new(false),
    };
    let limits = ArtifactsConfig::default();
    let sniffed = check_artifact("findings.md", b"# Findings", &limits).unwrap();

    let meta = super::write_artifact_with(
        &store,
        &env.pool,
        NewArtifact {
            task_id: task.id,
            run_id: env.run(task.id).await,
            call_id: "call-1",
            name: "findings.md",
            sniffed: &sniffed,
            content: b"# Findings",
            max_per_task: 50,
        },
    )
    .await
    .unwrap();

    assert_eq!(meta.name, "findings.md");
    let stored = read_artifact_content(&env.pool, task.id, "findings.md")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.content, b"# Findings");
    assert_eq!(
        stored_keys(&env.pool, task.id, "findings.md").await.len(),
        1,
        "the swept key is gone, the key of the retry stays"
    );
}
