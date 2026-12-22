//! Tests of the export endpoint (change `task-retention`, section 6.3, design D11): the
//! archive of a seeded task, the JSONL lines, the items of a running task, an export that
//! survives a deletion, the visible break on missing content, `410` for a deleted task, the
//! audit entry and the concurrency limit.
//!
//! The pause of the slow-export tests: the handler returns the response while the producer
//! streams through bounded channels. A test that does not drain the body leaves the export
//! blocked a few chunks in, so it can change the database mid-export and then drain.

use std::collections::HashMap;
use std::io::Read;

use axum::http::StatusCode;
use df_core::{RunId, TaskId, TaskStatus, UserId};
use df_proto::transcript::v1::event;
use df_proto::transcript::v1::principal;
use df_proto::transcript::v1::{
    BlobData, ContentBlock, Event, HumanPrincipal, ImageContent, Principal as ProtoPrincipal,
    UserMessage, blob_data, content_block,
};
use http_body_util::BodyExt;
use jiff::Timestamp;
use uuid::Uuid;

use crate::testkit::{
    Seed, TestApp, actor, add_event, add_usage, chunk, insert_run, new_chat, new_task, seed,
    set_task_status,
};

/// An app whose exports renew and stall quickly, for the export timing tests (design D11).
async fn export_app(
    renew_every: std::time::Duration,
    stall_timeout: std::time::Duration,
    hooks: crate::task_export::ExportHooks,
) -> TestApp {
    TestApp::build(
        crate::testkit::default_forge("forgejo"),
        None,
        None,
        false,
        false,
        crate::testkit::Extras {
            export_timing: Some(crate::task_export::ExportTiming {
                renew_every,
                stall_timeout,
                hooks,
            }),
            ..crate::testkit::Extras::default()
        },
    )
    .await
}

/// Deletes the task or chat `key` as a board member would from its page.
async fn delete(app: &TestApp, key: &df_core::TaskKey) {
    let mut tx = app.pool.begin().await.unwrap();
    df_db::task_retention::delete_task(
        &mut tx,
        key,
        &df_core::Principal::human(UserId::new(), "Peter"),
        df_db::task_retention::DeletePolicy::Manual,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
}

/// A completed task with a terminal run.
async fn completed_task(app: &TestApp, seed: &Seed, title: &str) -> df_db::TaskRow {
    let task = new_task(&app.pool, seed, title).await;
    insert_run(&app.pool, task.id, 1, "succeeded").await;
    set_task_status(&app.pool, task.id, TaskStatus::Completed).await;
    task
}

/// `count` filler notice items of the run, inserted in one statement. They fill the first
/// transcript page so an export blocks inside it while a test changes the later items.
async fn seed_fillers(app: &TestApp, task: TaskId, run: Uuid, count: i64) {
    sqlx::query(
        "INSERT INTO transcript_items (task_id, run_id, revision, kind, state, turn_id,
                                       source_key, schema_version, occurred_at, updated_at,
                                       payload, text)
         SELECT $1, $2, nextval('transcript_item_revisions'), 'notice', 'complete', '',
                'filler-' || g, 1, now(), now(), $3, ''
         FROM generate_series(1, $4) g",
    )
    .bind(task.as_uuid())
    .bind(run)
    .bind(serde_json::json!({"notice": {"code": "filler", "message": "filler"}}))
    .bind(count)
    .execute(&app.pool)
    .await
    .unwrap();
}

/// An artifact row of the previous release, with its content in the row.
async fn content_artifact(app: &TestApp, task: TaskId, name: &str, content: &str) {
    sqlx::query(
        "INSERT INTO task_artifacts (task_id, name, kind, mime_type, size, content, sha256)
         VALUES ($1, $2, 'text', 'text/markdown', $3, convert_to($4, 'UTF8'), $5)",
    )
    .bind(task.as_uuid())
    .bind(name)
    .bind(i64::try_from(content.len()).unwrap())
    .bind(content)
    .bind(df_db::blobs::sha256_hex(content.as_bytes()))
    .execute(&app.pool)
    .await
    .unwrap();
}

/// Collects the body of a response; an export that aborted answers with an error.
async fn body(response: axum::response::Response) -> Result<axum::body::Bytes, axum::Error> {
    Ok(response.into_body().collect().await?.to_bytes())
}

/// The entries of a zip archive, by name.
fn entries(bytes: &[u8]) -> HashMap<String, Vec<u8>> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes.to_vec())).unwrap();
    let mut entries = HashMap::new();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).unwrap();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        entries.insert(entry.name().unwrap().into_owned(), data);
    }
    entries
}

/// The lines of `transcript.jsonl` as parsed JSON.
fn jsonl(bytes: &[u8]) -> Vec<serde_json::Value> {
    String::from_utf8(bytes.to_vec())
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

/// The recorded outcome of the latest export lease of the task: (finished, failed).
async fn lease_outcome(app: &TestApp, task: TaskId) -> (bool, bool) {
    let (finished, failed): (Option<jiff_sqlx::Timestamp>, Option<jiff_sqlx::Timestamp>) =
        sqlx::query_as(
            "SELECT finished_at, failed_at FROM task_export_leases
             WHERE task_id = $1 ORDER BY expires_at DESC LIMIT 1",
        )
        .bind(task.as_uuid())
        .fetch_one(&app.pool)
        .await
        .unwrap();
    (finished.is_some(), failed.is_some())
}

/// Waits until the export outcome is recorded on the task's newest lease; returns
/// `(finished, failed)`.
async fn wait_lease(app: &TestApp, task: TaskId) -> (bool, bool) {
    for _ in 0..200 {
        let outcome = lease_outcome(app, task).await;
        if outcome.0 || outcome.1 {
            return outcome;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("the export outcome was not recorded");
}

/// A completed task with two runs, usage, a prompt, an agent reply, a tool call and an
/// artifact, for the archive test.
async fn seeded_task(app: &TestApp, seed: &Seed) -> df_db::TaskRow {
    let task = completed_task(app, seed, "Fix the backup").await;
    let run = insert_run(&app.pool, task.id, 2, "succeeded").await;
    add_usage(&app.pool, run, Some("test-model"), [100, 20, 0, 0]).await;
    add_event(
        &app.pool,
        task.id,
        run,
        1,
        "t1",
        serde_json::json!({"userMessage": {
            "promptId": "p1",
            "author": {"human": {"userId": "u1", "displayName": "Peter"}},
            "content": [{"text": {"text": "Fix the backup job"}}],
        }}),
    )
    .await;
    add_event(&app.pool, task.id, run, 2, "t1", chunk("m1", "I will look")).await;
    add_event(&app.pool, task.id, run, 3, "t1", chunk("m1", " at it.")).await;
    add_event(
        &app.pool,
        task.id,
        run,
        4,
        "t1",
        serde_json::json!({"toolCall": {"toolCallId": "c1", "title": "Read"}}),
    )
    .await;
    content_artifact(app, task.id, "findings.md", "# Findings").await;
    // A pasted screenshot: a blob the task refers to through blob_refs.
    let screenshot = df_db::blobs::TranscriptBlobs::new(app.pool.clone())
        .put("image/png", b"png-bytes")
        .await
        .unwrap();
    sqlx::query("INSERT INTO blob_refs (task_id, sha256) VALUES ($1, $2)")
        .bind(task.id.as_uuid())
        .bind(&screenshot)
        .execute(&app.pool)
        .await
        .unwrap();
    task
}

// Scenario "Export a completed task" and "Manifest of a task with two runs" (spec "Export of
// one task", "Manifest", "Archive layout", "Transcript as JSONL", "Export audited"): the
// download is `<KEY>.zip` with the manifest, the transcript, the conversation and the
// artifacts of the task only.
#[tokio::test]
async fn the_export_downloads_a_complete_archive_of_a_seeded_task() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let task = seeded_task(&app, &seed).await;

    let response = app
        .get(&format!("/tasks/{}/export", task.key), &cookie)
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        crate::testkit::header_str(&response, "content-disposition"),
        format!("attachment; filename=\"{}.zip\"", task.key)
    );
    assert_eq!(
        crate::testkit::header_str(&response, "content-type"),
        "application/zip"
    );
    let bytes = body(response).await.unwrap();
    let entries = entries(&bytes);
    let key = task.key.to_string();

    // The manifest of design D11.
    let manifest: serde_json::Value =
        serde_json::from_slice(&entries[&format!("{key}/manifest.json")]).unwrap();
    assert_eq!(manifest["format"], "dark-factory-task-export");
    assert_eq!(manifest["version"], 1);
    assert_eq!(manifest["exported_by"], "Peter");
    assert!(manifest["exported_at"].is_string());
    assert_eq!(manifest["task"]["key"], key.as_str());
    assert_eq!(manifest["task"]["title"], "Fix the backup");
    assert_eq!(manifest["task"]["kind"], "task");
    assert_eq!(manifest["task"]["project"], "DF");
    let runs = manifest["runs"].as_array().unwrap();
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0]["number"], 1);
    assert_eq!(runs[1]["number"], 2);
    assert_eq!(runs[1]["usage"][0]["model"], "test-model");
    assert_eq!(runs[1]["usage"][0]["input_tokens"], 100);

    // transcript.jsonl: one line per item in id order, the stored payload unchanged.
    let lines = jsonl(&entries[&format!("{key}/transcript.jsonl")]);
    let stored: Vec<serde_json::Value> =
        sqlx::query_scalar("SELECT payload FROM transcript_items WHERE task_id = $1 ORDER BY id")
            .bind(task.id.as_uuid())
            .fetch_all(&app.pool)
            .await
            .unwrap();
    assert_eq!(lines.len(), stored.len());
    for (line, payload) in lines.iter().zip(&stored) {
        assert_eq!(&line["payload"], payload);
        assert_eq!(line["run_number"], 2);
    }
    let ids: Vec<i64> = lines
        .iter()
        .map(|line| line["id"].as_i64().unwrap())
        .collect();
    let mut sorted = ids.clone();
    sorted.sort_unstable();
    assert_eq!(ids, sorted, "the lines are in id order");

    // conversation.md: the prompt with its author and the agent's reply as text.
    let conversation =
        String::from_utf8(entries[&format!("{key}/conversation.md")].clone()).unwrap();
    assert!(conversation.contains("## Run 2"), "{conversation}");
    assert!(conversation.contains("**Peter**"), "{conversation}");
    assert!(
        conversation.contains("Fix the backup job"),
        "{conversation}"
    );
    assert!(
        conversation.contains("I will look at it."),
        "{conversation}"
    );

    // The artifact under artifacts/, named unchanged, and the blob under blobs/<sha256>.
    assert_eq!(
        entries[&format!("{key}/artifacts/findings.md")],
        b"# Findings".to_vec()
    );
    let screenshot = df_db::blobs::sha256_hex(b"png-bytes");
    assert_eq!(
        entries[&format!("{key}/blobs/{screenshot}")],
        b"png-bytes".to_vec()
    );

    // Scenario "Export audited": one task.export entry naming the board member and the task.
    let audits: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_log WHERE action = 'task.export' AND resource_id = $1",
    )
    .bind(key.as_str())
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(audits, 1);

    // The outcome is recorded on the lease (design D11, "Outcome").
    let (finished, failed) = wait_lease(&app, task.id).await;
    assert!(finished && !failed, "finished={finished} failed={failed}");
}

// Scenario "Export of a deleted task" (spec "Export of one task"): the export of a deleted
// task or chat is rejected because the content was removed.
#[tokio::test]
async fn the_export_of_a_deleted_task_or_chat_answers_gone() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let task = completed_task(&app, &seed, "t").await;
    delete(&app, &task.key).await;

    let response = app
        .get(&format!("/tasks/{}/export", task.key), &cookie)
        .await;
    assert_eq!(response.status(), StatusCode::GONE);

    let chat = new_chat(&app.pool, &seed, "Plan it").await;
    set_task_status(&app.pool, chat.id, TaskStatus::Waiting).await;
    df_db::chats::archive_chat(&app.pool, chat.id, actor().0)
        .await
        .unwrap();
    delete(&app, &chat.key).await;

    let response = app
        .get(&format!("/chats/{}/export", chat.key), &cookie)
        .await;
    assert_eq!(response.status(), StatusCode::GONE);
}

// The concurrency limit of design D11: two exports stream per replica, the third answers 429.
#[tokio::test]
async fn a_third_concurrent_export_answers_too_many_requests() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let first = completed_task(&app, &seed, "a").await;
    let second = completed_task(&app, &seed, "b").await;
    for task in [&first, &second] {
        let run = insert_run(&app.pool, task.id, 2, "succeeded").await;
        seed_fillers(&app, task.id, run, 50).await;
    }

    // Two exports stream; their bodies stay undrained, so both keep their permit.
    let response1 = app
        .get(&format!("/tasks/{}/export", first.key), &cookie)
        .await;
    assert_eq!(response1.status(), StatusCode::OK);
    let response2 = app
        .get(&format!("/tasks/{}/export", second.key), &cookie)
        .await;
    assert_eq!(response2.status(), StatusCode::OK);

    let third = app
        .get(&format!("/tasks/{}/export", first.key), &cookie)
        .await;
    assert_eq!(third.status(), StatusCode::TOO_MANY_REQUESTS);

    // Drain both so the exports finish and record their outcome.
    body(response1).await.unwrap();
    body(response2).await.unwrap();
    let (finished, _) = wait_lease(&app, first.id).await;
    assert!(finished);
}

// Scenario "Items of a running task" (spec "Transcript as JSONL"): every item with an id up to
// the bound is in the file, in the state read — a draft that grew and a tool call that finished
// during the export appear so — and no item added later.
#[tokio::test]
async fn items_of_a_running_task_appear_in_the_state_read() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let task = new_task(&app.pool, &seed, "running").await;
    let run = insert_run(&app.pool, task.id, 1, "running").await;
    // The first page fills with fillers, so the export blocks inside it while the test changes
    // the items of the second page.
    seed_fillers(&app, task.id, run, 1000).await;
    let call = add_event(
        &app.pool,
        task.id,
        run,
        1,
        "t1",
        serde_json::json!({"toolCall": {"toolCallId": "c1", "title": "Read"}}),
    )
    .await;
    let draft = add_event(&app.pool, task.id, run, 2, "t1", chunk("m1", "Hello")).await;

    let response = app
        .get(&format!("/tasks/{}/export", task.key), &cookie)
        .await;
    assert_eq!(response.status(), StatusCode::OK);

    // While the export streams the first page: the draft grows, the tool call finishes, and a
    // new item is added above the bound.
    add_event(&app.pool, task.id, run, 3, "t1", chunk("m1", " world")).await;
    add_event(
        &app.pool,
        task.id,
        run,
        4,
        "t1",
        serde_json::json!({"toolCallUpdate": {
            "toolCallId": "c1", "status": "TOOL_CALL_STATUS_COMPLETED",
        }}),
    )
    .await;
    let later = add_event(
        &app.pool,
        task.id,
        run,
        5,
        "t1",
        serde_json::json!({"userMessage": {
            "promptId": "p2",
            "author": {"human": {"userId": "u1", "displayName": "Peter"}},
            "content": [{"text": {"text": "later"}}],
        }}),
    )
    .await;
    assert!(later > draft, "the new item is above the bound");

    let bytes = body(response).await.unwrap();
    let entries = entries(&bytes);
    let lines = jsonl(&entries[&format!("{}/transcript.jsonl", task.key)]);

    // Every item up to the bound is in the file, none above it.
    assert_eq!(lines.len(), 1002, "1000 fillers, the call and the draft");
    let ids: Vec<i64> = lines
        .iter()
        .map(|line| line["id"].as_i64().unwrap())
        .collect();
    assert!(ids.contains(&call) && ids.contains(&draft));
    assert!(!ids.contains(&later), "the item added later stays out");

    // The states are the ones read during the export: the call finished and the draft grew.
    let call_line = lines.iter().find(|line| line["id"] == call).unwrap();
    assert_eq!(call_line["state"], "complete");
    let draft_line = lines.iter().find(|line| line["id"] == draft).unwrap();
    let text = draft_line["payload"]["agentMessage"]["content"][0]["text"]["text"]
        .as_str()
        .unwrap();
    assert_eq!(text, "Hello world", "the draft grew during the export");

    let (finished, failed) = wait_lease(&app, task.id).await;
    assert!(finished && !failed, "finished={finished} failed={failed}");
}

// Scenario "Deleted while the download runs" and "Slow download" (spec "Export survives a
// deletion"): a deletion during a slow export still gives a complete archive, and the export
// lease keeps the purge off meanwhile.
#[tokio::test]
async fn a_deletion_during_a_slow_export_still_gives_a_complete_archive() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let task = completed_task(&app, &seed, "slow").await;
    let run = insert_run(&app.pool, task.id, 2, "succeeded").await;
    seed_fillers(&app, task.id, run, 50).await;
    content_artifact(&app, task.id, "findings.md", "# Findings").await;
    let description: String = sqlx::query_scalar("SELECT description FROM tasks WHERE id = $1")
        .bind(task.id.as_uuid())
        .fetch_one(&app.pool)
        .await
        .unwrap();

    let response = app
        .get(&format!("/tasks/{}/export", task.key), &cookie)
        .await;
    assert_eq!(response.status(), StatusCode::OK);

    // The minute renewals of a long download, fast-forwarded: the lease stays live.
    sqlx::query(
        "UPDATE task_export_leases SET expires_at = now() + interval '1 hour' WHERE task_id = $1",
    )
    .bind(task.id.as_uuid())
    .execute(&app.pool)
    .await
    .unwrap();
    delete(&app, &task.key).await;

    // The purge claim refuses the task while the export lease is live (design D11).
    let claimed = df_db::task_retention::purge::claim_purge(
        &app.pool,
        task.id,
        Timestamp::now() + jiff::SignedDuration::from_mins(20),
    )
    .await
    .unwrap();
    assert!(!claimed, "the live export lease holds the purge off");

    // The export reads ignore deleted_at: the archive is complete.
    let bytes = body(response).await.unwrap();
    let entries = entries(&bytes);
    let key = task.key.to_string();
    let manifest: serde_json::Value =
        serde_json::from_slice(&entries[&format!("{key}/manifest.json")]).unwrap();
    assert_eq!(
        manifest["task"]["description"], description,
        "the manifest holds what the admission read"
    );
    assert_eq!(
        jsonl(&entries[&format!("{key}/transcript.jsonl")]).len(),
        50
    );
    assert_eq!(
        entries[&format!("{key}/artifacts/findings.md")],
        b"# Findings".to_vec()
    );

    let (finished, failed) = wait_lease(&app, task.id).await;
    assert!(finished && !failed, "finished={finished} failed={failed}");
}

// Scenario "Content gone during export" (spec "Export survives a deletion"): an artifact the
// export listed cannot be read anymore — the download ends with an error and the archive has
// no central directory.
#[tokio::test]
async fn content_removed_during_the_export_breaks_the_archive() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let task = completed_task(&app, &seed, "gone").await;
    let run = insert_run(&app.pool, task.id, 2, "succeeded").await;
    seed_fillers(&app, task.id, run, 50).await;
    content_artifact(&app, task.id, "findings.md", "# Findings").await;

    let response = app
        .get(&format!("/tasks/{}/export", task.key), &cookie)
        .await;
    assert_eq!(response.status(), StatusCode::OK);

    // The export is blocked inside the first transcript page; the artifact row goes away
    // before the producer reads it.
    sqlx::query("DELETE FROM task_artifacts WHERE task_id = $1")
        .bind(task.id.as_uuid())
        .execute(&app.pool)
        .await
        .unwrap();

    let result = body(response).await;
    assert!(result.is_err(), "the download ends with an error");
    let (finished, failed) = wait_lease(&app, task.id).await;
    assert!(!finished && failed, "finished={finished} failed={failed}");
}

// Scenario "Blob missing from the store" (spec "Export survives a deletion"): a transcript
// item refers to an image whose blob is not stored — the export ends with an error instead of
// writing an archive without that image.
#[tokio::test]
async fn an_item_referring_to_a_missing_blob_aborts_the_export() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let task = completed_task(&app, &seed, "blob").await;
    let run = insert_run(&app.pool, task.id, 2, "succeeded").await;
    // An image block that refers to a blob hash nothing stored.
    let event = Event {
        schema_version: 1,
        occurred_at: None,
        turn_id: "t1".into(),
        kind: Some(event::Kind::UserMessage(UserMessage {
            prompt_id: "p1".into(),
            author: Some(ProtoPrincipal {
                kind: Some(principal::Kind::Human(HumanPrincipal {
                    user_id: "u1".into(),
                    display_name: "Peter".into(),
                })),
            }),
            content: vec![ContentBlock {
                kind: Some(content_block::Kind::Image(ImageContent {
                    mime_type: "image/png".into(),
                    data: Some(BlobData {
                        source: Some(blob_data::Source::Sha256("ab".repeat(32))),
                    }),
                })),
                hidden: false,
            }],
        })),
    };
    df_db::transcript::testing::store_event(&app.pool, task.id, RunId::from_uuid(run), 1, event)
        .await
        .unwrap();

    let response = app
        .get(&format!("/tasks/{}/export", task.key), &cookie)
        .await;
    assert_eq!(response.status(), StatusCode::OK);

    let result = body(response).await;
    assert!(result.is_err(), "the download ends with an error");
    let (finished, failed) = wait_lease(&app, task.id).await;
    assert!(!finished && failed, "finished={finished} failed={failed}");
}

/// Waits until the export released its slot; panics after about two seconds.
async fn wait_slot_released(app: &TestApp) {
    for _ in 0..200 {
        if app.export_permits.try_acquire().is_ok() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("the export did not release its slot");
}

// A download whose client accepts no bytes is aborted after the stall timeout, like a failed
// renewal (design D11): the archive breaks without its central directory, the outcome is
// failed and the export slot is free again.
#[tokio::test]
async fn a_stalled_download_aborts_the_export_after_the_deadline() {
    let app = export_app(
        std::time::Duration::from_secs(60),
        std::time::Duration::from_millis(300),
        crate::task_export::ExportHooks::default(),
    )
    .await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let task = completed_task(&app, &seed, "stalled").await;
    let run = insert_run(&app.pool, task.id, 2, "succeeded").await;
    seed_fillers(&app, task.id, run, 50).await;

    let response = app
        .get(&format!("/tasks/{}/export", task.key), &cookie)
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    // The body is never polled: the client accepts no bytes.

    let (finished, failed) = wait_lease(&app, task.id).await;
    assert!(!finished && failed, "finished={finished} failed={failed}");
    wait_slot_released(&app).await;

    // The download that arrives late is visibly broken: no central directory.
    let bytes = body(response).await.unwrap();
    assert!(
        zip::ZipArchive::new(std::io::Cursor::new(bytes)).is_err(),
        "the archive has no central directory"
    );
}

// The stall timeout measures one send that makes no progress, not the whole download time
// (design D11): the writer is held at a test seam before its first send — no send is in flight
// while held, so no stall timer runs — for longer than the stall timeout, and no body frame
// arrives while it is held; the archive still completes once the client reads. A stall measured
// over the total download time would already have fired and broken the archive.
#[tokio::test]
async fn the_stall_timeout_measures_one_send_not_the_whole_download() {
    let (gate_tx, gate_rx) = tokio::sync::watch::channel(false);
    let app = export_app(
        std::time::Duration::from_secs(60),
        std::time::Duration::from_secs(1),
        crate::task_export::ExportHooks {
            send_gate: Some(gate_rx),
            ..crate::task_export::ExportHooks::default()
        },
    )
    .await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let task = completed_task(&app, &seed, "slow").await;
    let run = insert_run(&app.pool, task.id, 2, "succeeded").await;
    seed_fillers(&app, task.id, run, 20).await;

    let response = app
        .get(&format!("/tasks/{}/export", task.key), &cookie)
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let mut download = response.into_body();

    // Hold the writer before its first send for longer than the 1 s stall timeout: no send is in
    // flight while held, so no stall timer runs and no body frame arrives. A stall measured over
    // the total download time would already have fired and ended the body with an error frame.
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(1500), download.frame())
            .await
            .is_err(),
        "a body frame arrived while the writer was held before its first send"
    );

    // Open the gate: the client reads and every send completes; the archive is complete.
    gate_tx.send(true).unwrap();
    let bytes = download.collect().await.unwrap().to_bytes();
    let entries = entries(&bytes);
    let key = task.key.to_string();
    assert!(entries.contains_key(&format!("{key}/manifest.json")));
    assert_eq!(
        jsonl(&entries[&format!("{key}/transcript.jsonl")]).len(),
        20,
        "all items arrived"
    );
    let (finished, failed) = wait_lease(&app, task.id).await;
    assert!(finished && !failed, "finished={finished} failed={failed}");
}

// The response body owns the export task (CODING_STANDARDS.md, "Concurrency"): dropping the
// download — the client went away, or the server shut down — ends the export on its own (the
// writer can no longer send), records the failed outcome and releases the export slot. Nothing
// aborts the task and loses the outcome (design D11, "Outcome").
#[tokio::test]
async fn dropping_the_download_records_the_failed_outcome_and_releases_the_slot() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let first = completed_task(&app, &seed, "a").await;
    let second = completed_task(&app, &seed, "b").await;
    for task in [&first, &second] {
        let run = insert_run(&app.pool, task.id, 2, "succeeded").await;
        seed_fillers(&app, task.id, run, 50).await;
    }

    let response1 = app
        .get(&format!("/tasks/{}/export", first.key), &cookie)
        .await;
    let response2 = app
        .get(&format!("/tasks/{}/export", second.key), &cookie)
        .await;
    assert_eq!(response1.status(), StatusCode::OK);
    assert_eq!(response2.status(), StatusCode::OK);
    // Both slots are held; a third export is refused.
    let third = app
        .get(&format!("/tasks/{}/export", first.key), &cookie)
        .await;
    assert_eq!(third.status(), StatusCode::TOO_MANY_REQUESTS);

    // The server drops the connections (shutdown): both downloads are abandoned unread.
    drop(response1);
    drop(response2);

    // The exports end on their own and record the failed outcome (design D11, "Outcome").
    let (finished, failed) = wait_lease(&app, first.id).await;
    assert!(!finished && failed, "finished={finished} failed={failed}");
    let (finished, failed) = wait_lease(&app, second.id).await;
    assert!(!finished && failed, "finished={finished} failed={failed}");

    // The ended exports released their slots: a new export is admitted again.
    let mut admitted = false;
    for _ in 0..200 {
        let response = app
            .get(&format!("/tasks/{}/export", first.key), &cookie)
            .await;
        if response.status() == StatusCode::OK {
            admitted = true;
            drop(response);
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(admitted, "the ended exports released their slots");
}

// The server's shutdown closes the export tracker and waits for the running exports within its
// grace (CODING_STANDARDS.md, "Concurrency": spawned tasks need an owner): the wait returns only
// after an export in flight recorded its outcome. The download is held at the send gate (no send
// in flight, so no outcome can exist yet), the connection is dropped as the shutdown drops it,
// and the gate is opened only then: the writer can no longer send, the export records the failed
// outcome and ends, and the wait returns. A wait on a tracker that did not own the export would
// return while the export was still held.
#[tokio::test]
async fn the_shutdown_wait_returns_only_after_an_export_in_flight_recorded_its_outcome() {
    let (gate_tx, gate_rx) = tokio::sync::watch::channel(false);
    let app = export_app(
        std::time::Duration::from_secs(60),
        std::time::Duration::from_secs(60),
        crate::task_export::ExportHooks {
            send_gate: Some(gate_rx),
            ..crate::task_export::ExportHooks::default()
        },
    )
    .await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let task = completed_task(&app, &seed, "shutdown").await;
    let run = insert_run(&app.pool, task.id, 2, "succeeded").await;
    seed_fillers(&app, task.id, run, 20).await;

    let response = app
        .get(&format!("/tasks/{}/export", task.key), &cookie)
        .await;
    assert_eq!(response.status(), StatusCode::OK);

    // The shutdown: the connection is dropped and the tracker is closed.
    drop(response);
    app.export_tasks.close();
    let tasks = app.export_tasks.clone();
    let wait = async move { tasks.wait().await };
    tokio::pin!(wait);

    // The export is still held at the gate, so no outcome can exist yet: the wait must not
    // return. (The wait future is cancel safe; the elapsed timeout leaves it pending.)
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(250), &mut wait)
            .await
            .is_err(),
        "the shutdown wait returned while the export was still running"
    );

    // Open the gate: the writer can no longer send into the dropped body channel, the export
    // records the failed outcome and ends, and the wait returns.
    gate_tx.send(true).unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(10), wait)
        .await
        .expect("the shutdown wait returns once the export ended");

    // No polling: the wait covers the export, so the outcome exists the moment it returns.
    let (finished, failed) = lease_outcome(&app, task.id).await;
    assert!(!finished && failed, "finished={finished} failed={failed}");
}

// A failed renewal aborts the export (task 6.3, design D11): a refused renewal breaks the
// download without its central directory and records the failed outcome.
#[tokio::test]
async fn a_refused_renewal_aborts_the_export() {
    let renewal_failed = std::sync::Arc::new(tokio::sync::Notify::new());
    let app = export_app(
        std::time::Duration::from_millis(50),
        std::time::Duration::from_secs(60),
        crate::task_export::ExportHooks {
            renewal_failed: Some(renewal_failed.clone()),
            ..crate::task_export::ExportHooks::default()
        },
    )
    .await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let task = completed_task(&app, &seed, "renewal").await;
    let run = insert_run(&app.pool, task.id, 2, "succeeded").await;
    // Enough items that the writer is still mid-transcript, blocked on the undrained body,
    // when the abort arrives: the compression buffer of a small transcript would hold everything
    // until the final flush, and the abort would come too late to break the archive.
    seed_fillers(&app, task.id, run, 1000).await;

    let response = app
        .get(&format!("/tasks/{}/export", task.key), &cookie)
        .await;
    assert_eq!(response.status(), StatusCode::OK);

    // The lease expires while the download is paused; the next renewal is refused and queues
    // the abort behind the work already in flight. Wait for the refusal itself (test seam),
    // not a fixed sleep.
    sqlx::query(
        "UPDATE task_export_leases SET expires_at = now() - interval '1 minute' WHERE task_id = $1",
    )
    .bind(task.id.as_uuid())
    .execute(&app.pool)
    .await
    .unwrap();
    tokio::time::timeout(
        std::time::Duration::from_secs(10),
        renewal_failed.notified(),
    )
    .await
    .expect("the renewal was refused");

    // The download breaks visibly: an error, and no central directory in what arrived.
    let mut body = response.into_body();
    let mut bytes = Vec::new();
    let mut broke = false;
    while let Some(frame) = body.frame().await {
        let Ok(frame) = frame else {
            broke = true;
            break;
        };
        if let Some(data) = frame.data_ref() {
            bytes.extend_from_slice(data);
        }
    }
    assert!(broke, "the download ends with an error");
    assert!(
        zip::ZipArchive::new(std::io::Cursor::new(bytes)).is_err(),
        "the archive has no central directory"
    );
    let (finished, failed) = wait_lease(&app, task.id).await;
    assert!(!finished && failed, "finished={finished} failed={failed}");
}

// Scenario "Large transcript" (spec "Streamed export"): a transcript of more items than one
// page is exported completely, in id order, across the pages; the conversation pages too. The
// download starts before the whole transcript is read: the producer is held after its first
// page (test seam), and the first bytes of the body arrive while it has read no page past the
// first.
#[tokio::test]
async fn a_transcript_of_several_pages_is_exported_completely_in_id_order() {
    let hold = std::sync::Arc::new(crate::task_export::FirstPageHold::new());
    let app = export_app(
        std::time::Duration::from_secs(60),
        std::time::Duration::from_secs(600),
        crate::task_export::ExportHooks {
            first_page_hold: Some(hold.clone()),
            ..crate::task_export::ExportHooks::default()
        },
    )
    .await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let task = completed_task(&app, &seed, "large").await;
    let run = insert_run(&app.pool, task.id, 2, "succeeded").await;
    // Two and a half pages of items (the page size is 1000).
    seed_fillers(&app, task.id, run, 2500).await;
    // A message on the last page, for the conversation.
    add_event(
        &app.pool,
        task.id,
        run,
        1,
        "t1",
        serde_json::json!({"userMessage": {
            "promptId": "p1",
            "author": {"human": {"userId": "u1", "displayName": "Peter"}},
            "content": [{"text": {"text": "the last question"}}],
        }}),
    )
    .await;

    let response = app
        .get(&format!("/tasks/{}/export", task.key), &cookie)
        .await;
    assert_eq!(response.status(), StatusCode::OK);

    // The producer is held after its first page is read: the first bytes of the body arrive
    // while it has read no page past the first (spec "Streamed export", "Large transcript").
    let mut body = response.into_body();
    tokio::time::timeout(std::time::Duration::from_secs(10), hold.reached())
        .await
        .expect("the producer reached the hold after its first page");
    let first = tokio::time::timeout(std::time::Duration::from_secs(10), body.frame())
        .await
        .expect("the first bytes arrive while the producer is held")
        .expect("the stream has a first frame")
        .expect("the first frame is ok");
    assert!(
        first.data_ref().is_some_and(|data| !data.is_empty()),
        "the first bytes of the body arrived"
    );
    hold.release();

    // The rest of the download completes the archive.
    let mut bytes = Vec::new();
    if let Some(data) = first.data_ref() {
        bytes.extend_from_slice(data);
    }
    while let Some(frame) = body.frame().await {
        let frame = frame.unwrap();
        if let Some(data) = frame.data_ref() {
            bytes.extend_from_slice(data);
        }
    }
    let entries = entries(&bytes);
    let key = task.key.to_string();

    let lines = jsonl(&entries[&format!("{key}/transcript.jsonl")]);
    assert_eq!(lines.len(), 2501, "every item of every page is exported");
    let ids: Vec<i64> = lines
        .iter()
        .map(|line| line["id"].as_i64().unwrap())
        .collect();
    let mut sorted = ids.clone();
    sorted.sort_unstable();
    assert_eq!(ids, sorted, "the lines are in id order");
    let stored: i64 =
        sqlx::query_scalar("SELECT count(*) FROM transcript_items WHERE task_id = $1")
            .bind(task.id.as_uuid())
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(
        i64::try_from(lines.len()).unwrap(),
        stored,
        "no item is missing"
    );

    // The conversation is paged too: the message on the last page is rendered.
    let conversation =
        String::from_utf8(entries[&format!("{key}/conversation.md")].clone()).unwrap();
    assert!(conversation.contains("the last question"), "{conversation}");

    let (finished, failed) = wait_lease(&app, task.id).await;
    assert!(finished && !failed, "finished={finished} failed={failed}");
}
