use df_telemetry::testing::Probe;
use opentelemetry::KeyValue;

use super::*;

/// Counts into `df.agent.tokens` and `df.minion.tokens` like the binary does (project, persona,
/// model and token type as attributes), or nowhere.
struct Counter(
    Option<(
        opentelemetry::metrics::Counter<u64>,
        opentelemetry::metrics::Counter<u64>,
    )>,
);

impl Counter {
    fn on(probe: &Probe) -> Self {
        Self(Some((
            probe.meter().u64_counter("df.agent.tokens").build(),
            probe.meter().u64_counter("df.minion.tokens").build(),
        )))
    }
}

fn add(
    tokens: &opentelemetry::metrics::Counter<u64>,
    project: &str,
    persona: &str,
    model: &str,
    counts: [(&'static str, u64); 4],
) {
    for (token_type, count) in counts.into_iter().filter(|(_, count)| *count > 0) {
        tokens.add(
            count,
            &[
                KeyValue::new("project", project.to_owned()),
                KeyValue::new("persona", persona.to_owned()),
                KeyValue::new("model", model.to_owned()),
                KeyValue::new("token_type", token_type),
            ],
        );
    }
}

fn add_minion(
    tokens: &opentelemetry::metrics::Counter<u64>,
    model: &str,
    counts: [(&'static str, u64); 4],
) {
    for (token_type, count) in counts.into_iter().filter(|(_, count)| *count > 0) {
        tokens.add(
            count,
            &[
                KeyValue::new("model", model.to_owned()),
                KeyValue::new("token_type", token_type),
            ],
        );
    }
}

impl TokenCounter for Counter {
    fn record_tokens(
        &self,
        project: &str,
        persona: &str,
        model: &str,
        counts: [(&'static str, u64); 4],
    ) {
        if let Some((agent, _)) = &self.0 {
            add(agent, project, persona, model, counts);
        }
    }

    fn record_minion_tokens(&self, _job: &str, model: &str, counts: [(&'static str, u64); 4]) {
        if let Some((_, minion)) = &self.0 {
            add_minion(minion, model, counts);
        }
    }
}

fn minion_message(job: &str, task: Option<Uuid>) -> pb::UsageRecord {
    pb::UsageRecord {
        run_id: String::new(),
        minion: Some(df_proto::inference::v1::MinionCaller {
            job: job.into(),
            task_id: task.map_or_default(|id| id.to_string()),
            ..df_proto::inference::v1::MinionCaller::default()
        }),
        ..message(Uuid::nil(), "claude-haiku-5-5", 300, 12)
    }
}

/// A run (any state) to attach usage to.
async fn run(pool: &PgPool) -> Uuid {
    let (project, persona, task, run) = (
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
    );
    let (credential, provider) = (Uuid::now_v7(), Uuid::now_v7());
    for (query, id) in [
        (
            "INSERT INTO projects (id, key, name, repo_url, image) VALUES ($1, 'DF', 'P', 'https://g/o/r.git', 'img')",
            project,
        ),
        (
            "INSERT INTO credential_refs (id, name, secret_ref) VALUES ($1, 'c', 'k8s://s/k')",
            credential,
        ),
    ] {
        sqlx::query(query).bind(id).execute(pool).await.unwrap();
    }
    sqlx::query("INSERT INTO model_providers (id, name, credential_ref_id, credential_scheme) VALUES ($1, 'p', $2, 'bearer')")
        .bind(provider)
        .bind(credential)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO model_provider_apis (provider_id, wire_api, upstream_url) VALUES ($1, 'openai-chat', 'https://llm.example.test')")
        .bind(provider)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO model_provider_models (provider_id, model_id, wire_api) VALUES ($1, 'test-model', 'openai-chat')")
        .bind(provider)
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
    sqlx::query("INSERT INTO runs (id, task_id, number, state) VALUES ($1, $2, 1, 'running')")
        .bind(run)
        .bind(task)
        .execute(pool)
        .await
        .unwrap();
    run
}

fn message(run: Uuid, model: &str, input: u64, output: u64) -> pb::UsageRecord {
    pb::UsageRecord {
        request_id: Uuid::now_v7().to_string(),
        run_id: run.to_string(),
        at: Some(df_gateway::flow::timestamp_now()),
        model: model.into(),
        wire_api: pb::WireApi::AnthropicMessages.into(),
        upstream_status: 200,
        usage_known: true,
        input_tokens: input,
        output_tokens: output,
        ..pb::UsageRecord::default()
    }
}

async fn report(service: &UsageRecords, records: Vec<pb::UsageRecord>) {
    service
        .report(Request::new(pb::UsageBatch {
            gateway_pod: "gateway-0".into(),
            records,
        }))
        .await
        .unwrap();
}

async fn stored(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM model_usage")
        .fetch_one(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_report_twice_stores_each_request_once_and_counts_its_tokens_once() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let run = run(&pool).await;
    let probe = Probe::new();
    let service = UsageRecords::new(pool.clone(), Arc::new(Counter::on(&probe)));
    let batch = vec![message(run, "claude-sonnet-5-5", 100, 20)];

    report(&service, batch.clone()).await;
    report(&service, batch).await;

    assert_eq!(stored(&pool).await, 1);
    let base = [
        ("project", "DF"),
        ("persona", "p"),
        ("model", "claude-sonnet-5-5"),
    ];
    assert_eq!(
        probe.total(
            "df.agent.tokens",
            &[base[0], base[1], base[2], ("token_type", "input")]
        ),
        100.0
    );
    assert_eq!(
        probe.total(
            "df.agent.tokens",
            &[base[0], base[1], base[2], ("token_type", "output")]
        ),
        20.0
    );
}

#[tokio::test]
async fn records_of_unknown_runs_and_invalid_records_are_dropped_and_the_rest_is_stored() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let run = run(&pool).await;
    let service = UsageRecords::new(pool.clone(), Arc::new(Counter(None)));
    let invalid = pb::UsageRecord {
        request_id: "not-a-uuid".into(),
        ..message(run, "m", 1, 1)
    };

    report(
        &service,
        vec![
            message(Uuid::now_v7(), "m", 1, 1),
            invalid,
            message(run, "m", 1, 1),
        ],
    )
    .await;

    assert_eq!(stored(&pool).await, 1);
}

#[tokio::test]
async fn a_request_without_usage_is_stored_as_unknown_and_counts_no_tokens() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let run = run(&pool).await;
    let probe = Probe::new();
    let service = UsageRecords::new(pool.clone(), Arc::new(Counter::on(&probe)));
    let unknown = pb::UsageRecord {
        usage_known: false,
        upstream_status: 0,
        model: String::new(),
        input_tokens: 0,
        output_tokens: 0,
        ..message(run, "", 0, 0)
    };

    report(&service, vec![unknown]).await;

    let known: bool = sqlx::query_scalar("SELECT usage_known FROM model_usage")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(!known);
    assert_eq!(probe.total("df.agent.tokens", &[]), 0.0);
}

async fn task_of(pool: &PgPool, run: Uuid) -> Uuid {
    sqlx::query_scalar("SELECT task_id FROM runs WHERE id = $1")
        .bind(run)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_minion_record_is_stored_with_its_job_and_task() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let task = task_of(&pool, run(&pool).await).await;
    let service = UsageRecords::new(pool.clone(), Arc::new(Counter(None)));

    report(&service, vec![minion_message("task-title", Some(task))]).await;

    let (job, stored_task): (String, Option<Uuid>) =
        sqlx::query_as("SELECT minion_job, task_id FROM model_usage WHERE caller_kind = 'minion'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!((job.as_str(), stored_task), ("task-title", Some(task)));
}

#[tokio::test]
async fn a_minion_record_with_an_unknown_task_is_stored_without_it() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let service = UsageRecords::new(pool.clone(), Arc::new(Counter(None)));

    report(
        &service,
        vec![minion_message("task-title", Some(Uuid::now_v7()))],
    )
    .await;

    let stored_task: Option<Uuid> = sqlx::query_scalar("SELECT task_id FROM model_usage")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(stored_task, None);
}

#[tokio::test]
async fn a_record_with_both_a_run_and_the_minion_or_with_neither_is_refused_as_invalid() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let run = run(&pool).await;
    let service = UsageRecords::new(pool.clone(), Arc::new(Counter(None)));
    let both = pb::UsageRecord {
        run_id: run.to_string(),
        ..minion_message("task-title", None)
    };
    let neither = pb::UsageRecord {
        run_id: String::new(),
        minion: None,
        ..message(run, "m", 1, 1)
    };

    report(&service, vec![both, neither]).await;

    assert_eq!(stored(&pool).await, 0);
}

#[tokio::test]
async fn minion_tokens_are_counted_as_minion_tokens_and_not_as_agent_tokens() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let probe = Probe::new();
    let service = UsageRecords::new(pool.clone(), Arc::new(Counter::on(&probe)));

    report(&service, vec![minion_message("task-title", None)]).await;

    let input = [("model", "claude-haiku-5-5"), ("token_type", "input")];
    assert_eq!(probe.total("df.minion.tokens", &input), 300.0);
    assert_eq!(probe.total("df.agent.tokens", &[]), 0.0);
}

#[tokio::test]
async fn tokens_are_not_counted_when_the_run_is_deleted_before_label_resolution() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let run = run(&pool).await;

    // The labels query returns the project key and persona handle while the run exists.
    let labels = run_metric_labels(&pool, run).await.unwrap();
    assert!(labels.is_some());

    // After the run is deleted, the query returns None and count() skips recording.
    sqlx::query("DELETE FROM runs WHERE id = $1")
        .bind(run)
        .execute(&pool)
        .await
        .unwrap();

    let labels = run_metric_labels(&pool, run).await.unwrap();
    assert!(labels.is_none());
}
