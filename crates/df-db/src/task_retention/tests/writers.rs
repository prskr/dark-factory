use super::*;

// --- Section 3.2: no new content for deleted tasks (spec "No new content for deleted tasks",
// design D9) ---

// Scenario "Pull request sync after delete" (writer guard, D9): the transcript item writer
// refuses a deleted task where it takes its lock.
#[tokio::test]
async fn the_transcript_writer_refuses_a_deleted_task() {
    let env = env().await;
    let (task, run) = deleted_task_with_run(&env).await;
    let event = df_proto::transcript::v1::Event {
        schema_version: 1,
        occurred_at: None,
        turn_id: "t1".into(),
        kind: Some(df_proto::transcript::v1::event::Kind::AgentMessageChunk(
            df_proto::transcript::v1::AgentMessageChunk {
                message_id: "m".into(),
                content: Some(df_proto::transcript::v1::ContentBlock::text("hi")),
            },
        )),
    };

    let error = crate::transcript::testing::store_event(&env.pool, task.id, run, 1, event)
        .await
        .unwrap_err();

    assert!(
        matches!(&error, DbError::TaskDeleted(key) if *key == task.key),
        "{error}"
    );
    let items: i64 = sqlx::query_scalar("SELECT count(*) FROM transcript_items WHERE task_id = $1")
        .bind(task.id.as_uuid())
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(items, 0, "nothing is stored");
}

// Scenario "artifact write on a deleted task is refused" (D9, D13): the write is refused before
// the put, so no blob key is stored.
#[tokio::test]
async fn an_artifact_write_is_refused_for_a_deleted_task() {
    let env = env().await;
    let (task, run) = deleted_task_with_run(&env).await;
    let limits = df_core::config::ArtifactsConfig::default();
    let bytes = b"# Report".to_vec();
    let sniffed = df_core::artifacts::check_artifact("report.md", &bytes, &limits).unwrap();

    let error = crate::artifacts::write_artifact(
        &env.pool,
        crate::artifacts::NewArtifact {
            task_id: task.id,
            run_id: run,
            call_id: "c1",
            name: "report.md",
            sniffed: &sniffed,
            content: &bytes,
            max_per_task: limits.max_per_task,
        },
    )
    .await
    .unwrap_err();

    assert!(
        matches!(&error, crate::artifacts::WriteArtifactError::Db(DbError::TaskDeleted(key)) if *key == task.key),
        "{error}"
    );
    assert_eq!(stored_keys(&env.pool, task.id).await, 0, "no key was put");
}

// D13: a writer that passed the first check before the deletion and is refused in its metadata
// transaction deletes the key it put, so no orphan is left behind.
#[tokio::test]
async fn an_artifact_write_racing_the_delete_leaves_no_key_behind() {
    let env = env().await;
    let task = env.task_in(None, TaskStatus::Completed).await;
    let run = env.run(&task, 1, "succeeded").await;

    // The delete holds the subtree locks, uncommitted: the write's first check still sees a
    // live task and puts, then its metadata transaction queues behind the locks.
    let mut delete_tx = env.pool.begin().await.unwrap();
    delete_task(&mut delete_tx, &task.key, &manual(), DeletePolicy::Manual)
        .await
        .unwrap();

    let pool = env.pool.clone();
    let task_id = task.id;
    let key = task.key.clone();
    let write = tokio::spawn(async move {
        let limits = df_core::config::ArtifactsConfig::default();
        let sniffed =
            df_core::artifacts::check_artifact("report.md", b"# Report", &limits).unwrap();
        crate::artifacts::write_artifact(
            &pool,
            crate::artifacts::NewArtifact {
                task_id,
                run_id: run,
                call_id: "c1",
                name: "report.md",
                sniffed: &sniffed,
                content: b"# Report",
                max_per_task: limits.max_per_task,
            },
        )
        .await
    });
    df_test_postgres::wait_for_lock_wait(&env.pool).await;
    delete_tx.commit().await.unwrap();

    let error = write.await.unwrap().unwrap_err();
    assert!(
        matches!(&error, crate::artifacts::WriteArtifactError::Db(DbError::TaskDeleted(k)) if *k == key),
        "{error}"
    );
    assert_eq!(
        stored_keys(&env.pool, task.id).await,
        0,
        "the put key was deleted again"
    );
}

// D9: a session snapshot write is refused for a deleted task.
#[tokio::test]
async fn a_session_snapshot_write_is_refused_for_a_deleted_task() {
    let env = env().await;
    let (task, run) = deleted_task_with_run(&env).await;

    let error = crate::task_session_states::store(&env.pool, task.id, run, "session", b"data")
        .await
        .unwrap_err();

    assert!(
        matches!(&error, DbError::TaskDeleted(key) if *key == task.key),
        "{error}"
    );
    assert_eq!(stored_keys(&env.pool, task.id).await, 0, "no key was put");
}

// Scenario "Late usage report" (spec "No new content for deleted tasks", D4): a usage record of
// a deleted task is ignored, and a retried batch changes nothing.
#[tokio::test]
async fn a_usage_record_of_a_deleted_task_is_ignored() {
    let env = env().await;
    let (task, run) = deleted_task_with_run(&env).await;
    let record = crate::model_usage::UsageRecord {
        request_id: Uuid::now_v7(),
        caller: crate::model_usage::UsageCaller::Run(run.as_uuid()),
        recorded_at: Timestamp::now(),
        model: Some("test-model".into()),
        wire_api: df_core::model_provider::WireApi::OpenAiChat,
        upstream_status: Some(200),
        usage_known: true,
        input_tokens: 10,
        output_tokens: 5,
        cache_read_tokens: 0,
        cache_write_tokens: 0,
    };

    let first = crate::model_usage::insert_usage(&env.pool, &record)
        .await
        .unwrap();
    let retried = crate::model_usage::insert_usage(&env.pool, &record)
        .await
        .unwrap();

    assert_eq!(first, crate::model_usage::Inserted::DeletedTask);
    assert_eq!(retried, crate::model_usage::Inserted::DeletedTask);
    let stored: i64 = sqlx::query_scalar("SELECT count(*) FROM model_usage WHERE run_id = $1")
        .bind(run.as_uuid())
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(stored, 0, "no usage row is stored");
    let _ = task;
}

// Spec `model-usage`, scenario "Retried report after deletion": a minion usage record of a
// deleted task is ignored, like a run record (D4).
#[tokio::test]
async fn a_minion_usage_record_of_a_deleted_task_is_ignored() {
    let env = env().await;
    let task = deleted_task(&env).await;
    let record = crate::model_usage::UsageRecord {
        request_id: Uuid::now_v7(),
        caller: crate::model_usage::UsageCaller::Minion(crate::model_usage::MinionCaller {
            job: "task-title".into(),
            project_id: Some(env.project.as_uuid()),
            task_id: Some(task.id.as_uuid()),
            persona_id: Some(env.persona.as_uuid()),
        }),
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

    let inserted = crate::model_usage::insert_usage(&env.pool, &record)
        .await
        .unwrap();

    assert_eq!(inserted, crate::model_usage::Inserted::DeletedTask);
    let stored: i64 = sqlx::query_scalar("SELECT count(*) FROM model_usage WHERE task_id = $1")
        .bind(task.id.as_uuid())
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(stored, 0, "no usage row is stored");
}

// D9: a Git push record of a deleted task is refused.
#[tokio::test]
async fn a_git_push_record_is_refused_for_a_deleted_task() {
    let env = env().await;
    let (task, run) = deleted_task_with_run(&env).await;
    let record = crate::git_pushes::PushRecord {
        push_id: Uuid::now_v7(),
        run_id: run,
        gateway_pod: "gateway-0".into(),
        refs: vec![crate::git_pushes::RefUpdate {
            name: "refs/heads/factory/task/DF-1".into(),
            old_sha: "0".repeat(40),
            new_sha: "a".repeat(40),
            verdict: crate::git_pushes::PushVerdict::Accepted,
            reason: String::new(),
        }],
        verdict: crate::git_pushes::PushVerdict::Accepted,
        bytes: 1024,
        duration: std::time::Duration::from_millis(250),
        findings: Vec::new(),
        approval_requested: false,
    };

    let error = crate::git_pushes::record_push(&env.pool, &record)
        .await
        .unwrap_err();

    assert!(
        matches!(&error, DbError::TaskDeleted(key) if *key == task.key),
        "{error}"
    );
    let stored: i64 = sqlx::query_scalar("SELECT count(*) FROM git_pushes WHERE run_id = $1")
        .bind(run.as_uuid())
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(stored, 0, "no push record is stored");
}

// D9: a webhook event for a deleted task is dropped, nothing is queued.
#[tokio::test]
async fn a_webhook_event_is_dropped_for_a_deleted_task() {
    let env = env().await;
    let (task, _) = deleted_task_with_run(&env).await;
    let event = df_core::webhooks::WebhookEvent::CommentCreated {
        number: 12,
        is_pull_request: true,
        actor: "carol".into(),
        mentions: vec!["df-bot".into()],
    };

    let mut tx = env.pool.begin().await.unwrap();
    let queued = crate::webhooks::queue_event_tx(&mut tx, task.id, &event)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    assert!(!queued, "the event is refused");
    let messages: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM task_messages WHERE task_id = $1 AND author->>'reason' = 'webhook'",
    )
    .bind(task.id.as_uuid())
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(messages, 0, "nothing is queued");
}
