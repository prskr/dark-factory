//! Tests of the export reads (change `task-retention`, section 6.2, design D11): the admission
//! with its audit entry and lease, the renewal and outcome rules, and the content reads that
//! ignore `deleted_at` after the admission.

use df_core::{PersonaId, Principal, ProjectId, RunId, UserId};
use df_proto::transcript::v1::event;
use df_proto::transcript::v1::principal;
use df_proto::transcript::v1::{
    AgentMessageChunk, AgentThoughtChunk, ContentBlock, Event, HumanPrincipal,
    Principal as ProtoPrincipal, ToolCall, UserMessage,
};
use jiff::Timestamp;
use jiff_sqlx::ToSqlx;
use sqlx::PgPool;
use uuid::Uuid;

use super::*;
use crate::tasks::tests::{new_task, seed_project_and_persona};
use crate::tasks::{TaskRow, create_task};

struct Env {
    pool: PgPool,
    project: ProjectId,
    persona: PersonaId,
}

async fn env() -> Env {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let key: df_core::ProjectKey = "DF".parse().unwrap();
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
    async fn task(&self) -> TaskRow {
        create_task(&self.pool, new_task(self.project, self.persona, Some("T")))
            .await
            .unwrap()
            .0
    }

    /// A run of the task with the given number, state and outcome.
    async fn run(&self, task: &TaskRow, number: i64, state: &str, outcome: Option<&str>) -> RunId {
        let id = RunId::new();
        sqlx::query(
            "INSERT INTO runs (id, task_id, number, state, outcome, started_at, ended_at)
             VALUES ($1, $2, $3, $4, $5, now(), CASE WHEN $4 = 'succeeded' THEN now() END)",
        )
        .bind(id.as_uuid())
        .bind(task.id.as_uuid())
        .bind(number)
        .bind(state)
        .bind(outcome)
        .execute(&self.pool)
        .await
        .unwrap();
        id
    }

    /// A gateway usage record of the run.
    async fn usage(&self, run: RunId, model: &str, input: i64, output: i64) {
        sqlx::query(
            "INSERT INTO model_usage (request_id, run_id, recorded_at, model, wire_api,
                                      input_tokens, output_tokens, cache_read_tokens,
                                      cache_write_tokens, usage_known)
             VALUES ($1, $2, now(), $3, 'anthropic-messages', $4, $5, 0, 0, true)",
        )
        .bind(Uuid::now_v7())
        .bind(run.as_uuid())
        .bind(model)
        .bind(input)
        .bind(output)
        .execute(&self.pool)
        .await
        .unwrap();
    }

    /// Stores the event as the control plane does and returns the item id it created or changed.
    async fn event(&self, task: &TaskRow, run: RunId, seq: u64, event: Event) -> i64 {
        crate::transcript::testing::store_event(&self.pool, task.id, run, seq, event)
            .await
            .unwrap()
            .expect("a new event")
    }

    /// An artifact row of the previous release, with its content in the row.
    async fn content_artifact(&self, task: &TaskRow, name: &str, content: &str) {
        sqlx::query(
            "INSERT INTO task_artifacts (task_id, name, kind, mime_type, size, content, sha256)
             VALUES ($1, $2, 'text', 'text/markdown', $3, convert_to($4, 'UTF8'), $5)",
        )
        .bind(task.id.as_uuid())
        .bind(name)
        .bind(i64::try_from(content.len()).unwrap())
        .bind(content)
        .bind(crate::blobs::sha256_hex(content.as_bytes()))
        .execute(&self.pool)
        .await
        .unwrap();
    }

    /// Deletes the task as a board member would; the task must be deletable.
    async fn delete(&self, task: &TaskRow) {
        sqlx::query("UPDATE tasks SET status = 'completed' WHERE id = $1")
            .bind(task.id.as_uuid())
            .execute(&self.pool)
            .await
            .unwrap();
        let mut tx = self.pool.begin().await.unwrap();
        crate::task_retention::delete_task(
            &mut tx,
            &task.key,
            &Principal::human(UserId::new(), "Peter"),
            crate::task_retention::DeletePolicy::Manual,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }
}

fn human(name: &str) -> ProtoPrincipal {
    ProtoPrincipal {
        kind: Some(principal::Kind::Human(HumanPrincipal {
            user_id: "u-1".into(),
            display_name: name.into(),
        })),
    }
}

fn user_message(text: &str) -> Event {
    Event {
        schema_version: 1,
        occurred_at: None,
        turn_id: "t1".into(),
        kind: Some(event::Kind::UserMessage(UserMessage {
            prompt_id: "p-1".into(),
            author: Some(human("Peter")),
            content: vec![ContentBlock::text(text)],
        })),
    }
}

fn agent_chunk(message: &str, text: &str) -> Event {
    Event {
        schema_version: 1,
        occurred_at: None,
        turn_id: "t1".into(),
        kind: Some(event::Kind::AgentMessageChunk(AgentMessageChunk {
            message_id: message.into(),
            content: Some(ContentBlock::text(text)),
        })),
    }
}

fn thought_chunk(message: &str, text: &str) -> Event {
    Event {
        schema_version: 1,
        occurred_at: None,
        turn_id: "t1".into(),
        kind: Some(event::Kind::AgentThoughtChunk(AgentThoughtChunk {
            message_id: message.into(),
            content: Some(ContentBlock::text(text)),
        })),
    }
}

fn tool_call(call: &str) -> Event {
    Event {
        schema_version: 1,
        occurred_at: None,
        turn_id: "t1".into(),
        kind: Some(event::Kind::ToolCall(ToolCall {
            tool_call_id: call.into(),
            title: "Read".into(),
            ..Default::default()
        })),
    }
}

fn principal() -> Principal {
    Principal::human(UserId::new(), "Peter")
}

/// PostgreSQL stores `timestamptz` with microsecond precision; a Rust `Timestamp` carries
/// nanoseconds, so a stored time equals the computed one up to a microsecond.
#[track_caller]
fn assert_time_eq(actual: Timestamp, expected: Timestamp) {
    let diff = (actual - expected).abs();
    assert!(
        diff <= SignedDuration::from_micros(1),
        "{actual} != {expected}"
    );
}

// Scenario "Export audited" (spec "Export audit") and the admission of design D11: one
// transaction reads the manifest data, the item bound and the artifact list, writes the
// `task.export` audit entry and inserts the lease.
#[tokio::test]
async fn the_admission_reads_the_manifest_and_writes_the_audit_entry_and_the_lease() {
    let env = env().await;
    let task = env.task().await;
    let run = env.run(&task, 1, "succeeded", Some("end_turn")).await;
    env.usage(run, "test-model", 100, 20).await;
    env.usage(run, "test-model", 50, 5).await;
    let first = env
        .event(&task, run, 1, user_message("Fix the backup"))
        .await;
    let second = env
        .event(&task, run, 2, agent_chunk("m1", "I will look"))
        .await;
    env.event(&task, run, 3, agent_chunk("m1", " at it.")).await;
    env.content_artifact(&task, "findings.md", "# Findings")
        .await;
    let now = Timestamp::now();

    let admission = admit_export(&env.pool, &task.key, &principal(), now)
        .await
        .unwrap();

    assert_eq!(admission.task_id, task.id);
    assert_eq!(admission.key, task.key);
    let manifest = &admission.manifest;
    assert_eq!(manifest.key, task.key.to_string());
    assert_eq!(manifest.kind, "task");
    assert_eq!(manifest.title, "T");
    assert_eq!(
        manifest.description,
        "The nightly backup job sometimes runs twice. It started last week."
    );
    assert_eq!(manifest.persona, "linus");
    assert_eq!(manifest.project, "DF");
    assert_eq!(manifest.status, "queued");
    assert_eq!(manifest.parent_key, None);
    assert_eq!(manifest.pr_url, None);
    assert_eq!(manifest.runs.len(), 1);
    let run = &manifest.runs[0];
    assert_eq!(run.number, 1);
    assert_eq!(run.outcome.as_deref(), Some("end_turn"));
    assert!(run.ended_at.is_some());
    assert_eq!(
        run.usage,
        vec![ExportModelUsage {
            model: "test-model".into(),
            input_tokens: 150,
            output_tokens: 25,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
        }]
    );
    // The item bound is the highest item id at the start; the joined chunks share one item.
    assert_eq!(admission.item_bound, second);
    assert!(admission.item_bound >= first);
    assert_eq!(
        admission.artifacts,
        vec![ExportArtifact {
            name: "findings.md".into(),
            blob_key: None,
        }]
    );

    // The audit entry of design D10.
    let (resource_id, details): (String, serde_json::Value) =
        sqlx::query_as("SELECT resource_id, details FROM audit_log WHERE action = 'task.export'")
            .fetch_one(&env.pool)
            .await
            .unwrap();
    assert_eq!(resource_id, task.key.to_string());
    assert_eq!(
        details,
        serde_json::json!({
            "kind": "task",
            "project": "DF",
            "format_version": FORMAT_VERSION,
            "item_bound": admission.item_bound,
        })
    );

    // The lease lives for LEASE_TTL from the admission.
    let expires_at: jiff_sqlx::Timestamp =
        sqlx::query_scalar("SELECT expires_at FROM task_export_leases WHERE id = $1")
            .bind(admission.lease_id)
            .fetch_one(&env.pool)
            .await
            .unwrap();
    let expires_at: Timestamp = expires_at.into();
    assert_time_eq(expires_at, now + LEASE_TTL);
}

// Scenario "Export of a deleted task" (spec "Export of one task"): the admission refuses a
// deleted task; an unknown key is not found.
#[tokio::test]
async fn the_admission_refuses_a_deleted_task_and_an_unknown_key() {
    let env = env().await;
    let task = env.task().await;
    env.run(&task, 1, "succeeded", Some("end_turn")).await;
    env.delete(&task).await;

    let error = admit_export(&env.pool, &task.key, &principal(), Timestamp::now())
        .await
        .unwrap_err();
    assert!(
        matches!(&error, DbError::TaskDeleted(key) if *key == task.key),
        "{error}"
    );

    let unknown: TaskKey = "DF-99".parse().unwrap();
    let error = admit_export(&env.pool, &unknown, &principal(), Timestamp::now())
        .await
        .unwrap_err();
    assert!(matches!(&error, DbError::NotFound(_)), "{error}");
}

// Scenario "Description cleared by a deletion" (spec "Export survives a deletion"): a deletion
// committed right after the admission leaves the manifest intact, and the content reads by task
// id still serve the export because they do not filter `deleted_at`.
#[tokio::test]
async fn a_deletion_after_the_admission_leaves_the_manifest_and_the_reads_intact() {
    let env = env().await;
    let task = env.task().await;
    let run = env.run(&task, 1, "succeeded", Some("end_turn")).await;
    env.event(&task, run, 1, user_message("Fix the backup"))
        .await;
    env.content_artifact(&task, "findings.md", "# Findings")
        .await;
    let store = crate::blobs::TranscriptBlobs::new(env.pool.clone());
    let sha = store.put("image/png", b"png-bytes").await.unwrap();
    sqlx::query("INSERT INTO blob_refs (task_id, sha256) VALUES ($1, $2)")
        .bind(task.id.as_uuid())
        .bind(&sha)
        .execute(&env.pool)
        .await
        .unwrap();
    let admission = admit_export(&env.pool, &task.key, &principal(), Timestamp::now())
        .await
        .unwrap();
    let description = admission.manifest.description.clone();

    env.delete(&task).await;

    // The tombstone cleared the row, but the manifest holds what the admission read.
    let cleared: String = sqlx::query_scalar("SELECT description FROM tasks WHERE id = $1")
        .bind(task.id.as_uuid())
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(cleared, "");
    assert_eq!(admission.manifest.description, description);
    assert!(!description.is_empty());

    // The reads ignore `deleted_at`: the export completes with the admitted content.
    let items = export_items_page(&env.pool, task.id, 0, admission.item_bound, 100)
        .await
        .unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].kind, "user_message");
    let content = read_export_artifact(&env.pool, task.id, &admission.artifacts[0])
        .await
        .unwrap();
    assert_eq!(content, b"# Findings");
    assert_eq!(
        export_blob_hashes(&env.pool, task.id).await.unwrap(),
        vec![sha]
    );
}

// The renewal of design D11: only an unexpired, open lease on a task without `purge_started_at`
// is extended, under the task row lock.
#[tokio::test]
async fn the_renewal_extends_only_a_live_lease_on_a_task_without_a_purge() {
    let env = env().await;
    let task = env.task().await;
    let now = Timestamp::now();
    let admission = admit_export(&env.pool, &task.key, &principal(), now)
        .await
        .unwrap();

    // A renewal within the TTL extends the lease.
    let later = now + SignedDuration::from_mins(1);
    assert!(
        renew_lease(&env.pool, admission.lease_id, later)
            .await
            .unwrap()
    );
    let expires_at: jiff_sqlx::Timestamp =
        sqlx::query_scalar("SELECT expires_at FROM task_export_leases WHERE id = $1")
            .bind(admission.lease_id)
            .fetch_one(&env.pool)
            .await
            .unwrap();
    assert_time_eq(Timestamp::from(expires_at), later + LEASE_TTL);

    // An expired lease is not renewed.
    let too_late = later + LEASE_TTL + SignedDuration::from_secs(1);
    assert!(
        !renew_lease(&env.pool, admission.lease_id, too_late)
            .await
            .unwrap()
    );

    // A task the purge claimed refuses the renewal.
    let other = env.task().await;
    let admission = admit_export(&env.pool, &other.key, &principal(), now)
        .await
        .unwrap();
    sqlx::query("UPDATE tasks SET purge_started_at = $2 WHERE id = $1")
        .bind(other.id.as_uuid())
        .bind(now.to_sqlx())
        .execute(&env.pool)
        .await
        .unwrap();
    assert!(
        !renew_lease(&env.pool, admission.lease_id, now)
            .await
            .unwrap()
    );

    // An ended lease is not renewed, and an unknown lease is refused.
    let third = env.task().await;
    let admission = admit_export(&env.pool, &third.key, &principal(), now)
        .await
        .unwrap();
    record_outcome(&env.pool, admission.lease_id, LeaseOutcome::Finished, now)
        .await
        .unwrap();
    assert!(
        !renew_lease(&env.pool, admission.lease_id, now)
            .await
            .unwrap()
    );
    assert!(!renew_lease(&env.pool, Uuid::now_v7(), now).await.unwrap());
}

// The outcome of design D11: `finished_at` on success, `failed_at` on an abort.
#[tokio::test]
async fn the_outcome_marks_the_lease_finished_or_failed() {
    let env = env().await;
    let task = env.task().await;
    let now = Timestamp::now();
    let admission = admit_export(&env.pool, &task.key, &principal(), now)
        .await
        .unwrap();
    record_outcome(&env.pool, admission.lease_id, LeaseOutcome::Finished, now)
        .await
        .unwrap();
    let (finished, failed): (Option<jiff_sqlx::Timestamp>, Option<jiff_sqlx::Timestamp>) =
        sqlx::query_as("SELECT finished_at, failed_at FROM task_export_leases WHERE id = $1")
            .bind(admission.lease_id)
            .fetch_one(&env.pool)
            .await
            .unwrap();
    assert!(finished.is_some());
    assert!(failed.is_none());

    let other = env.task().await;
    let admission = admit_export(&env.pool, &other.key, &principal(), now)
        .await
        .unwrap();
    record_outcome(&env.pool, admission.lease_id, LeaseOutcome::Failed, now)
        .await
        .unwrap();
    let (finished, failed): (Option<jiff_sqlx::Timestamp>, Option<jiff_sqlx::Timestamp>) =
        sqlx::query_as("SELECT finished_at, failed_at FROM task_export_leases WHERE id = $1")
            .bind(admission.lease_id)
            .fetch_one(&env.pool)
            .await
            .unwrap();
    assert!(finished.is_none());
    assert!(failed.is_some());
}

// The paged read of design D11: items by id up to the bound, in id order, with their run
// numbers, each in its current state; items above the bound stay out.
#[tokio::test]
async fn the_items_page_reads_by_id_up_to_the_bound_in_order() {
    let env = env().await;
    let task = env.task().await;
    let run1 = env.run(&task, 1, "succeeded", Some("end_turn")).await;
    let run2 = env.run(&task, 2, "succeeded", Some("end_turn")).await;
    let id1 = env.event(&task, run1, 1, user_message("first")).await;
    let id2 = env.event(&task, run1, 2, agent_chunk("m1", "answer")).await;
    let id3 = env.event(&task, run2, 1, user_message("second")).await;
    let id4 = env.event(&task, run2, 2, tool_call("c1")).await;

    // One page holds the first two items, in id order, with their run numbers.
    let page = export_items_page(&env.pool, task.id, 0, id4, 2)
        .await
        .unwrap();
    assert_eq!(
        page.iter().map(|i| i.id).collect::<Vec<_>>(),
        vec![id1, id2]
    );
    assert_eq!(page[0].run_number, 1);
    assert_eq!(page[1].run_number, 1);
    assert_eq!(page[0].kind, "user_message");
    assert_eq!(page[0].state, "complete");
    assert_eq!(page[0].schema_version, 1);
    assert!(page[0].payload.get("userMessage").is_some());

    // The next page continues after the last id.
    let page = export_items_page(&env.pool, task.id, id2, id4, 2)
        .await
        .unwrap();
    assert_eq!(
        page.iter().map(|i| i.id).collect::<Vec<_>>(),
        vec![id3, id4]
    );
    assert_eq!(page[0].run_number, 2);

    // The bound of the admission leaves the later items out.
    let page = export_items_page(&env.pool, task.id, 0, id2, 100)
        .await
        .unwrap();
    assert_eq!(
        page.iter().map(|i| i.id).collect::<Vec<_>>(),
        vec![id1, id2]
    );

    // Each item is read in its current state: a draft that grew since the admission.
    env.event(&task, run1, 3, agent_chunk("m1", " grown")).await;
    let page = export_items_page(&env.pool, task.id, 0, id4, 100)
        .await
        .unwrap();
    let item = page.iter().find(|i| i.id == id2).unwrap();
    assert_eq!(item.state, "streaming");
    let text = item.payload["agentMessage"]["content"][0]["text"]["text"]
        .as_str()
        .unwrap();
    assert_eq!(text, "answer grown");
}

// The message read for `conversation.md` (design D11): only the user and agent message items.
#[tokio::test]
async fn the_message_items_page_returns_only_user_and_agent_messages() {
    let env = env().await;
    let task = env.task().await;
    let run = env.run(&task, 1, "succeeded", Some("end_turn")).await;
    let user = env.event(&task, run, 1, user_message("question")).await;
    let agent = env.event(&task, run, 2, agent_chunk("m1", "answer")).await;
    env.event(&task, run, 3, thought_chunk("m2", "thinking"))
        .await;
    env.event(&task, run, 4, tool_call("c1")).await;

    let page = export_message_items_page(&env.pool, task.id, 0, i64::MAX, 100)
        .await
        .unwrap();
    assert_eq!(
        page.iter().map(|i| i.id).collect::<Vec<_>>(),
        vec![user, agent]
    );
    assert_eq!(page[0].kind, "user_message");
    assert_eq!(page[1].kind, "agent_message");
}

// The artifact read of design D11/D13: through the blob store when the row has a `blob_key`,
// else the `content` column; a key or row gone while the export runs is an error, not a
// re-read.
#[tokio::test]
async fn the_artifact_read_uses_the_blob_key_or_the_content_column_and_fails_when_gone() {
    let env = env().await;
    let task = env.task().await;

    // A row of the previous release carries its content in the row.
    env.content_artifact(&task, "old.md", "# Old").await;
    let old = ExportArtifact {
        name: "old.md".into(),
        blob_key: None,
    };
    assert_eq!(
        read_export_artifact(&env.pool, task.id, &old)
            .await
            .unwrap(),
        b"# Old"
    );

    // A row written now carries a blob key.
    let key = BlobKey::artifact(task.id, "new.md");
    PgBlobStore::new(env.pool.clone())
        .put(&key, bytes::Bytes::from_static(b"# New"))
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO task_artifacts (task_id, name, kind, mime_type, size, content, sha256, blob_key)
         VALUES ($1, 'new.md', 'text', 'text/markdown', 5, NULL, $2, $3)",
    )
    .bind(task.id.as_uuid())
    .bind(crate::blobs::sha256_hex(b"# New"))
    .bind(key.as_str())
    .execute(&env.pool)
    .await
    .unwrap();
    let new = ExportArtifact {
        name: "new.md".into(),
        blob_key: Some(key.as_str().to_owned()),
    };
    assert_eq!(
        read_export_artifact(&env.pool, task.id, &new)
            .await
            .unwrap(),
        b"# New"
    );

    // The key gone (the artifact was replaced while the export runs) is an error.
    PgBlobStore::new(env.pool.clone())
        .delete(&key)
        .await
        .unwrap();
    let error = read_export_artifact(&env.pool, task.id, &new)
        .await
        .unwrap_err();
    assert!(matches!(&error, DbError::InvalidData(_)), "{error}");

    // The row gone (the purge removed it) is an error too.
    let missing = ExportArtifact {
        name: "gone.md".into(),
        blob_key: None,
    };
    let error = read_export_artifact(&env.pool, task.id, &missing)
        .await
        .unwrap_err();
    assert!(matches!(&error, DbError::InvalidData(_)), "{error}");
}

// The blob list of design D11: the hashes of the task's `blob_refs`, sorted; a task without
// references has none.
#[tokio::test]
async fn the_blob_hashes_come_from_the_blob_refs() {
    let env = env().await;
    let task = env.task().await;
    assert!(
        export_blob_hashes(&env.pool, task.id)
            .await
            .unwrap()
            .is_empty()
    );

    let store = crate::blobs::TranscriptBlobs::new(env.pool.clone());
    let a = store.put("image/png", b"a").await.unwrap();
    let b = store.put("image/png", b"b").await.unwrap();
    for sha in [&b, &a] {
        sqlx::query("INSERT INTO blob_refs (task_id, sha256) VALUES ($1, $2)")
            .bind(task.id.as_uuid())
            .bind(sha)
            .execute(&env.pool)
            .await
            .unwrap();
    }
    let mut expected = vec![a, b];
    expected.sort();
    assert_eq!(
        export_blob_hashes(&env.pool, task.id).await.unwrap(),
        expected
    );
}
