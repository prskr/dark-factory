use super::*;

async fn run(pool: &PgPool) -> Uuid {
    seed(pool).await.3
}

/// Returns project, persona, task and run.
async fn seed(pool: &PgPool) -> (Uuid, Uuid, Uuid, Uuid) {
    let provider = crate::model_providers::tests::seed_provider(pool).await;
    let (project, persona, task, run) = (
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
    );
    sqlx::query("INSERT INTO projects (id, key, name, repo_url, image) VALUES ($1, 'DF', 'P', 'https://g/o/r.git', 'img')")
        .bind(project)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO personas (id, display_name, handle, commit_email, system_prompt, model, model_provider_id) VALUES ($1, 'p', 'p', 'p@example.org', 'x', 'test-model', $2)")
        .bind(persona)
        .bind(provider)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO tasks (id, project_id, number, key, title, title_source, persona_id, created_by) VALUES ($1, $2, 1, 'DF-1', 't', 'user', $3, '{\"kind\":\"system\",\"reason\":\"test\"}')")
        .bind(task)
        .bind(project)
        .bind(persona)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO runs (id, task_id, number, state, outcome, ended_at) VALUES ($1, $2, 1, 'succeeded', 'completed', now() - interval '1 minute')")
        .bind(run)
        .bind(task)
        .execute(pool)
        .await
        .unwrap();
    (project, persona, task, run)
}

fn record(run_id: Uuid) -> UsageRecord {
    UsageRecord {
        request_id: Uuid::now_v7(),
        caller: UsageCaller::Run(run_id),
        recorded_at: Timestamp::now(),
        model: Some("claude-sonnet-5-5".into()),
        wire_api: WireApi::AnthropicMessages,
        upstream_status: Some(200),
        usage_known: true,
        input_tokens: 100,
        output_tokens: 20,
        cache_read_tokens: 0,
        cache_write_tokens: 0,
    }
}

#[tokio::test]
async fn a_retried_report_is_stored_once() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let run = run(&pool).await;
    let record = record(run);

    assert_eq!(insert_usage(&pool, &record).await.unwrap(), Inserted::New);
    assert_eq!(
        insert_usage(&pool, &record).await.unwrap(),
        Inserted::Duplicate
    );

    let stored: i64 = sqlx::query_scalar("SELECT count(*) FROM model_usage")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(stored, 1);
}

#[tokio::test]
async fn a_record_for_a_run_that_ended_a_minute_ago_is_stored() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let run = run(&pool).await;

    assert_eq!(
        insert_usage(&pool, &record(run)).await.unwrap(),
        Inserted::New
    );
}

#[tokio::test]
async fn a_record_for_an_unknown_run_is_not_stored() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;

    let outcome = insert_usage(&pool, &record(Uuid::now_v7())).await.unwrap();

    assert_eq!(outcome, Inserted::UnknownRun);
    let stored: i64 = sqlx::query_scalar("SELECT count(*) FROM model_usage")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(stored, 0);
}

#[tokio::test]
async fn a_request_without_usage_is_stored_as_unknown() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let run = run(&pool).await;
    let unknown = UsageRecord {
        model: None,
        upstream_status: None,
        usage_known: false,
        input_tokens: 0,
        output_tokens: 0,
        ..record(run)
    };

    insert_usage(&pool, &unknown).await.unwrap();

    let known: bool = sqlx::query_scalar("SELECT usage_known FROM model_usage")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(!known);
}

fn minion_record(job: &str, project: Option<Uuid>, task: Option<Uuid>) -> UsageRecord {
    UsageRecord {
        caller: UsageCaller::Minion(MinionCaller {
            job: job.into(),
            project_id: project,
            task_id: task,
            persona_id: None,
        }),
        model: Some("claude-haiku-5-5".into()),
        input_tokens: 300,
        output_tokens: 12,
        ..record(Uuid::nil())
    }
}

#[tokio::test]
async fn a_minion_record_without_a_run_is_stored() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (_, persona, _, _) = seed(&pool).await;
    let minion = UsageRecord {
        caller: UsageCaller::Minion(MinionCaller {
            job: "persona-description".into(),
            project_id: None,
            task_id: None,
            persona_id: Some(persona),
        }),
        ..minion_record("persona-description", None, None)
    };

    assert_eq!(insert_usage(&pool, &minion).await.unwrap(), Inserted::New);

    let stored = sqlx::query!(
        "SELECT caller_kind, minion_job, run_id, project_id, task_id, persona_id FROM model_usage"
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(stored.caller_kind, "minion");
    assert_eq!(stored.minion_job.as_deref(), Some("persona-description"));
    assert_eq!(stored.persona_id, Some(persona));
    assert_eq!(
        (stored.run_id, stored.project_id, stored.task_id),
        (None, None, None)
    );
}

#[tokio::test]
async fn unknown_references_of_a_minion_record_are_stored_as_null() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let minion = minion_record("task-title", Some(Uuid::now_v7()), Some(Uuid::now_v7()));

    assert_eq!(insert_usage(&pool, &minion).await.unwrap(), Inserted::New);

    let stored = sqlx::query!("SELECT project_id, task_id FROM model_usage")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!((stored.project_id, stored.task_id), (None, None));
}

#[tokio::test]
async fn the_database_refuses_a_minion_record_with_a_run_and_a_run_record_without_one() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let run = run(&pool).await;

    let with_run = sqlx::query(
        "INSERT INTO model_usage (request_id, run_id, caller_kind, minion_job, recorded_at, wire_api, usage_known) \
         VALUES ($1, $2, 'minion', 'task-title', now(), 'anthropic-messages', true)",
    )
    .bind(Uuid::now_v7())
    .bind(run)
    .execute(&pool)
    .await;
    let without_run = sqlx::query(
        "INSERT INTO model_usage (request_id, caller_kind, recorded_at, wire_api, usage_known) \
         VALUES ($1, 'run', now(), 'anthropic-messages', true)",
    )
    .bind(Uuid::now_v7())
    .execute(&pool)
    .await;

    assert!(with_run.is_err());
    assert!(without_run.is_err());
}

#[tokio::test]
async fn run_aggregates_ignore_minion_records() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (project, _, task, run) = seed(&pool).await;
    insert_usage(&pool, &record(run)).await.unwrap();
    insert_usage(
        &pool,
        &minion_record("task-title", Some(project), Some(task)),
    )
    .await
    .unwrap();

    let runs = crate::task_views::list_runs(&pool, task.into())
        .await
        .unwrap();

    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].usage.len(), 1);
    assert_eq!(runs[0].usage[0].model_id, "claude-sonnet-5-5");
    assert_eq!(runs[0].unknown_usage_requests, 0);
}

#[tokio::test]
async fn minion_usage_of_a_task_is_summed_per_model() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (project, _, task, _) = seed(&pool).await;
    for _ in 0..2 {
        insert_usage(
            &pool,
            &minion_record("task-title", Some(project), Some(task)),
        )
        .await
        .unwrap();
    }
    let unknown = UsageRecord {
        usage_known: false,
        input_tokens: 0,
        output_tokens: 0,
        ..minion_record("task-title", Some(project), Some(task))
    };
    insert_usage(&pool, &unknown).await.unwrap();

    let usage = minion_usage_of_task(&pool, task.into()).await.unwrap();

    assert_eq!(usage.unknown_usage_requests, 1);
    assert_eq!(usage.usage.len(), 1);
    assert_eq!(usage.usage[0].model_id, "claude-haiku-5-5");
    assert_eq!(usage.usage[0].input_tokens, 600);
    assert_eq!(usage.usage[0].output_tokens, 24);
}

#[tokio::test]
async fn run_metric_labels_returns_project_key_and_persona_handle() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (_, _, _, run) = seed(&pool).await;

    let labels = run_metric_labels(&pool, run).await.unwrap();

    assert_eq!(labels, Some(("DF".to_string(), "p".to_string())));
}

#[tokio::test]
async fn run_metric_labels_returns_none_for_an_unknown_run() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;

    let labels = run_metric_labels(&pool, Uuid::now_v7()).await.unwrap();

    assert!(labels.is_none());
}
