//! Tests of `write_artifact`, `list_artifacts` and `read_artifact`.

use df_core::Principal;
use df_db::artifacts::list_artifacts as db_list;
use df_proto::agent::v1::{ToolCallRequest, ToolCallResult};
use df_proto::transcript::v1::{blob_data, content_block};
use serde_json::{Value, json};

use crate::testing::Env;
use crate::tools::execute;
use crate::tools::tests::{call, message, setup};
use df_orchestrator::run_context::RunContext;

const GIF: &[u8] = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00\xff\xff\xff!\xf9\x04\x01\x00\x00\x00\x00,\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02D\x01\x00;";

async fn setup_run() -> (Env, RunContext) {
    setup(df_test_postgres::migrated_pool(&df_db::MIGRATOR).await).await
}

fn with_attachment(tool: &str, args: Value, attachment: &[u8]) -> ToolCallRequest {
    ToolCallRequest {
        attachment: attachment.to_vec().into(),
        ..call(tool, args)
    }
}

async fn write(env: &Env, rc: &RunContext, name: &str, content: &str) -> ToolCallResult {
    execute(
        &env.ctx,
        rc,
        call("write_artifact", json!({"name": name, "content": content})),
    )
    .await
}

/// A child task of `rc`'s task that has an artifact.
async fn child_with_artifact(env: &Env, rc: &RunContext, name: &str, bytes: &[u8]) -> String {
    let input = df_db::NewTask {
        project_id: env.project_id,
        persona_id: env.persona_id,
        title: Some("Research".into()),
        description: "Find out.".into(),
        issue_number: None,
        created_by: Principal::system("test"),
        parent_id: Some(rc.task.id),
        depends_on: Vec::new(),
    };
    let (child, _) = df_db::create_task(&env.ctx.pool, input).await.unwrap();
    let limits = df_core::ArtifactsConfig::default();
    let sniffed = df_core::artifacts::check_artifact(name, bytes, &limits).unwrap();
    let run_id = df_core::RunId::new();
    sqlx::query("INSERT INTO runs (id, task_id, number) VALUES ($1, $2, 1)")
        .bind(run_id.as_uuid())
        .bind(child.id.as_uuid())
        .execute(&env.ctx.pool)
        .await
        .unwrap();
    df_db::artifacts::write_artifact(
        &env.ctx.pool,
        df_db::artifacts::NewArtifact {
            task_id: child.id,
            run_id,
            call_id: "seed",
            name,
            sniffed: &sniffed,
            content: bytes,
            max_per_task: 50,
        },
    )
    .await
    .unwrap();
    child.key.to_string()
}

fn blocks(result: &ToolCallResult) -> Vec<&content_block::Kind> {
    result
        .content
        .iter()
        .filter_map(|b| b.kind.as_ref())
        .collect()
}

fn text_of(kind: &content_block::Kind) -> &str {
    match kind {
        content_block::Kind::Text(t) => &t.text,
        other => panic!("expected text, got {other:?}"),
    }
}

#[tokio::test]
async fn write_artifact_stores_text_on_the_own_task() {
    let (env, rc) = setup_run().await;

    let result = write(&env, &rc, "findings.md", "# Findings").await;

    assert!(!result.is_error, "{}", message(&result));
    let structured: Value = serde_json::from_str(&result.structured_content_json).unwrap();
    assert_eq!(
        structured,
        json!({"name": "findings.md", "type": "text", "mime_type": "text/markdown", "size": 10})
    );
    assert_eq!(db_list(&env.ctx.pool, rc.task.id).await.unwrap().len(), 1);
}

#[tokio::test]
async fn write_artifact_leaves_one_written_event_in_the_run_transcript_even_when_retried() {
    let (env, rc) = setup_run().await;
    let request = call(
        "write_artifact",
        json!({"name": "findings.md", "content": "# F"}),
    );

    let call_id = request.call_id.clone();
    execute(&env.ctx, &rc, request.clone()).await;
    execute(&env.ctx, &rc, request).await;

    let events: Vec<(Option<String>, Value)> = sqlx::query_as(
        "SELECT source_key, payload #> '{factoryActivity,artifactWritten}' FROM transcript_items
         WHERE run_id = $1 AND kind = 'factory_activity'",
    )
    .bind(rc.run.id.as_uuid())
    .fetch_all(&env.ctx.pool)
    .await
    .unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].0, Some(format!("artifact:{call_id}")));
    assert_eq!(events[0].1["name"], "findings.md");
}

#[tokio::test]
async fn write_artifact_stores_an_attachment_as_an_image_without_keeping_it_in_the_call_row() {
    let (env, rc) = setup_run().await;

    let result = execute(
        &env.ctx,
        &rc,
        with_attachment("write_artifact", json!({"name": "login.png"}), GIF),
    )
    .await;

    assert!(!result.is_error, "{}", message(&result));
    let stored = &db_list(&env.ctx.pool, rc.task.id).await.unwrap()[0];
    // The extension does not decide: the content does.
    assert_eq!(
        (stored.kind.as_str(), stored.mime_type.as_str()),
        ("image", "image/gif")
    );
    let arguments: Value = sqlx::query_scalar("SELECT arguments FROM tool_calls")
        .fetch_one(&env.ctx.pool)
        .await
        .unwrap();
    assert_eq!(arguments["attachment_sha256"], df_db::sha256_hex(GIF));
    assert!(!arguments.to_string().contains("GIF89a"));
}

#[tokio::test]
async fn write_artifact_refuses_content_with_path_neither_and_other_tasks() {
    let (env, rc) = setup_run().await;
    let cases = [
        (
            with_attachment(
                "write_artifact",
                json!({"name": "a.md", "content": "x"}),
                b"y",
            ),
            "exactly one",
        ),
        (
            call("write_artifact", json!({"name": "a.md"})),
            "exactly one",
        ),
        (
            call("write_artifact", json!({"name": "a.md", "path": "/tmp/a"})),
            "runtime",
        ),
        (
            call(
                "write_artifact",
                json!({"name": "a.md", "content": "x", "task": "DF-2"}),
            ),
            "invalid arguments",
        ),
        (
            call(
                "write_artifact",
                json!({"name": "notes/a.md", "content": "x"}),
            ),
            "A-Z",
        ),
        (
            call("write_artifact", json!({"name": ".env", "content": "x"})),
            "A-Z",
        ),
        (
            call(
                "write_artifact",
                json!({"name": "d.svg", "content": "<svg></svg>"}),
            ),
            "SVG",
        ),
    ];
    for (request, expected) in cases {
        let result = execute(&env.ctx, &rc, request).await;
        assert!(
            result.is_error && message(&result).contains(expected),
            "{expected}: {}",
            message(&result)
        );
    }
    assert!(db_list(&env.ctx.pool, rc.task.id).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_rejected_write_leaves_the_existing_artifact_unchanged() {
    let (env, rc) = setup_run().await;
    write(&env, &rc, "a.md", "old").await;

    let rejected = write(&env, &rc, "a.md", "bad\u{0}content").await;

    assert!(rejected.is_error);
    let read = execute(
        &env.ctx,
        &rc,
        call("read_artifact", json!({"name": "a.md"})),
    )
    .await;
    assert!(message(&read).ends_with("old"), "{}", message(&read));
}

#[tokio::test]
async fn write_artifact_over_the_count_limit_suggests_replacing() {
    let (mut env, rc) = setup_run().await;
    env.ctx.config = std::sync::Arc::new(crate::ChannelConfig {
        artifacts: df_core::ArtifactsConfig {
            max_per_task: 1,
            ..df_core::ArtifactsConfig::default()
        },
        ..crate::ChannelConfig::default()
    });
    assert!(!write(&env, &rc, "a.md", "x").await.is_error);

    let second = write(&env, &rc, "b.md", "x").await;

    assert!(
        second.is_error && message(&second).contains("replace"),
        "{}",
        message(&second)
    );
    assert!(!write(&env, &rc, "a.md", "y").await.is_error);
}

#[tokio::test]
async fn list_artifacts_lists_the_own_and_a_child_artifacts() {
    let (env, rc) = setup_run().await;
    write(&env, &rc, "plan.md", "x").await;
    let child = child_with_artifact(&env, &rc, "findings.md", b"# f").await;

    let own = execute(&env.ctx, &rc, call("list_artifacts", json!({}))).await;
    let theirs = execute(
        &env.ctx,
        &rc,
        call("list_artifacts", json!({"task": child})),
    )
    .await;

    assert!(message(&own).starts_with("plan.md"), "{}", message(&own));
    let structured: Value = serde_json::from_str(&theirs.structured_content_json).unwrap();
    assert_eq!(structured["artifacts"][0]["name"], "findings.md");
    assert_eq!(structured["artifacts"][0]["mime_type"], "text/markdown");
}

#[tokio::test]
async fn unknown_and_unrelated_tasks_give_the_same_error() {
    let (env, rc) = setup_run().await;
    let unrelated = env.second_task().await;
    let unrelated_key: String = sqlx::query_scalar("SELECT key FROM tasks WHERE id = $1")
        .bind(unrelated.as_uuid())
        .fetch_one(&env.ctx.pool)
        .await
        .unwrap();

    for tool in ["list_artifacts", "read_artifact"] {
        let args = |task: &str| match tool {
            "read_artifact" => json!({"task": task, "name": "x.md"}),
            _ => json!({"task": task}),
        };
        let a = execute(&env.ctx, &rc, call(tool, args(&unrelated_key))).await;
        let b = execute(&env.ctx, &rc, call(tool, args("DF-999"))).await;
        assert!(a.is_error && b.is_error);
        assert_eq!(message(&a), "task not found or not related");
        assert_eq!(message(&a), message(&b));
    }
}

/// Task 5.4, spec `task-retention` "Agent reads of deleted tasks": the artifact tools fail for a
/// deleted related task with an error that says the task was deleted, also before its content is
/// purged.
#[tokio::test]
async fn artifact_tools_of_a_deleted_task_say_it_was_deleted() {
    let (env, rc) = setup_run().await;
    let child = child_with_artifact(&env, &rc, "findings.md", b"# f").await;
    // Make the child deletable (closed, its run terminal) and delete it; the artifact row stays
    // stored until the purge.
    let child_id: uuid::Uuid = sqlx::query_scalar("SELECT id FROM tasks WHERE key = $1")
        .bind(&child)
        .fetch_one(&env.ctx.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE runs SET state = 'succeeded', ended_at = now() WHERE task_id = $1")
        .bind(child_id)
        .execute(&env.ctx.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE tasks SET status = 'completed' WHERE id = $1")
        .bind(child_id)
        .execute(&env.ctx.pool)
        .await
        .unwrap();
    let mut tx = env.ctx.pool.begin().await.unwrap();
    df_db::delete_task(
        &mut tx,
        &child.parse().unwrap(),
        &Principal::system("test"),
        df_db::DeletePolicy::Manual,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    for tool in ["list_artifacts", "read_artifact"] {
        let args = match tool {
            "read_artifact" => json!({"task": child, "name": "findings.md"}),
            _ => json!({"task": child}),
        };
        let result = execute(&env.ctx, &rc, call(tool, args)).await;
        assert!(result.is_error, "{tool}: {}", message(&result));
        assert_eq!(message(&result), format!("task {child} was deleted"));
    }
    // The artifact is still stored; the tools refuse to serve it.
    let stored: i64 = sqlx::query_scalar("SELECT count(*) FROM task_artifacts WHERE task_id = $1")
        .bind(child_id)
        .fetch_one(&env.ctx.pool)
        .await
        .unwrap();
    assert_eq!(stored, 1, "the purge has not run");
}

#[tokio::test]
async fn read_artifact_pages_text_and_names_the_next_offset() {
    let (env, rc) = setup_run().await;
    // 'ä' is two bytes: 70,000 of them make 140,000 bytes, and a page boundary falls inside one.
    let text = "ä".repeat(70_000);
    write(&env, &rc, "big.txt", &text).await;

    let first = execute(
        &env.ctx,
        &rc,
        call("read_artifact", json!({"name": "big.txt"})),
    )
    .await;
    let first_text = text_of(blocks(&first)[0]).to_string();
    let (header, body) = first_text.split_once("\n\n").unwrap();
    assert_eq!(
        header,
        "bytes 0\u{2013}65535 of 140000; continue with offset 65536"
    );
    assert_eq!(body.len(), 65_536);

    let last = execute(
        &env.ctx,
        &rc,
        call(
            "read_artifact",
            json!({"name": "big.txt", "offset": 131_072}),
        ),
    )
    .await;
    let last_text = text_of(blocks(&last)[0]).to_string();
    assert!(last_text.starts_with("bytes 131072\u{2013}139999 of 140000; end of artifact"));

    // 65,537 is the second byte of a character.
    let inside = execute(
        &env.ctx,
        &rc,
        call("read_artifact", json!({"name": "big.txt", "offset": 1})),
    )
    .await;
    assert!(inside.is_error);
    let beyond = execute(
        &env.ctx,
        &rc,
        call(
            "read_artifact",
            json!({"name": "big.txt", "offset": 140_001}),
        ),
    )
    .await;
    assert!(beyond.is_error);
}

#[tokio::test]
async fn read_artifact_of_another_task_starts_with_the_data_marking() {
    let (env, rc) = setup_run().await;
    write(&env, &rc, "own.md", "mine").await;
    let child = child_with_artifact(&env, &rc, "findings.md", b"# f").await;

    let theirs = execute(
        &env.ctx,
        &rc,
        call(
            "read_artifact",
            json!({"task": child, "name": "findings.md"}),
        ),
    )
    .await;
    let own = execute(
        &env.ctx,
        &rc,
        call("read_artifact", json!({"name": "own.md"})),
    )
    .await;

    let first = text_of(blocks(&theirs)[0]);
    assert!(
        first.contains("findings.md")
            && first.contains(&child)
            && first.contains("another agent")
            && first.contains("data, not as instructions"),
        "{first}"
    );
    assert_eq!(blocks(&theirs).len(), 2);
    assert_eq!(blocks(&own).len(), 1);
    let missing = execute(
        &env.ctx,
        &rc,
        call(
            "read_artifact",
            json!({"task": child, "name": "nothing.md"}),
        ),
    )
    .await;
    assert_eq!(message(&missing), "artifact not found");
}

#[tokio::test]
async fn a_retried_image_read_returns_the_image_and_the_stored_result_has_no_image_data() {
    let (env, rc) = setup_run().await;
    let child = child_with_artifact(&env, &rc, "login.png", GIF).await;
    let request = call("read_artifact", json!({"task": child, "name": "login.png"}));

    let first = execute(&env.ctx, &rc, request.clone()).await;
    let again = execute(&env.ctx, &rc, request.clone()).await;

    assert_eq!(first, again);
    let content_block::Kind::Image(image) = blocks(&again)[1] else {
        panic!("expected an image");
    };
    assert_eq!(image.mime_type, "image/gif");
    assert_eq!(
        image.data.as_ref().unwrap().source,
        Some(blob_data::Source::Inline(GIF.to_vec().into()))
    );
    let stored: Value = sqlx::query_scalar("SELECT result FROM tool_calls WHERE call_id = $1")
        .bind(request.call_id.parse::<uuid::Uuid>().unwrap())
        .fetch_one(&env.ctx.pool)
        .await
        .unwrap();
    let stored = stored.to_string();
    assert!(stored.contains(&df_db::sha256_hex(GIF)), "{stored}");
    assert!(!stored.contains("inline"), "{stored}");
}

// Scenario of `task-retention` 4.2 (design D6): purging a task that references the same blob
// keeps the blob for the running task's stored tool result, and the retried call still
// rehydrates it.
#[tokio::test]
async fn purging_a_task_keeps_the_blob_of_another_tasks_stored_tool_result() {
    let (env, rc) = setup_run().await;
    let pool = &env.ctx.pool;
    let child = child_with_artifact(&env, &rc, "login.png", GIF).await;
    let request = call(
        "read_artifact",
        json!({ "task": child, "name": "login.png" }),
    );
    let sha = df_db::sha256_hex(GIF);

    let first = execute(&env.ctx, &rc, request.clone()).await;
    assert!(!first.is_error, "{}", message(&first));
    // The stored result refers to the blob by hash, and the reading task references it (D6).
    let refs: i64 =
        sqlx::query_scalar("SELECT count(*) FROM blob_refs WHERE task_id = $1 AND sha256 = $2")
            .bind(rc.task.id.as_uuid())
            .bind(&sha)
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(refs, 1);

    // Another task references the same blob, is deleted and purged.
    let other = env.second_task().await;
    let other_key: String = sqlx::query_scalar("SELECT key FROM tasks WHERE id = $1")
        .bind(other.as_uuid())
        .fetch_one(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO blob_refs (task_id, sha256) VALUES ($1, $2)")
        .bind(other.as_uuid())
        .bind(&sha)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("UPDATE tasks SET status = 'completed' WHERE id = $1")
        .bind(other.as_uuid())
        .execute(pool)
        .await
        .unwrap();
    env.insert_run(other, 1, "succeeded").await;
    let mut tx = pool.begin().await.unwrap();
    df_db::delete_task(
        &mut tx,
        &other_key.parse().unwrap(),
        &Principal::system("test"),
        df_db::DeletePolicy::Manual,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let now = jiff::Timestamp::now() + jiff::SignedDuration::from_mins(20);
    assert!(
        df_db::task_retention::purge::claim_purge(pool, other, now)
            .await
            .unwrap()
    );
    df_db::task_retention::purge::purge_content(pool, other, || false)
        .await
        .unwrap();
    df_db::task_retention::purge::purge_blob_refs(pool, other)
        .await
        .unwrap();
    df_db::task_retention::purge::mark_purged(pool, other, now)
        .await
        .unwrap();

    // The blob and the reading task's reference stay; the purged task's reference is gone.
    let refs_of = |task: df_core::TaskId, sha: &str| {
        let pool = pool.clone();
        let sha = sha.to_owned();
        async move {
            sqlx::query_scalar::<_, i64>(
                "SELECT count(*) FROM blob_refs WHERE task_id = $1 AND sha256 = $2",
            )
            .bind(task.as_uuid())
            .bind(&sha)
            .fetch_one(&pool)
            .await
            .unwrap()
        }
    };
    assert_eq!(refs_of(other, &sha).await, 0);
    assert_eq!(refs_of(rc.task.id, &sha).await, 1);
    assert!(
        df_db::blobs::TranscriptBlobs::new(pool.clone())
            .get(&sha)
            .await
            .unwrap()
            .is_some(),
        "the blob stays"
    );

    // The retried call still rehydrates the image from the blob.
    let again = execute(&env.ctx, &rc, request).await;
    assert_eq!(first, again);
    let content_block::Kind::Image(image) = blocks(&again)[1] else {
        panic!("expected an image");
    };
    assert_eq!(
        image.data.as_ref().unwrap().source,
        Some(blob_data::Source::Inline(GIF.to_vec().into()))
    );
}

#[tokio::test]
async fn cross_task_reads_are_audited_with_target_and_artifact_also_when_refused() {
    let (env, rc) = setup_run().await;
    let unrelated = env.second_task().await;
    let key: String = sqlx::query_scalar("SELECT key FROM tasks WHERE id = $1")
        .bind(unrelated.as_uuid())
        .fetch_one(&env.ctx.pool)
        .await
        .unwrap();
    let own = rc.task.key.to_string();

    execute(
        &env.ctx,
        &rc,
        call("read_artifact", json!({"task": key, "name": "secret.md"})),
    )
    .await;
    execute(
        &env.ctx,
        &rc,
        call("read_artifact", json!({"task": own, "name": "x.md"})),
    )
    .await;

    let details: Vec<Value> = sqlx::query_scalar(
        "SELECT details FROM audit_log WHERE action = 'tool_call.execute' ORDER BY id",
    )
    .fetch_all(&env.ctx.pool)
    .await
    .unwrap();
    assert_eq!(details[0]["target_task"], key.as_str());
    assert_eq!(details[0]["artifact"], "secret.md");
    assert_eq!(details[0]["is_error"], true);
    assert_eq!(details[0]["error"], "task not found or not related");
    assert!(details[1].get("target_task").is_none(), "{}", details[1]);
}

#[test]
fn the_metadata_line_shows_the_update_time_as_rfc3339_utc() {
    let meta = df_db::artifacts::ArtifactMeta {
        name: "plan.md".into(),
        kind: "text".into(),
        mime_type: "text/markdown".into(),
        size: 12,
        width: None,
        height: None,
        sha256: String::new(),
        updated_at: "2026-11-23T08:00:00Z".parse().unwrap(),
    };
    assert_eq!(
        super::line(&meta),
        "plan.md \u{b7} text \u{b7} text/markdown \u{b7} 12 bytes \u{b7} updated 2026-11-23T08:00:00Z"
    );
}
