use df_telemetry::testing::{Probe, capture};
use uuid::Uuid;

use super::*;
use crate::call::{CompleteReply, FakeModelCall};
use crate::testing::{seed, turn_on};

#[expect(
    clippy::unnecessary_wraps,
    reason = "the scripted answers of the fake are results"
)]
fn reply(text: &str) -> Result<CompleteReply, ModelCallError> {
    Ok(CompleteReply {
        text: text.into(),
        truncated: false,
    })
}

fn minion(call: &Arc<FakeModelCall>, pool: &PgPool, probe: &Probe) -> Minion {
    Minion::new(call.clone(), pool.clone(), Metrics::new(&probe.meter()))
}

const SECRET_DESCRIPTION: &str = "Stop duplicate nightly backups (secret-input)";

#[tokio::test]
async fn nothing_is_called_while_the_minion_is_off() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let (call, probe) = (Arc::new(FakeModelCall::text("Title")), Probe::new());

    let result = minion(&call, &pool, &probe)
        .task_title(About::default(), "description")
        .await;

    assert!(matches!(result, Err(MinionError::Off)));
    assert!(call.calls().is_empty());
    let attrs = [("job", "task-title"), ("outcome", "skipped")];
    assert_eq!(probe.total("df.minion.jobs", &attrs), 1.0);
}

#[tokio::test]
async fn a_title_call_carries_the_job_its_references_the_limit_and_the_framed_input() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let seed = seed(&pool).await;
    turn_on(&pool, &seed).await;
    let (call, probe) = (
        Arc::new(FakeModelCall::new([reply("\"Stop duplicate backups\"")])),
        Probe::new(),
    );
    let task = Uuid::now_v7();

    let title = minion(&call, &pool, &probe)
        .task_title(
            About {
                project_id: Some(seed.project),
                task_id: Some(task),
                persona_id: None,
            },
            SECRET_DESCRIPTION,
        )
        .await
        .unwrap();

    assert_eq!(title, "Stop duplicate backups");
    let calls = call.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].caller.job, JobKind::TaskTitle);
    assert_eq!(calls[0].caller.about.task_id, Some(task));
    assert_eq!(calls[0].caller.about.project_id, Some(seed.project));
    assert_eq!(calls[0].max_output_tokens, 2048);
    assert_eq!(calls[0].deadline, std::time::Duration::from_secs(60));
    assert!(calls[0].input.contains(SECRET_DESCRIPTION));
    assert!(!calls[0].instructions.contains(SECRET_DESCRIPTION));
    let attrs = [("job", "task-title"), ("outcome", "ok")];
    assert_eq!(probe.total("df.minion.jobs", &attrs), 1.0);
}

#[tokio::test]
async fn a_skill_description_call_has_its_own_limits_and_enqueues_no_outbox_job() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let seed = seed(&pool).await;
    turn_on(&pool, &seed).await;
    let (call, probe) = (
        Arc::new(FakeModelCall::new([reply(
            "Write release notes.\nLoad it for releases.",
        )])),
        Probe::new(),
    );

    let described = minion(&call, &pool, &probe)
        .skill_description(About::default(), "Explain how to write release notes.")
        .await
        .unwrap();

    assert_eq!(described, "Write release notes. Load it for releases.");
    let calls = call.calls();
    assert_eq!(calls[0].caller.job, JobKind::SkillDescription);
    assert_eq!(calls[0].max_output_tokens, 4096);
    assert_eq!(calls[0].deadline, std::time::Duration::from_secs(90));
    assert!(calls[0].input.contains("release notes"));
    let attrs = [("job", "skill-description"), ("outcome", "ok")];
    assert_eq!(probe.total("df.minion.jobs", &attrs), 1.0);
    let queued: i64 = sqlx::query_scalar("SELECT count(*) FROM outbox WHERE kind LIKE '%skill%'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(queued, 0);
}

#[tokio::test]
async fn a_failed_call_is_logged_at_warn_without_input_or_output_and_counted_as_failed() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let seed = seed(&pool).await;
    turn_on(&pool, &seed).await;
    let (call, probe) = (
        Arc::new(FakeModelCall::new([Err(ModelCallError::Retryable(
            "UNAVAILABLE: gone".into(),
        ))])),
        Probe::new(),
    );
    let (logs, _guard) = capture("warn");

    let result = minion(&call, &pool, &probe)
        .task_title(About::default(), SECRET_DESCRIPTION)
        .await;

    assert!(matches!(result, Err(MinionError::Call(_))));
    let logged = logs.text();
    assert!(logged.contains("factory minion job failed"), "{logged}");
    assert!(logged.contains("task-title"), "{logged}");
    assert!(logged.contains("WARN"), "{logged}");
    assert!(!logged.contains("secret-input"), "{logged}");
    let attrs = [("job", "task-title"), ("outcome", "failed")];
    assert_eq!(probe.total("df.minion.jobs", &attrs), 1.0);
}

#[tokio::test]
async fn an_answer_that_is_empty_after_sanitizing_is_rejected_and_counted() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let seed = seed(&pool).await;
    turn_on(&pool, &seed).await;
    let (call, probe) = (
        Arc::new(FakeModelCall::new([reply("  \"\"  ")])),
        Probe::new(),
    );

    let result = minion(&call, &pool, &probe)
        .task_title(About::default(), "d")
        .await;

    assert!(matches!(result, Err(MinionError::Rejected(_))));
    let attrs = [("job", "task-title"), ("outcome", "rejected_output")];
    assert_eq!(probe.total("df.minion.jobs", &attrs), 1.0);
}

#[tokio::test]
async fn an_empty_answer_at_the_output_limit_names_the_limit() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let seed = seed(&pool).await;
    turn_on(&pool, &seed).await;
    let (call, probe) = (
        Arc::new(FakeModelCall::new([Ok(CompleteReply {
            text: String::new(),
            truncated: true,
        })])),
        Probe::new(),
    );

    let error = minion(&call, &pool, &probe)
        .task_title(About::default(), "d")
        .await
        .unwrap_err();

    assert!(error.to_string().contains("output limit"), "{error}");
}

#[tokio::test]
async fn the_summary_job_sends_its_sections_and_rejects_an_answer_without_the_headings() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let seed = seed(&pool).await;
    turn_on(&pool, &seed).await;
    let good = "## Requests and intent\nA\n## User messages\n- b\n## Next step\nC";
    let (call, probe) = (
        Arc::new(FakeModelCall::new([
            reply(good),
            reply("## Requests and intent\nA"),
        ])),
        Probe::new(),
    );
    let minion = minion(&call, &pool, &probe);
    let entries = vec!["user: fix it".to_owned()];

    let summary = minion
        .continuation_summary(About::default(), "T", "D", &entries)
        .await
        .unwrap();
    let rejected = minion
        .continuation_summary(About::default(), "T", "D", &entries)
        .await;

    assert_eq!(summary, good);
    assert!(matches!(rejected, Err(MinionError::Rejected(_))));
    let calls = call.calls();
    assert_eq!(calls[0].caller.job, JobKind::ContinuationSummary);
    assert_eq!(calls[0].max_output_tokens, 32768);
    assert!(calls[0].instructions.contains("## Next step"));
    assert!(calls[0].input.contains("user: fix it"));
}
