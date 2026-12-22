//! Tests of the purge steps (change `task-retention`, section 4.1, design D5 step 2, D2, D4,
//! D6, D11, D13): every step is idempotent, the usage batches keep the totals exact across a
//! crash, the purge claim serializes with an export lease renewal on the task row lock, and the
//! sweep of unreferenced stored blob keys respects its 24-hour threshold and the references.

use df_core::{RunId, TaskId, TaskStatus};
use jiff::{SignedDuration, Timestamp};
use jiff_sqlx::ToSqlx;
use sqlx::PgPool;

use super::*;
use crate::blob_store::BlobKey;
use crate::task_retention::purge::{
    BATCH_SIZE, PurgeCounts, claim_purge, mark_purged, purge_blob_refs, purge_candidates,
    purge_content, purge_model_usage, remove_expired_leases, sweep_stored_blobs,
};

/// A row of `model_usage_totals` as the purge test reads it.
type TotalsRow = (Option<Uuid>, Option<String>, String, i64, i64, i64);

/// A completed task with a succeeded run and one row of content in every purged table, deleted
/// with `delete_task` afterwards, plus a routine whose last task is the deleted one (D2: the
/// link stays valid against the tombstone).
struct Seeded {
    task: TaskRow,
    run: RunId,
    routine: Uuid,
}

/// The event of one turn start, stored as a transcript item.
async fn store_turn_started(pool: &PgPool, task: TaskId, run: RunId, seq: u64) {
    let event = df_proto::transcript::v1::Event {
        schema_version: 1,
        kind: Some(df_proto::transcript::v1::event::Kind::TurnStarted(
            df_proto::transcript::v1::TurnStarted::default(),
        )),
        ..Default::default()
    };
    crate::transcript::testing::store_event(pool, task, run, seq, event)
        .await
        .unwrap();
}

/// One usage record of the run.
async fn usage_row(
    pool: &PgPool,
    run: RunId,
    model: &str,
    wire_api: &str,
    known: bool,
    input: i64,
) {
    sqlx::query(
        "INSERT INTO model_usage (request_id, run_id, recorded_at, model, wire_api, usage_known, input_tokens)\n         VALUES ($1, $2, now(), $3, $4, $5, $6)",
    )
    .bind(Uuid::now_v7())
    .bind(run.as_uuid())
    .bind(model)
    .bind(wire_api)
    .bind(known)
    .bind(input)
    .execute(pool)
    .await
    .unwrap();
}

/// One minion usage record of the task.
async fn minion_usage_row(
    pool: &PgPool,
    task: TaskId,
    job: &str,
    model: Option<&str>,
    known: bool,
    input: i64,
) {
    sqlx::query(
        "INSERT INTO model_usage (request_id, caller_kind, minion_job, task_id, recorded_at, model, wire_api, usage_known, input_tokens)\n         VALUES ($1, 'minion', $2, $3, now(), $4, 'openai-chat', $5, $6)",
    )
    .bind(Uuid::now_v7())
    .bind(job)
    .bind(task.as_uuid())
    .bind(model)
    .bind(known)
    .bind(input)
    .execute(pool)
    .await
    .unwrap();
}

/// A completed task with a succeeded run and content in every purged table, then deleted.
#[expect(
    clippy::too_many_lines,
    reason = "seeds one row of every purged table, each insert next to the others"
)]
async fn deleted_task_with_content(env: &Env) -> Seeded {
    let task = env.task_in(None, TaskStatus::Completed).await;
    let run = env.run(&task, 1, "succeeded").await;
    let pool = &env.pool;

    store_turn_started(pool, task.id, run, 1).await;
    sqlx::query(
        "INSERT INTO tool_calls (call_id, run_id, tool_name, arguments) VALUES ($1, $2, 'read', '{}')",
    )
    .bind(Uuid::now_v7())
    .bind(run.as_uuid())
    .execute(pool)
    .await
    .unwrap();
    usage_row(pool, run, "m1", "anthropic-messages", true, 10).await;
    usage_row(pool, run, "m1", "anthropic-messages", true, 20).await;
    usage_row(pool, run, "m1", "anthropic-messages", false, 0).await;
    sqlx::query(
        "INSERT INTO model_usage (request_id, caller_kind, minion_job, task_id, recorded_at, model, wire_api, usage_known, input_tokens)\n         VALUES ($1, 'minion', 'task-title', $2, now(), NULL, 'openai-chat', true, 5)",
    )
    .bind(Uuid::now_v7())
    .bind(task.id.as_uuid())
    .execute(pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO task_messages (id, task_id, author, content) VALUES ($1, $2, $3, $4)")
        .bind(Uuid::now_v7())
        .bind(task.id.as_uuid())
        .bind(serde_json::to_value(manual()).unwrap())
        .bind(serde_json::json!({ "text": "hi" }))
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO task_summaries (task_id, covers_through, text) VALUES ($1, 1, 'summary')",
    )
    .bind(task.id.as_uuid())
    .execute(pool)
    .await
    .unwrap();

    let artifact_key = BlobKey::artifact(task.id, "findings.md");
    crate::blob_store::put(pool, &artifact_key, b"# Findings")
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO task_artifacts (task_id, name, kind, mime_type, size, content, sha256, blob_key)\n         VALUES ($1, 'findings.md', 'text', 'text/markdown', 10, NULL, $2, $3)",
    )
    .bind(task.id.as_uuid())
    .bind(crate::blobs::sha256_hex(b"# Findings"))
    .bind(artifact_key.as_str())
    .execute(pool)
    .await
    .unwrap();
    let state_key = BlobKey::session_state(task.id);
    crate::blob_store::put(pool, &state_key, b"archive")
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO task_session_states (task_id, run_id, harness_session_id, data, size_bytes, blob_key, updated_at)\n         VALUES ($1, $2, 's1', NULL, 7, $3, now())",
    )
    .bind(task.id.as_uuid())
    .bind(run.as_uuid())
    .bind(state_key.as_str())
    .execute(pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO mcp_calls (call_id, run_id, server_name, tool, outcome, started_at, duration_ms, request_bytes, response_bytes)\n         VALUES ($1, $2, 'srv', 'tool', 'ok', now(), 1, 1, 1)",
    )
    .bind(Uuid::now_v7())
    .bind(run.as_uuid())
    .execute(pool)
    .await
    .unwrap();
    let request_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO agent_requests (id, task_id, run_id, kind, payload, fingerprint)\n         VALUES ($1, $2, $3, 'question', '{}', 'fp')",
    )
    .bind(request_id)
    .bind(task.id.as_uuid())
    .bind(run.as_uuid())
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO push_check_exceptions (task_id, fingerprint, request_id) VALUES ($1, 'fp2', $2)",
    )
    .bind(task.id.as_uuid())
    .bind(request_id)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO git_pushes (push_id, run_id, gateway_pod, verdict) VALUES ($1, $2, 'pod', 'accepted')",
    )
    .bind(Uuid::now_v7())
    .bind(run.as_uuid())
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO run_skills (run_id, name, version, files) VALUES ($1, 'skill', '1', '[]')",
    )
    .bind(run.as_uuid())
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO run_memory_context (run_id, block, memory_on) VALUES ($1, 'block', false)",
    )
    .bind(run.as_uuid())
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO egress_allowlist (id, scope, task_id, kind, host, port)\n         VALUES ($1, 'task', $2, 'http-host', 'example.org', 443)",
    )
    .bind(Uuid::now_v7())
    .bind(task.id.as_uuid())
    .execute(pool)
    .await
    .unwrap();
    let sha = crate::blobs::TranscriptBlobs::new(pool.clone())
        .put("text/plain", b"blob")
        .await
        .unwrap();
    sqlx::query("INSERT INTO blob_refs (task_id, sha256) VALUES ($1, $2)")
        .bind(task.id.as_uuid())
        .bind(&sha)
        .execute(pool)
        .await
        .unwrap();

    // A routine whose last task is this one (D2: the link to the tombstone stays).
    let routine = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO routines (id, project_id, name, persona_id, prompt, schedule, last_task_id)\n         VALUES ($1, $2, 'nightly', $3, 'prompt', '* * * * *', $4)",
    )
    .bind(routine)
    .bind(env.project.as_uuid())
    .bind(env.persona.as_uuid())
    .bind(task.id.as_uuid())
    .execute(pool)
    .await
    .unwrap();

    let mut tx = pool.begin().await.unwrap();
    delete_task(&mut tx, &task.key, &manual(), DeletePolicy::Manual)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    Seeded { task, run, routine }
}

/// The rows of `table` that still belong to the task (through `column`).
async fn rows_of(pool: &PgPool, table: &str, column: &str, task: TaskId) -> i64 {
    // The table and column names are fixed by the tests that call this helper.
    let sql = sqlx::AssertSqlSafe(format!("SELECT count(*) FROM {table} WHERE {column} = $1"));
    sqlx::query_scalar(sql)
        .bind(task.as_uuid())
        .fetch_one(pool)
        .await
        .unwrap()
}

/// The rows of a run-scoped `table` that still belong to the task's runs.
async fn run_rows_of(pool: &PgPool, table: &str, task: TaskId) -> i64 {
    let sql = sqlx::AssertSqlSafe(format!(
        "SELECT count(*) FROM {table} WHERE run_id IN (SELECT id FROM runs WHERE task_id = $1)"
    ));
    sqlx::query_scalar(sql)
        .bind(task.as_uuid())
        .fetch_one(pool)
        .await
        .unwrap()
}

/// Purges the task completely, as the scan does (without the volume).
async fn purge_fully(env: &Env, task: TaskId, now: Timestamp) -> PurgeCounts {
    assert!(claim_purge(&env.pool, task, now).await.unwrap());
    let counts = purge_content(&env.pool, task, || false).await.unwrap();
    purge_blob_refs(&env.pool, task).await.unwrap();
    mark_purged(&env.pool, task, now).await.unwrap();
    counts
}

// Scenario "Purge after delete": every content table of the task is emptied, the stored content
// goes with it, the usage sums stay in `model_usage_totals`, the blob itself stays (contract
// release, D6), the routine keeps its link to the tombstone (D2) and the tombstone is marked
// purged.
#[expect(
    clippy::too_many_lines,
    reason = "asserts every purged table and the kept totals in one scenario"
)]
#[tokio::test]
async fn the_purge_removes_the_content_of_a_deleted_task_and_marks_it_purged() {
    let env = env().await;
    let seeded = deleted_task_with_content(&env).await;
    let deleted_at = Timestamp::now();
    let now = deleted_at + SignedDuration::from_mins(20);

    // Deleted just now: the 15-minute delay (D5) keeps it out of the selection.
    assert!(
        purge_candidates(&env.pool, deleted_at)
            .await
            .unwrap()
            .is_empty()
    );
    let candidates = purge_candidates(&env.pool, now).await.unwrap();
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].key, seeded.task.key);

    let counts = purge_fully(&env, seeded.task.id, now).await;

    assert_eq!(
        counts,
        PurgeCounts {
            transcript_items: 1,
            tool_calls: 1,
            usage_records: 4,
            // The initial prompt of the task and the seeded message.
            messages: 2,
            summaries: 1,
            artifacts: 1,
            session_states: 1,
            mcp_calls: 1,
            agent_requests: 1,
            git_pushes: 1,
            run_skills: 1,
            run_memory_context: 1,
            egress_rules: 1,
        }
    );
    assert_eq!(
        rows_of(&env.pool, "transcript_items", "task_id", seeded.task.id).await,
        0
    );
    assert_eq!(
        run_rows_of(&env.pool, "tool_calls", seeded.task.id).await,
        0
    );
    assert_eq!(
        rows_of(&env.pool, "model_usage", "task_id", seeded.task.id).await,
        0
    );
    assert_eq!(
        run_rows_of(&env.pool, "model_usage", seeded.task.id).await,
        0
    );
    assert_eq!(
        rows_of(&env.pool, "task_messages", "task_id", seeded.task.id).await,
        0
    );
    assert_eq!(
        rows_of(&env.pool, "task_summaries", "task_id", seeded.task.id).await,
        0
    );
    assert_eq!(
        rows_of(&env.pool, "task_artifacts", "task_id", seeded.task.id).await,
        0
    );
    assert_eq!(
        rows_of(&env.pool, "task_session_states", "task_id", seeded.task.id).await,
        0
    );
    assert_eq!(run_rows_of(&env.pool, "mcp_calls", seeded.task.id).await, 0);
    assert_eq!(
        rows_of(&env.pool, "agent_requests", "task_id", seeded.task.id).await,
        0
    );
    assert_eq!(
        rows_of(
            &env.pool,
            "push_check_exceptions",
            "task_id",
            seeded.task.id
        )
        .await,
        0
    );
    assert_eq!(
        run_rows_of(&env.pool, "git_pushes", seeded.task.id).await,
        0
    );
    assert_eq!(
        run_rows_of(&env.pool, "run_skills", seeded.task.id).await,
        0
    );
    assert_eq!(
        run_rows_of(&env.pool, "run_memory_context", seeded.task.id).await,
        0
    );
    assert_eq!(
        rows_of(&env.pool, "egress_allowlist", "task_id", seeded.task.id).await,
        0
    );
    assert_eq!(
        rows_of(&env.pool, "blob_refs", "task_id", seeded.task.id).await,
        0
    );
    assert_eq!(stored_keys(&env.pool, seeded.task.id).await, 0);

    // The usage sums stay (D4): the run rows as one total, the minion row as another.
    let totals: Vec<TotalsRow> = sqlx::query_as(
        "SELECT run_id, minion_job, model, requests, unknown_requests, input_tokens\n         FROM model_usage_totals WHERE task_id = $1 ORDER BY model",
    )
    .bind(seeded.task.id.as_uuid())
    .fetch_all(&env.pool)
    .await
    .unwrap();
    assert_eq!(
        totals,
        vec![
            (None, Some("task-title".to_string()), String::new(), 1, 0, 5),
            (Some(seeded.run.as_uuid()), None, "m1".to_string(), 3, 1, 30),
        ]
    );

    // The blob itself stays until the contract release (D6), its reference is gone.
    let blob: i64 = sqlx::query_scalar("SELECT count(*) FROM blobs")
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(blob, 1);

    // The tombstone keeps the task and marks it purged; it leaves the selection.
    let (deleted, purged): (bool, bool) = sqlx::query_as(
        "SELECT deleted_at IS NOT NULL, purged_at IS NOT NULL FROM tasks WHERE id = $1",
    )
    .bind(seeded.task.id.as_uuid())
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!((deleted, purged), (true, true));
    assert!(purge_candidates(&env.pool, now).await.unwrap().is_empty());

    // The routine keeps its link to the tombstone (D2).
    let last_task: Option<Uuid> =
        sqlx::query_scalar("SELECT last_task_id FROM routines WHERE id = $1")
            .bind(seeded.routine)
            .fetch_one(&env.pool)
            .await
            .unwrap();
    assert_eq!(last_task, Some(seeded.task.id.as_uuid()));
}

// Design D5: every step is idempotent, so a second run over the same task changes nothing.
#[tokio::test]
async fn a_second_purge_of_the_same_task_changes_nothing() {
    let env = env().await;
    let seeded = deleted_task_with_content(&env).await;
    let now = Timestamp::now() + SignedDuration::from_mins(20);
    purge_fully(&env, seeded.task.id, now).await;

    // The claim refuses a purged task, and the steps find nothing left.
    assert!(!claim_purge(&env.pool, seeded.task.id, now).await.unwrap());
    let counts = purge_content(&env.pool, seeded.task.id, || false)
        .await
        .unwrap();
    assert_eq!(counts, PurgeCounts::default());
    assert_eq!(purge_blob_refs(&env.pool, seeded.task.id).await.unwrap(), 0);
    assert_eq!(
        sweep_stored_blobs(&env.pool, now + SignedDuration::from_hours(25))
            .await
            .unwrap(),
        0
    );
    // The totals were not counted twice.
    let requests: i64 = sqlx::query_scalar(
        "SELECT sum(requests)::bigint FROM model_usage_totals WHERE task_id = $1",
    )
    .bind(seeded.task.id.as_uuid())
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(requests, 4);
}

// Design D4: a crash between two usage batches leaves the rows not yet summed; the resume sums
// them once, so the totals are exact.
#[tokio::test]
async fn a_crash_between_usage_batches_keeps_the_totals_exact() {
    let env = env().await;
    let task = env.task_in(None, TaskStatus::Completed).await;
    let run = env.run(&task, 1, "succeeded").await;
    sqlx::query(
        "INSERT INTO model_usage (request_id, run_id, recorded_at, model, wire_api, usage_known, input_tokens)\n         SELECT gen_random_uuid(), $1, now(), 'm1', 'anthropic-messages', true, 1\n         FROM generate_series(1, $2)",
    )
    .bind(run.as_uuid())
    .bind(2 * BATCH_SIZE + 500)
    .execute(&env.pool)
    .await
    .unwrap();
    let mut tx = env.pool.begin().await.unwrap();
    delete_task(&mut tx, &task.key, &manual(), DeletePolicy::Manual)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    // The first scan stops after one batch (a stop between batches, D5).
    let checks = std::sync::atomic::AtomicUsize::new(0);
    let stopping = || checks.fetch_add(1, std::sync::atomic::Ordering::SeqCst) > 0;
    let first = purge_model_usage(&env.pool, task.id, stopping)
        .await
        .unwrap();
    assert_eq!(first, BATCH_SIZE as u64);
    let summed: i64 = sqlx::query_scalar(
        "SELECT sum(requests)::bigint FROM model_usage_totals WHERE task_id = $1",
    )
    .bind(task.id.as_uuid())
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(summed, BATCH_SIZE);

    // The next scan resumes and sums the rest exactly once.
    let rest = purge_model_usage(&env.pool, task.id, || false)
        .await
        .unwrap();
    assert_eq!(rest, (BATCH_SIZE + 500) as u64);
    let total: i64 = sqlx::query_scalar(
        "SELECT sum(requests)::bigint FROM model_usage_totals WHERE task_id = $1",
    )
    .bind(task.id.as_uuid())
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(total, 2 * BATCH_SIZE + 500);
    assert_eq!(run_rows_of(&env.pool, "model_usage", task.id).await, 0);
}

// Design D11: the purge claim and a lease renewal serialize on the task row lock. First commit
// order: the renewal commits first and the claim, waiting on the row lock, sees the live lease
// and refuses.
#[tokio::test]
async fn a_lease_renewal_that_commits_first_keeps_the_task_from_the_claim() {
    let env = env().await;
    let seeded = deleted_task_with_content(&env).await;
    let now = Timestamp::now() + SignedDuration::from_mins(20);
    let lease_id = Uuid::now_v7();
    sqlx::query("INSERT INTO task_export_leases (id, task_id, expires_at) VALUES ($1, $2, $3)")
        .bind(lease_id)
        .bind(seeded.task.id.as_uuid())
        .bind((now + SignedDuration::from_mins(5)).to_sqlx())
        .execute(&env.pool)
        .await
        .unwrap();

    // The renewal holds the task row FOR SHARE while it extends the lease (D11).
    let mut renewal = env.pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM tasks WHERE id = $1 FOR SHARE")
        .bind(seeded.task.id.as_uuid())
        .execute(&mut *renewal)
        .await
        .unwrap();
    sqlx::query("UPDATE task_export_leases SET expires_at = $2 WHERE id = $1")
        .bind(lease_id)
        .bind((now + SignedDuration::from_mins(10)).to_sqlx())
        .execute(&mut *renewal)
        .await
        .unwrap();

    let pool = env.pool.clone();
    let task_id = seeded.task.id;
    let claiming = tokio::spawn(async move { claim_purge(&pool, task_id, now).await });
    df_test_postgres::wait_for_lock_wait(&env.pool).await;
    renewal.commit().await.unwrap();

    assert!(!claiming.await.unwrap().unwrap());
    let started: Option<jiff_sqlx::Timestamp> =
        sqlx::query_scalar("SELECT purge_started_at FROM tasks WHERE id = $1")
            .bind(seeded.task.id.as_uuid())
            .fetch_one(&env.pool)
            .await
            .unwrap();
    assert!(started.is_none(), "a refused claim sets nothing");
}

// Design D11, second commit order: the claim commits first and sets `purge_started_at`; a
// renewal afterwards refuses to extend, on a task without `purge_started_at` being the rule.
#[tokio::test]
async fn a_lease_renewal_after_the_claim_refuses_to_extend() {
    let env = env().await;
    let seeded = deleted_task_with_content(&env).await;
    let now = Timestamp::now() + SignedDuration::from_mins(20);
    // An expired lease does not hold the task (D11).
    let lease_id = Uuid::now_v7();
    sqlx::query("INSERT INTO task_export_leases (id, task_id, expires_at) VALUES ($1, $2, $3)")
        .bind(lease_id)
        .bind(seeded.task.id.as_uuid())
        .bind((now - SignedDuration::from_mins(1)).to_sqlx())
        .execute(&env.pool)
        .await
        .unwrap();

    assert!(claim_purge(&env.pool, seeded.task.id, now).await.unwrap());

    // The renewal of the export that outlived its lease: FOR SHARE, and only a lease that has
    // not expired on a task without `purge_started_at` is extended (D11).
    let mut tx = env.pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM tasks WHERE id = $1 FOR SHARE")
        .bind(seeded.task.id.as_uuid())
        .execute(&mut *tx)
        .await
        .unwrap();
    let renewed = sqlx::query(
        "UPDATE task_export_leases SET expires_at = $2\n         WHERE id = $1 AND expires_at > $3 AND finished_at IS NULL AND failed_at IS NULL\n           AND NOT EXISTS (SELECT 1 FROM tasks t WHERE t.id = $4 AND t.purge_started_at IS NOT NULL)",
    )
    .bind(lease_id)
    .bind((now + SignedDuration::from_mins(5)).to_sqlx())
    .bind(now.to_sqlx())
    .bind(seeded.task.id.as_uuid())
    .execute(&mut *tx)
    .await
    .unwrap()
    .rows_affected();
    tx.commit().await.unwrap();
    assert_eq!(renewed, 0);
}

// Design D13: a key put after the purge (a writer that crashed after its put) is removed by the
// sweep once it is older than 24 hours, and kept before.
#[tokio::test]
async fn a_key_put_after_the_purge_is_swept_after_24_hours() {
    let env = env().await;
    let seeded = deleted_task_with_content(&env).await;
    let now = Timestamp::now() + SignedDuration::from_mins(20);
    purge_fully(&env, seeded.task.id, now).await;

    let key = BlobKey::artifact(seeded.task.id, "late.md");
    crate::blob_store::put(&env.pool, &key, b"late")
        .await
        .unwrap();

    assert_eq!(
        sweep_stored_blobs(&env.pool, Timestamp::now())
            .await
            .unwrap(),
        0,
        "younger than 24 hours: kept"
    );
    assert!(
        crate::blob_store::get(&env.pool, &key)
            .await
            .unwrap()
            .is_some()
    );

    let later = Timestamp::now() + SignedDuration::from_hours(25);
    assert_eq!(sweep_stored_blobs(&env.pool, later).await.unwrap(), 1);
    assert!(
        crate::blob_store::get(&env.pool, &key)
            .await
            .unwrap()
            .is_none()
    );
}

// Design D13: the sweep covers live tasks too — an orphan key of a live task goes after 24
// hours, a key its artifact row references stays, and a young unreferenced key stays.
#[tokio::test]
async fn the_sweep_removes_orphan_keys_of_live_tasks_and_keeps_referenced_and_young_ones() {
    let env = env().await;
    let task = env.task_in(None, TaskStatus::Completed).await;

    // A referenced key: the artifact row points at it.
    let referenced = BlobKey::artifact(task.id, "findings.md");
    crate::blob_store::put(&env.pool, &referenced, b"# Findings")
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO task_artifacts (task_id, name, kind, mime_type, size, content, sha256, blob_key)\n         VALUES ($1, 'findings.md', 'text', 'text/markdown', 10, NULL, $2, $3)",
    )
    .bind(task.id.as_uuid())
    .bind(crate::blobs::sha256_hex(b"# Findings"))
    .bind(referenced.as_str())
    .execute(&env.pool)
    .await
    .unwrap();
    // An orphan key (a writer that crashed after its put) and a young one.
    let orphan = BlobKey::artifact(task.id, "orphan.md");
    crate::blob_store::put(&env.pool, &orphan, b"orphan")
        .await
        .unwrap();
    let young = BlobKey::session_state(task.id);
    crate::blob_store::put(&env.pool, &young, b"young")
        .await
        .unwrap();

    // Younger than 24 hours: nothing is swept, referenced or not.
    let sooner = Timestamp::now() + SignedDuration::from_hours(23);
    assert_eq!(sweep_stored_blobs(&env.pool, sooner).await.unwrap(), 0);
    for key in [&referenced, &orphan, &young] {
        assert!(
            crate::blob_store::get(&env.pool, key)
                .await
                .unwrap()
                .is_some(),
            "younger than 24 hours: {key:?} stays"
        );
    }

    // After 24 hours the unreferenced keys go, the referenced one stays.
    let later = Timestamp::now() + SignedDuration::from_hours(25);
    assert_eq!(sweep_stored_blobs(&env.pool, later).await.unwrap(), 2);
    assert!(
        crate::blob_store::get(&env.pool, &referenced)
            .await
            .unwrap()
            .is_some(),
        "the referenced key stays"
    );
    for key in [&orphan, &young] {
        assert!(
            crate::blob_store::get(&env.pool, key)
                .await
                .unwrap()
                .is_none(),
            "older than 24 hours and unreferenced: {key:?} goes"
        );
    }
}

// Design D11: the scan removes expired lease rows and ones whose export ended more than an hour
// ago, and keeps live and recently ended ones.
#[tokio::test]
async fn the_scan_removes_expired_and_long_ended_leases() {
    let env = env().await;
    let task = env.task_in(None, TaskStatus::Completed).await;
    let now = Timestamp::now();
    let lease =
        |expires_at: Timestamp, finished_at: Option<Timestamp>, failed_at: Option<Timestamp>| {
            (
                Uuid::now_v7(),
                expires_at.to_sqlx(),
                finished_at.map(ToSqlx::to_sqlx),
                failed_at.map(ToSqlx::to_sqlx),
            )
        };
    for (id, expires_at, finished_at, failed_at) in [
        lease(now + SignedDuration::from_mins(5), None, None),
        lease(now - SignedDuration::from_mins(1), None, None),
        lease(
            now + SignedDuration::from_mins(5),
            Some(now - SignedDuration::from_hours(2)),
            None,
        ),
        lease(
            now + SignedDuration::from_mins(5),
            Some(now - SignedDuration::from_mins(30)),
            None,
        ),
        lease(
            now + SignedDuration::from_mins(5),
            None,
            Some(now - SignedDuration::from_hours(2)),
        ),
    ] {
        sqlx::query(
            "INSERT INTO task_export_leases (id, task_id, expires_at, finished_at, failed_at)\n             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(id)
        .bind(task.id.as_uuid())
        .bind(expires_at)
        .bind(finished_at)
        .bind(failed_at)
        .execute(&env.pool)
        .await
        .unwrap();
    }

    assert_eq!(remove_expired_leases(&env.pool, now).await.unwrap(), 3);
    let remaining: i64 = sqlx::query_scalar("SELECT count(*) FROM task_export_leases")
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(
        remaining, 2,
        "the live and the recently finished lease stay"
    );
}

// Task 5.1, spec `model-usage` "Usage of a deleted task": the usage queries read `model_usage`
// and `model_usage_totals`, so a run's usage and the minion usage of a task are the same before
// and after the purge removed the records (D4). A model whose records were all of unknown usage
// appears in neither list, before or after the purge.
#[tokio::test]
async fn usage_is_the_same_before_and_after_the_purge() {
    let env = env().await;
    let task = env.task_in(None, TaskStatus::Completed).await;
    let run = env.run(&task, 1, "succeeded").await;
    let second = env.run(&task, 2, "succeeded").await;
    // Run 1: two records of `m1` over two wire APIs (the per-run query sums over the wire API),
    // one of `m2`, one with unknown usage and one without a model. Run 2: one record.
    usage_row(&env.pool, run, "m1", "anthropic-messages", true, 10).await;
    usage_row(&env.pool, run, "m1", "anthropic-messages", true, 20).await;
    usage_row(&env.pool, run, "m1", "openai-chat", true, 5).await;
    usage_row(&env.pool, run, "m2", "anthropic-messages", true, 7).await;
    usage_row(&env.pool, run, "m2", "anthropic-messages", false, 0).await;
    // `m4` has only records of unknown usage: it must not appear as a 0-token row.
    usage_row(&env.pool, run, "m4", "anthropic-messages", false, 0).await;
    sqlx::query(
        "INSERT INTO model_usage (request_id, run_id, recorded_at, model, wire_api, usage_known, input_tokens)\n         VALUES ($1, $2, now(), NULL, 'anthropic-messages', true, 3)",
    )
    .bind(Uuid::now_v7())
    .bind(run.as_uuid())
    .execute(&env.pool)
    .await
    .unwrap();
    usage_row(&env.pool, second, "m1", "anthropic-messages", true, 1).await;
    // Minion records of two jobs (the per-task query sums over the jobs), one without a model,
    // one with unknown usage, and `m5` with only unknown usage.
    for (job, model, known, input) in [
        ("task-title", Some("m3"), true, 5),
        ("task-title", None, true, 2),
        ("continuation-summary", Some("m3"), true, 4),
        ("task-title", Some("m3"), false, 0),
        ("task-title", Some("m5"), false, 0),
    ] {
        minion_usage_row(&env.pool, task.id, job, model, known, input).await;
    }

    let runs_before = crate::task_views::list_runs(&env.pool, task.id)
        .await
        .unwrap();
    let minion_before = crate::model_usage::minion_usage_of_task(&env.pool, task.id)
        .await
        .unwrap();
    // The seeded values, so the comparison below cannot pass vacuously.
    let first = &runs_before[0];
    assert_eq!(first.number, 2);
    assert_eq!(first.usage.len(), 1);
    assert_eq!(first.usage[0].model_id, "m1");
    assert_eq!(first.usage[0].input_tokens, 1);
    let first = &runs_before[1];
    assert_eq!(first.number, 1);
    assert_eq!(first.unknown_usage_requests, 2);
    assert_eq!(
        first
            .usage
            .iter()
            .map(|u| (u.model_id.as_str(), u.input_tokens))
            .collect::<Vec<_>>(),
        [("m1", 35), ("m2", 7), ("unknown", 3)],
        "m4 has only unknown usage and shows no row"
    );
    assert_eq!(minion_before.unknown_usage_requests, 2);
    assert_eq!(
        minion_before
            .usage
            .iter()
            .map(|u| (u.model_id.as_str(), u.input_tokens))
            .collect::<Vec<_>>(),
        [("m3", 9), ("unknown", 2)],
        "m5 has only unknown usage and shows no row"
    );

    let mut tx = env.pool.begin().await.unwrap();
    delete_task(&mut tx, &task.key, &manual(), DeletePolicy::Manual)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    purge_model_usage(&env.pool, task.id, || false)
        .await
        .unwrap();

    let runs_after = crate::task_views::list_runs(&env.pool, task.id)
        .await
        .unwrap();
    let minion_after = crate::model_usage::minion_usage_of_task(&env.pool, task.id)
        .await
        .unwrap();
    let usage_of = |runs: &[crate::task_views::RunView]| {
        runs.iter()
            .map(|run| (run.number, run.usage.clone(), run.unknown_usage_requests))
            .collect::<Vec<_>>()
    };
    assert_eq!(usage_of(&runs_before), usage_of(&runs_after));
    assert_eq!(minion_before, minion_after);
    // The records are gone; the totals hold their sums.
    assert_eq!(run_rows_of(&env.pool, "model_usage", task.id).await, 0);
    assert_eq!(
        rows_of(&env.pool, "model_usage", "task_id", task.id).await,
        0
    );
    let totals: i64 = sqlx::query_scalar(
        "SELECT sum(requests)::bigint FROM model_usage_totals WHERE task_id = $1",
    )
    .bind(task.id.as_uuid())
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(totals, 13);
}

// Spec `model-usage`, scenario "Retried report after deletion": a gateway retries a batch for a
// run of a task that was deleted and purged — nothing is stored and the usage is unchanged (D4).
#[tokio::test]
async fn a_retried_usage_batch_after_the_purge_stores_nothing() {
    let env = env().await;
    let task = env.task_in(None, TaskStatus::Completed).await;
    let run = env.run(&task, 1, "succeeded").await;
    let record = crate::model_usage::UsageRecord {
        request_id: Uuid::now_v7(),
        caller: crate::model_usage::UsageCaller::Run(run.as_uuid()),
        recorded_at: Timestamp::now(),
        model: Some("m1".into()),
        wire_api: df_core::model_provider::WireApi::OpenAiChat,
        upstream_status: Some(200),
        usage_known: true,
        input_tokens: 10,
        output_tokens: 5,
        cache_read_tokens: 0,
        cache_write_tokens: 0,
    };
    // The batch is stored once.
    assert_eq!(
        crate::model_usage::insert_usage(&env.pool, &record)
            .await
            .unwrap(),
        crate::model_usage::Inserted::New
    );
    let usage_of = |runs: &[crate::task_views::RunView]| {
        runs.iter()
            .map(|run| (run.number, run.usage.clone(), run.unknown_usage_requests))
            .collect::<Vec<_>>()
    };
    let before = usage_of(
        &crate::task_views::list_runs(&env.pool, task.id)
            .await
            .unwrap(),
    );

    // The task is deleted and purged; the records move into the totals.
    let mut tx = env.pool.begin().await.unwrap();
    delete_task(&mut tx, &task.key, &manual(), DeletePolicy::Manual)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let now = Timestamp::now() + SignedDuration::from_mins(20);
    purge_fully(&env, task.id, now).await;

    // The retried batch stores nothing and the usage is unchanged.
    assert_eq!(
        crate::model_usage::insert_usage(&env.pool, &record)
            .await
            .unwrap(),
        crate::model_usage::Inserted::DeletedTask
    );
    let after = usage_of(
        &crate::task_views::list_runs(&env.pool, task.id)
            .await
            .unwrap(),
    );
    assert_eq!(before, after, "the usage is unchanged");
    assert_eq!(
        run_rows_of(&env.pool, "model_usage", task.id).await,
        0,
        "nothing is stored"
    );
}

// Spec "References to deleted tasks stay valid", scenario "Memory from a deleted task": a memory
// created by run 2 of a task keeps its provenance — the task key and the run number — after the
// delete and the purge.
#[tokio::test]
async fn a_memory_of_a_deleted_task_keeps_its_provenance() {
    let env = env().await;
    let task = env.task_in(None, TaskStatus::Completed).await;
    let run = env.run(&task, 2, "succeeded").await;
    let principal = Principal::agent(env.persona, "Linus", Some(run), task.id);
    let actor = crate::catalog::Actor {
        principal: &principal,
        roles: &[],
    };
    let text = df_core::memory::MemoryText::parse("Summary", "Content").unwrap();
    let memory = crate::memories::create(
        &env.pool,
        actor,
        &crate::memories::NewMemory {
            project: env.project,
            persona: None,
            text: &text,
            pinned: false,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        memory.created_by.task_key.as_deref(),
        Some(task.key.to_string().as_str())
    );
    assert_eq!(memory.created_by.run_number, Some(2));

    // The task is deleted and purged.
    let mut tx = env.pool.begin().await.unwrap();
    delete_task(&mut tx, &task.key, &manual(), DeletePolicy::Manual)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let now = Timestamp::now() + SignedDuration::from_mins(20);
    purge_fully(&env, task.id, now).await;

    // The memory stays and its provenance still names the task key and the run number.
    let stored = crate::memories::get(&env.pool, memory.id)
        .await
        .unwrap()
        .expect("the memory stays");
    assert_eq!(
        stored.created_by.task_key.as_deref(),
        Some(task.key.to_string().as_str()),
        "the provenance still names the task"
    );
    assert_eq!(
        stored.created_by.run_number,
        Some(2),
        "the provenance still names the run"
    );
}

// Spec "References to deleted tasks stay valid", scenario "Dependency on a deleted task": a
// dependency on a completed task stays satisfied after the delete and the purge.
#[tokio::test]
async fn a_dependency_on_a_deleted_task_stays_satisfied() {
    let env = env().await;
    let dependency = env.task_in(None, TaskStatus::Completed).await;
    // The raw status update leaves first_completed_at alone; set it like the event machinery.
    sqlx::query("UPDATE tasks SET first_completed_at = now() WHERE id = $1")
        .bind(dependency.id.as_uuid())
        .execute(&env.pool)
        .await
        .unwrap();
    let mut input = new_task(env.project, env.persona, Some("D"));
    input.depends_on = vec![crate::tasks::NewDependency {
        key: dependency.key.clone(),
        kind: df_core::DependencyKind::Completion,
    }];
    let (dependent, _) = create_task(&env.pool, input).await.unwrap();
    let before = crate::task_views::list_dependencies(&env.pool, dependent.id)
        .await
        .unwrap();
    assert!(
        before.waits_for[0].satisfied,
        "the completed dependency is satisfied"
    );

    // The dependency is deleted and purged.
    let mut tx = env.pool.begin().await.unwrap();
    delete_task(&mut tx, &dependency.key, &manual(), DeletePolicy::Manual)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let now = Timestamp::now() + SignedDuration::from_mins(20);
    purge_fully(&env, dependency.id, now).await;

    let after = crate::task_views::list_dependencies(&env.pool, dependent.id)
        .await
        .unwrap();
    assert_eq!(after.waits_for.len(), 1, "the dependency stays");
    assert_eq!(after.waits_for[0].key, dependency.key.to_string());
    assert!(
        after.waits_for[0].satisfied,
        "the dependency on the deleted task stays satisfied"
    );
}
