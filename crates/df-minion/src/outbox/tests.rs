use df_telemetry::testing::Probe;
use serde_json::json;
use uuid::Uuid;

use super::*;
use crate::call::{CompleteCall, CompleteReply, FakeModelCall, ModelCall};
use crate::jobs::JobKind;
use crate::metrics::Metrics;
use crate::testing::{Seed, seed, task, turn_on};

struct Setup {
    pool: PgPool,
    seed: Seed,
    call: Arc<FakeModelCall>,
    probe: Probe,
}

async fn setup(call: FakeModelCall, on: bool) -> Setup {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let seed = seed(&pool).await;
    if on {
        turn_on(&pool, &seed).await;
    }
    Setup {
        pool,
        seed,
        call: Arc::new(call),
        probe: Probe::new(),
    }
}

impl Setup {
    fn handler(&self, kind: &str) -> Arc<dyn OutboxHandler> {
        self.handler_with(kind, self.call.clone())
    }

    fn handler_with(&self, kind: &str, call: Arc<dyn ModelCall>) -> Arc<dyn OutboxHandler> {
        let minion = Arc::new(Minion::new(
            call,
            self.pool.clone(),
            Metrics::new(&self.probe.meter()),
        ));
        handlers(minion, self.pool.clone())
            .into_iter()
            .find(|handler| handler.kind() == kind)
            .unwrap()
    }

    async fn title_of(&self, task: Uuid) -> (String, String) {
        sqlx::query_as("SELECT title, title_source FROM tasks WHERE id = $1")
            .bind(task)
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }
}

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

fn title_job(task: Uuid) -> Value {
    json!({ "task_id": task })
}

#[tokio::test]
async fn a_title_job_writes_the_generated_title_of_a_placeholder_task() {
    let setup = setup(FakeModelCall::new([reply("Stop duplicate backups")]), true).await;
    let task = task(
        &setup.pool,
        &setup.seed,
        1,
        "placeholder",
        "Stop the nightly dupes",
    )
    .await;

    let result = setup
        .handler(TASK_TITLE_KIND)
        .handle(&title_job(task))
        .await;

    assert!(result.is_ok());
    assert_eq!(
        setup.title_of(task).await,
        ("Stop duplicate backups".into(), "generated".into())
    );
}

#[tokio::test]
async fn a_title_of_the_agent_is_replaced_by_the_generated_one() {
    let setup = setup(FakeModelCall::new([reply("Generated title")]), true).await;
    let task = task(&setup.pool, &setup.seed, 1, "agent", "Description").await;

    setup
        .handler(TASK_TITLE_KIND)
        .handle(&title_job(task))
        .await
        .unwrap();

    assert_eq!(
        setup.title_of(task).await,
        ("Generated title".into(), "generated".into())
    );
}

/// Renames the task as a board member while the model call runs.
struct RenameDuringCall {
    pool: PgPool,
    task: Uuid,
}

#[async_trait]
impl ModelCall for RenameDuringCall {
    async fn complete(&self, _call: CompleteCall) -> Result<CompleteReply, ModelCallError> {
        sqlx::query("UPDATE tasks SET title = 'Mine', title_source = 'user' WHERE id = $1")
            .bind(self.task)
            .execute(&self.pool)
            .await
            .unwrap();
        reply("Generated title")
    }
}

#[tokio::test]
async fn a_title_renamed_by_a_board_member_while_the_job_runs_stays() {
    let setup = setup(FakeModelCall::new([]), true).await;
    let task = task(&setup.pool, &setup.seed, 1, "placeholder", "Description").await;
    let call = Arc::new(RenameDuringCall {
        pool: setup.pool.clone(),
        task,
    });

    let result = setup
        .handler_with(TASK_TITLE_KIND, call)
        .handle(&title_job(task))
        .await;

    assert!(result.is_ok());
    assert_eq!(setup.title_of(task).await, ("Mine".into(), "user".into()));
}

#[tokio::test]
async fn a_title_job_has_nothing_to_do_for_a_settled_title_an_empty_description_or_a_deleted_task()
{
    let setup = setup(FakeModelCall::new([]), true).await;
    let generated = task(&setup.pool, &setup.seed, 1, "generated", "d").await;
    let user = task(&setup.pool, &setup.seed, 2, "user", "d").await;
    let empty = task(&setup.pool, &setup.seed, 3, "placeholder", "  ").await;
    let handler = setup.handler(TASK_TITLE_KIND);

    for task in [generated, user, empty, Uuid::now_v7()] {
        assert!(handler.handle(&title_job(task)).await.is_ok());
    }

    assert!(setup.call.calls().is_empty());
}

#[tokio::test]
async fn a_second_run_of_a_finished_title_job_changes_nothing_and_calls_nothing() {
    let setup = setup(FakeModelCall::new([reply("First"), reply("Second")]), true).await;
    let task = task(&setup.pool, &setup.seed, 1, "placeholder", "d").await;
    let handler = setup.handler(TASK_TITLE_KIND);

    handler.handle(&title_job(task)).await.unwrap();
    handler.handle(&title_job(task)).await.unwrap();

    assert_eq!(setup.title_of(task).await.0, "First");
    assert_eq!(setup.call.calls().len(), 1);
}

#[tokio::test]
async fn a_job_ends_without_a_call_when_the_minion_was_turned_off_since() {
    let setup = setup(FakeModelCall::new([]), false).await;
    let task = task(&setup.pool, &setup.seed, 1, "placeholder", "d").await;

    let result = setup
        .handler(TASK_TITLE_KIND)
        .handle(&title_job(task))
        .await;

    assert!(result.is_ok());
    assert!(setup.call.calls().is_empty());
    let attrs = [("job", "task-title"), ("outcome", "skipped")];
    assert_eq!(setup.probe.total("df.minion.jobs", &attrs), 1.0);
}

#[tokio::test]
async fn a_retryable_call_retries_a_permanent_one_and_an_unusable_answer_give_up() {
    for (answer, retry) in [
        (Err(ModelCallError::Retryable("no pod".into())), true),
        (Err(ModelCallError::Permanent("rejected".into())), false),
        (reply("   "), false),
    ] {
        let setup = setup(FakeModelCall::new([answer]), true).await;
        let task = task(&setup.pool, &setup.seed, 1, "placeholder", "d").await;

        let error = setup
            .handler(TASK_TITLE_KIND)
            .handle(&title_job(task))
            .await
            .unwrap_err();

        assert_eq!(matches!(error, JobError::Retry(_)), retry, "{error}");
        assert_eq!(setup.title_of(task).await.1, "placeholder");
    }
}

#[tokio::test]
async fn title_jobs_retry_every_30_seconds_up_to_10_minutes_and_expire_after_an_hour_and_description_jobs_after_a_day()
 {
    let setup = setup(FakeModelCall::new([]), true).await;

    let title = setup.handler(TASK_TITLE_KIND).retry_policy();
    let description = setup.handler(PERSONA_DESCRIPTION_KIND).retry_policy();

    for policy in [title, description] {
        assert_eq!(policy.base, Duration::from_secs(30));
        assert_eq!(policy.cap, Duration::from_secs(600));
        assert_eq!(policy.lease, Duration::from_secs(120));
    }
    assert_eq!(title.give_up_after, Duration::from_secs(3600));
    assert_eq!(description.give_up_after, Duration::from_hours(24));
}

fn persona_job(persona: Uuid) -> Value {
    json!({ "persona_id": persona })
}

async fn description_of(setup: &Setup) -> String {
    sqlx::query_scalar("SELECT description FROM personas WHERE id = $1")
        .bind(setup.seed.persona)
        .fetch_one(&setup.pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_description_job_fills_an_empty_description_from_the_system_prompt() {
    let setup = setup(FakeModelCall::new([reply("Reviews kernel patches.")]), true).await;

    setup
        .handler(PERSONA_DESCRIPTION_KIND)
        .handle(&persona_job(setup.seed.persona))
        .await
        .unwrap();

    assert_eq!(description_of(&setup).await, "Reviews kernel patches.");
    let calls = setup.call.calls();
    assert_eq!(calls[0].caller.job, JobKind::PersonaDescription);
    assert_eq!(calls[0].caller.about.persona_id, Some(setup.seed.persona));
    assert!(calls[0].input.contains("Review patches."));
}

#[tokio::test]
async fn a_description_job_has_nothing_to_do_for_a_description_an_empty_prompt_or_a_deleted_persona()
 {
    let setup = setup(FakeModelCall::new([]), true).await;
    let handler = setup.handler(PERSONA_DESCRIPTION_KIND);
    sqlx::query("UPDATE personas SET description = 'Mine'")
        .execute(&setup.pool)
        .await
        .unwrap();
    assert!(
        handler
            .handle(&persona_job(setup.seed.persona))
            .await
            .is_ok()
    );
    sqlx::query("UPDATE personas SET description = '', system_prompt = ''")
        .execute(&setup.pool)
        .await
        .unwrap();
    assert!(
        handler
            .handle(&persona_job(setup.seed.persona))
            .await
            .is_ok()
    );
    assert!(handler.handle(&persona_job(Uuid::now_v7())).await.is_ok());

    assert!(setup.call.calls().is_empty());
    assert_eq!(description_of(&setup).await, "");
}

/// Changes the system prompt of the persona while the model call runs.
struct ChangePromptDuringCall {
    pool: PgPool,
}

#[async_trait]
impl ModelCall for ChangePromptDuringCall {
    async fn complete(&self, _call: CompleteCall) -> Result<CompleteReply, ModelCallError> {
        sqlx::query("UPDATE personas SET system_prompt = 'A new prompt.'")
            .execute(&self.pool)
            .await
            .unwrap();
        reply("Description of the old prompt")
    }
}

#[tokio::test]
async fn a_description_of_a_prompt_that_changed_while_the_job_runs_is_dropped() {
    let setup = setup(FakeModelCall::new([]), true).await;
    let call = Arc::new(ChangePromptDuringCall {
        pool: setup.pool.clone(),
    });

    let result = setup
        .handler_with(PERSONA_DESCRIPTION_KIND, call)
        .handle(&persona_job(setup.seed.persona))
        .await;

    assert!(result.is_ok());
    assert_eq!(description_of(&setup).await, "");
}

#[tokio::test]
async fn a_payload_without_an_id_is_given_up() {
    let setup = setup(FakeModelCall::new([]), true).await;

    let error = setup
        .handler(TASK_TITLE_KIND)
        .handle(&json!({}))
        .await
        .unwrap_err();

    assert!(matches!(error, JobError::GiveUp(_)));
}
