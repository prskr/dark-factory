//! Tests of the `minion.continuation_summary` handler (`better-continuation-summary` design D6).

use std::sync::Arc;

use df_core::{RunId, TaskId};
use df_db::outbox::JobError;
use df_db::transcript::testing::store_event;
use df_minion::{CompleteReply, FakeModelCall, Metrics, ModelCallError};
use df_proto::transcript::v1 as wire;
use serde_json::json;
use wire::event::Kind;

use super::*;
use crate::testing::Env;

const SUMMARY: &str =
    "## Requests and intent\nfix\n\n## User messages\nnone\n\n## Next step\ngo on";

struct Setup {
    env: Env,
    call: Arc<FakeModelCall>,
    handler: Arc<dyn OutboxHandler>,
    run: RunId,
}

fn answers(count: usize) -> Vec<Result<CompleteReply, ModelCallError>> {
    (0..count)
        .map(|n| {
            Ok(CompleteReply {
                text: SUMMARY.replace("fix", &format!("answer {n}")),
                truncated: false,
            })
        })
        .collect()
}

/// A project with the strategy `minion`, the minion on, and a first run that is still active.
async fn setup(call: FakeModelCall) -> Setup {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    sqlx::query("UPDATE projects SET continuation_summary = 'minion'")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE minion_settings SET provider_id = (SELECT id FROM model_providers LIMIT 1), \
         model_id = 'claude-sonnet-5-5'",
    )
    .execute(&pool)
    .await
    .unwrap();
    let call = Arc::new(call);
    let meter = opentelemetry::global::meter("test");
    let minion = Arc::new(Minion::new(
        call.clone(),
        pool.clone(),
        Metrics::new(&meter),
    ));
    let run = env.insert_run(env.task.id, 1, "running").await;
    Setup {
        handler: handler(minion, pool),
        env,
        call,
        run,
    }
}

impl Setup {
    fn task(&self) -> TaskId {
        self.env.task.id
    }

    fn pool(&self) -> &PgPool {
        &self.env.ctx.orch.pool
    }

    /// Stores a summary, as the job does, in its own transaction.
    async fn upsert_summary(&self, covers_through: i64, text: &str) {
        let mut tx = self.pool().begin().await.unwrap();
        task_summaries::upsert(&mut tx, self.task(), covers_through, text)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }

    /// An agent message of its own turn; its id is the item id.
    async fn say(&self, run: RunId, seq: u64, turn: &str, text: &str) -> i64 {
        self.store(run, seq, turn, text_message(text)).await
    }

    async fn store(&self, run: RunId, seq: u64, turn: &str, kind: Kind) -> i64 {
        let event = wire::Event {
            schema_version: 1,
            occurred_at: None,
            turn_id: turn.into(),
            kind: Some(kind),
        };
        store_event(self.pool(), self.task(), run, seq, event)
            .await
            .unwrap()
            .expect("a new item")
    }

    async fn end(&self, run: RunId) {
        sqlx::query("UPDATE runs SET state = 'succeeded' WHERE id = $1")
            .bind(run.as_uuid())
            .execute(self.pool())
            .await
            .unwrap();
    }

    async fn next_run(&self, number: i64) -> RunId {
        self.env.insert_run(self.task(), number, "running").await
    }

    async fn run_job(&self) -> Result<(), JobError> {
        self.handler
            .handle(&json!({ "task_id": self.task() }))
            .await
    }

    async fn stored(&self) -> Option<task_summaries::TaskSummary> {
        task_summaries::get(self.pool(), self.task()).await.unwrap()
    }

    async fn waiting_jobs(&self) -> i64 {
        sqlx::query_scalar(
            "SELECT count(*) FROM outbox WHERE kind = $1 AND done_at IS NULL AND gave_up_at IS NULL",
        )
        .bind(CONTINUATION_SUMMARY_KIND)
        .fetch_one(self.pool())
        .await
        .unwrap()
    }

    /// The data of every call so far.
    fn inputs(&self) -> Vec<String> {
        self.call.calls().into_iter().map(|c| c.input).collect()
    }
}

fn text_message(text: &str) -> Kind {
    Kind::AgentMessageChunk(wire::AgentMessageChunk {
        message_id: text.chars().take(24).collect(),
        content: Some(wire::ContentBlock::text(text)),
    })
}

/// A message of about `kib` KiB that starts with `marker`.
fn big(marker: &str, kib: usize) -> String {
    format!("{marker} {}", "x".repeat(kib * 1024))
}

// Scenario "Summary updated at run end".
#[tokio::test]
async fn the_job_after_a_run_end_stores_the_summary_up_to_the_last_item_of_the_run() {
    let s = setup(FakeModelCall::new(answers(1))).await;
    s.say(s.run, 1, "t1", "first message").await;
    let last = s.say(s.run, 2, "t1", "second message").await;
    s.end(s.run).await;

    s.run_job().await.unwrap();

    let stored = s.stored().await.expect("a stored summary");
    assert_eq!(stored.covers_through, last);
    assert!(stored.text.contains("answer 0"), "{}", stored.text);
    let inputs = s.inputs();
    assert_eq!(inputs.len(), 1);
    assert!(inputs[0].contains("first message") && inputs[0].contains("second message"));
    assert_eq!(s.waiting_jobs().await, 0);
}

// Scenario "Next run end catches up".
#[tokio::test]
async fn the_next_job_sends_the_stored_summary_and_the_items_of_all_runs_after_it() {
    let s = setup(FakeModelCall::new(answers(1))).await;
    let covered = s.say(s.run, 1, "t1", "message of run one").await;
    s.end(s.run).await;
    s.upsert_summary(covered, SUMMARY).await;
    let second = s.next_run(2).await;
    s.say(second, 1, "t1", "message of run two").await;
    s.end(second).await;
    let third = s.next_run(3).await;
    let last = s.say(third, 1, "t1", "message of run three").await;
    s.end(third).await;

    s.run_job().await.unwrap();

    let call = &s.call.calls()[0];
    assert!(call.input.contains("Previous summary:"), "{}", call.input);
    assert!(call.input.contains("message of run two"));
    assert!(call.input.contains("message of run three"));
    assert!(!call.input.contains("message of run one"));
    assert_eq!(s.stored().await.unwrap().covers_through, last);
}

// Scenario "Active run not covered".
#[tokio::test]
async fn items_of_an_active_run_are_not_sent_and_not_covered() {
    let s = setup(FakeModelCall::new(answers(1))).await;
    let last_of_first = s.say(s.run, 1, "t1", "message of run one").await;
    s.end(s.run).await;
    let second = s.next_run(2).await;
    s.say(second, 1, "t1", "message of the active run").await;

    s.run_job().await.unwrap();

    assert!(!s.inputs()[0].contains("message of the active run"));
    assert_eq!(s.stored().await.unwrap().covers_through, last_of_first);
}

// Scenario "Backlog larger than the input".
#[tokio::test]
async fn a_backlog_larger_than_the_input_is_summarized_in_follow_up_jobs_without_skipping_an_item()
{
    let s = setup(FakeModelCall::new(answers(8))).await;
    let mut ids = Vec::new();
    for turn in 0..7 {
        let id = s
            .say(
                s.run,
                turn + 1,
                &format!("t{turn}"),
                &big(&format!("<m{turn}>"), 90),
            )
            .await;
        ids.push(id);
    }
    s.end(s.run).await;

    s.run_job().await.unwrap();
    // The first job stores the id below the lowest item it did not send and enqueues the next.
    let first = s.stored().await.unwrap().covers_through;
    assert_eq!(first, ids[2] - 1, "the third message did not fit");
    assert_eq!(s.waiting_jobs().await, 1);
    let mut jobs = 1;
    while s.waiting_jobs().await > 0 {
        sqlx::query("UPDATE outbox SET done_at = now() WHERE done_at IS NULL")
            .execute(s.pool())
            .await
            .unwrap();
        s.run_job().await.unwrap();
        jobs += 1;
    }

    assert!(jobs >= 3, "{jobs} jobs");
    assert_eq!(
        s.stored().await.unwrap().covers_through,
        *ids.last().unwrap()
    );
    let inputs = s.inputs();
    for turn in 0..7 {
        let sent = inputs
            .iter()
            .filter(|input| input.contains(&format!("<m{turn}>")))
            .count();
        assert_eq!(sent, 1, "turn {turn} is sent by exactly one job");
    }
}

// Scenario "Whole turns at the input limit".
#[tokio::test]
async fn the_job_sends_whole_turns_and_stores_the_id_below_the_first_turn_left_out() {
    let s = setup(FakeModelCall::new(answers(2))).await;
    let a1 = s.say(s.run, 1, "ta", &big("<a1>", 60)).await;
    let a2 = s.say(s.run, 2, "ta", &big("<a2>", 60)).await;
    let b1 = s.say(s.run, 3, "tb", &big("<b1>", 90)).await;
    let b2 = s.say(s.run, 4, "tb", &big("<b2>", 90)).await;
    s.end(s.run).await;
    assert!(a1 < a2 && a2 < b1 && b1 < b2);

    s.run_job().await.unwrap();

    let first = &s.inputs()[0];
    assert!(first.contains("<a1>") && first.contains("<a2>"));
    assert!(
        !first.contains("<b1>") && !first.contains("<b2>"),
        "no cut inside turn B"
    );
    assert_eq!(s.stored().await.unwrap().covers_through, b1 - 1);
    sqlx::query("UPDATE outbox SET done_at = now() WHERE done_at IS NULL")
        .execute(s.pool())
        .await
        .unwrap();
    s.run_job().await.unwrap();
    let second = &s.inputs()[1];
    assert!(second.contains("<b1>") && second.contains("<b2>"));
    assert!(!second.contains("<a1>"));
    assert_eq!(s.stored().await.unwrap().covers_through, b2);
}

// Scenario "Tool status after the cut".
#[tokio::test]
async fn a_tool_call_is_sent_with_its_final_status_in_the_job_of_its_turn() {
    let s = setup(FakeModelCall::new(answers(2))).await;
    s.say(s.run, 1, "t1", &big("<m1>", 150)).await;
    s.say(s.run, 2, "t2", &big("<m2>", 150)).await;
    let failed = Kind::ToolCall(wire::ToolCall {
        tool_call_id: "c1".into(),
        title: "cargo test".into(),
        status: wire::ToolCallStatus::Failed.into(),
        ..Default::default()
    });
    s.store(s.run, 3, "t2", failed).await;
    s.end(s.run).await;

    s.run_job().await.unwrap();
    sqlx::query("UPDATE outbox SET done_at = now() WHERE done_at IS NULL")
        .execute(s.pool())
        .await
        .unwrap();
    s.run_job().await.unwrap();

    let inputs = s.inputs();
    assert!(inputs[0].contains("<m1>") && !inputs[0].contains("<m2>"));
    assert!(inputs[1].contains("<m2>") && !inputs[1].contains("<m1>"));
    assert!(
        inputs[1].contains("Tool: cargo test (failed)"),
        "{}",
        inputs[1]
    );
}

#[tokio::test]
async fn a_first_turn_larger_than_the_input_is_cut_inside_and_the_cursor_stays_below_the_first_entry_left_out()
 {
    let s = setup(FakeModelCall::new(answers(2))).await;
    s.say(s.run, 1, "t1", &big("<one>", 100)).await;
    s.say(s.run, 2, "t1", &big("<two>", 100)).await;
    let third = s.say(s.run, 3, "t1", &big("<three>", 100)).await;
    s.end(s.run).await;

    s.run_job().await.unwrap();

    let first = &s.inputs()[0];
    assert!(first.contains("<one>") && first.contains("<two>") && !first.contains("<three>"));
    assert_eq!(s.stored().await.unwrap().covers_through, third - 1);
    assert_eq!(s.waiting_jobs().await, 1);
}

#[tokio::test]
async fn an_entry_larger_than_the_input_is_shortened_and_the_cursor_moves_on() {
    let s = setup(FakeModelCall::new(answers(1))).await;
    let only = s.say(s.run, 1, "t1", &big("<huge>", 300)).await;
    s.end(s.run).await;

    s.run_job().await.unwrap();

    let input = &s.inputs()[0];
    assert!(input.contains("<huge>"));
    assert!(input.len() <= 256 * 1024 + 1024, "{} bytes", input.len());
    assert_eq!(s.stored().await.unwrap().covers_through, only);
    assert_eq!(s.waiting_jobs().await, 0);
}

#[tokio::test]
async fn a_job_for_a_deleted_task_ends_without_a_call() {
    let s = setup(FakeModelCall::new(answers(1))).await;
    s.say(s.run, 1, "t1", "message").await;
    s.end(s.run).await;
    let result = s.handler.handle(&json!({ "task_id": TaskId::new() })).await;

    assert!(result.is_ok());
    assert!(s.call.calls().is_empty());
}

#[tokio::test]
async fn a_job_in_a_mechanical_project_ends_without_a_call() {
    let s = setup(FakeModelCall::new(answers(1))).await;
    s.say(s.run, 1, "t1", "message").await;
    s.end(s.run).await;
    sqlx::query("UPDATE projects SET continuation_summary = 'mechanical'")
        .execute(s.pool())
        .await
        .unwrap();

    s.run_job().await.unwrap();

    assert!(s.call.calls().is_empty());
    assert!(s.stored().await.is_none());
}

#[tokio::test]
async fn a_job_without_new_items_ends_without_a_call() {
    let s = setup(FakeModelCall::new(answers(1))).await;
    let last = s.say(s.run, 1, "t1", "message").await;
    s.end(s.run).await;
    s.upsert_summary(last, SUMMARY).await;

    s.run_job().await.unwrap();

    assert!(s.call.calls().is_empty());
}

#[tokio::test]
async fn a_job_with_the_minion_off_ends_without_a_call() {
    let s = setup(FakeModelCall::new(answers(1))).await;
    s.say(s.run, 1, "t1", "message").await;
    s.end(s.run).await;
    sqlx::query("UPDATE minion_settings SET provider_id = NULL, model_id = NULL")
        .execute(s.pool())
        .await
        .unwrap();

    s.run_job().await.unwrap();

    assert!(s.call.calls().is_empty());
}

// Scenario "Provider down for longer".
#[tokio::test]
async fn a_provider_that_is_down_makes_the_job_retry_and_leaves_the_stored_summary_alone() {
    let down = Err(ModelCallError::Retryable("503".into()));
    let s = setup(FakeModelCall::new([down])).await;
    let covered = s.say(s.run, 1, "t1", "message of run one").await;
    s.end(s.run).await;
    s.upsert_summary(covered - 1, SUMMARY).await;

    let result = s.run_job().await;

    assert!(matches!(result, Err(JobError::Retry(_))), "{result:?}");
    assert_eq!(s.stored().await.unwrap().covers_through, covered - 1);
    let policy = s.handler.retry_policy();
    assert_eq!(policy.give_up_after, Duration::from_hours(1));
    assert_eq!(policy.lease, Duration::from_secs(330));
}

#[test]
fn an_entry_that_gets_no_room_at_all_moves_no_cursor() {
    let entry = |id| Folded {
        id,
        turn: 0,
        text: "x".repeat(10),
    };

    assert!(pack(vec![entry(5), entry(6)], 0, 9).is_none());
    assert!(pack(vec![entry(5)], 1, 9).is_none());
    let one_byte_more = pack(vec![entry(5), entry(6)], 2, 9).unwrap();
    assert_eq!(one_byte_more.entries, ["x"]);
    assert_eq!(one_byte_more.covers_through, 5);
}

#[tokio::test]
async fn a_task_description_over_the_input_cap_still_sends_entries_and_keeps_the_previous_summary()
{
    let s = setup(FakeModelCall::new(answers(1))).await;
    sqlx::query("UPDATE tasks SET description = $1")
        .bind("d".repeat(400 * 1024))
        .execute(s.pool())
        .await
        .unwrap();
    let covered = s.say(s.run, 1, "t1", "message of run one").await;
    s.end(s.run).await;
    s.upsert_summary(covered, &"p".repeat(64 * 1024)).await;
    let second = s.next_run(2).await;
    let last = s.say(second, 1, "t1", "message of run two").await;
    s.end(second).await;

    s.run_job().await.unwrap();

    let input = &s.inputs()[0];
    assert!(
        input.contains(&"p".repeat(64 * 1024)),
        "the previous summary is whole"
    );
    assert!(input.contains("message of run two"));
    assert_eq!(s.stored().await.unwrap().covers_through, last);
}
