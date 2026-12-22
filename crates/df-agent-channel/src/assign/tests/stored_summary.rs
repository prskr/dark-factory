//! `Assign` with a stored minion summary (`run-orchestration`, "Assign with a stored minion
//! summary"; design D7).

use std::sync::Arc;

use df_core::RunId;
use df_db::task_summaries;
use df_db::transcript::testing::store_event;
use df_proto::transcript::v1 as wire;
use df_telemetry::testing::Probe;

use super::continuation_summary::{minion_on, set_strategy};
use super::*;

const STORED: &str =
    "## Requests and intent\nfix the login\n\n## User messages\nnone\n\n## Next step\nship it";
const HEADING: &str = "## Summary of earlier runs (factory minion)";

/// A task of a `minion` project with the minion on.
async fn minion_env() -> Env {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    set_strategy(&pool, "minion").await;
    minion_on(&pool).await;
    env
}

/// An agent message of its own item in `turn`; returns the item id.
async fn say(env: &Env, run: RunId, seq: u64, turn: &str, text: &str) -> i64 {
    let event = wire::Event {
        schema_version: 1,
        occurred_at: None,
        turn_id: turn.into(),
        kind: Some(wire::event::Kind::AgentMessageChunk(
            wire::AgentMessageChunk {
                message_id: format!("{turn}-{seq}"),
                content: Some(wire::ContentBlock::text(text)),
            },
        )),
    };
    store_event(&env.ctx.pool, env.task.id, run, seq, event)
        .await
        .unwrap()
        .expect("a new item")
}

/// A run that ran, said `messages` as `(turn, text)` and ended; returns the id of its last item.
async fn finished_run(env: &Env, number: i64, messages: &[(&str, &str)]) -> i64 {
    let run = env.insert_run(env.task.id, number, "running").await;
    let mut last = 0;
    for (seq, (turn, text)) in (1..).zip(messages) {
        last = say(env, run, seq, turn, text).await;
    }
    sqlx::query("UPDATE runs SET state = 'succeeded', harness_session_id = 'S' WHERE id = $1")
        .bind(run.as_uuid())
        .execute(&env.ctx.pool)
        .await
        .unwrap();
    last
}

async fn store_summary(env: &Env, covers_through: i64, text: &str) {
    let mut tx = env.ctx.pool.begin().await.unwrap();
    task_summaries::upsert(&mut tx, env.task.id, covers_through, text)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

/// `Assign.continuation.summary` of run `number`, which starts now.
async fn summary_of_run(env: &Env, number: i64) -> String {
    let run = env.insert_run(env.task.id, number, "connecting").await;
    let run = get_run(&env.ctx.pool, run).await.unwrap().unwrap();
    let rc = load_run_context(&env.ctx.pool, run).await.unwrap();
    build_assign(&env.ctx, &rc)
        .await
        .unwrap()
        .continuation
        .expect("continuation")
        .summary
}

// Scenario "Stored summary used".
#[tokio::test]
async fn the_stored_summary_comes_first_with_demoted_headings_and_the_last_two_turns_after_it() {
    let env = minion_env().await;
    finished_run(&env, 1, &[("t1", "OLD-ONE"), ("t2", "OLD-TWO")]).await;
    let covered = finished_run(&env, 2, &[("t1", "NEW-ONE"), ("t2", "NEW-TWO")]).await;
    store_summary(&env, covered, STORED).await;

    let summary = summary_of_run(&env, 3).await;

    let stored_at = summary.find(HEADING).expect(&summary);
    let recent_at = summary.find("## Recent activity").expect(&summary);
    assert!(stored_at < recent_at);
    assert!(
        summary.contains("### Requests and intent\nfix the login"),
        "{summary}"
    );
    assert!(summary.contains("### Next step\nship it"), "{summary}");
    assert!(!summary.contains("\n## Requests and intent"), "{summary}");
    assert!(summary.contains("Agent: NEW-ONE") && summary.contains("Agent: NEW-TWO"));
    assert!(
        !summary.contains("OLD-ONE") && !summary.contains("OLD-TWO"),
        "{summary}"
    );
}

// Scenario "Entries dropped", in the form with a stored summary.
#[tokio::test]
async fn the_dropped_entries_line_follows_the_header_before_the_stored_summary() {
    let env = minion_env().await;
    let covered = finished_run(&env, 1, &[("t1", "COVERED")]).await;
    let filler = "w".repeat(1_500);
    let messages: Vec<(String, String)> = (0..60)
        .map(|n| (format!("t{n}"), format!("M{n:02} {filler}")))
        .collect();
    let refs: Vec<(&str, &str)> = messages
        .iter()
        .map(|(t, m)| (t.as_str(), m.as_str()))
        .collect();
    finished_run(&env, 2, &refs).await;
    store_summary(&env, covered, STORED).await;

    let summary = summary_of_run(&env, 3).await;

    let header_end = summary.find("Validate the OIDC state.").expect(&summary)
        + "Validate the OIDC state.".len();
    let after_header = summary.get(header_end..).unwrap_or_default();
    assert!(
        after_header.starts_with("\n\n[") && after_header.contains(" older entries left out."),
        "the line follows the header: {after_header:.200}"
    );
    let line_end = after_header.find("]\n\n").expect(after_header);
    assert!(
        after_header
            .get(line_end + 3..)
            .is_some_and(|rest| rest.starts_with(HEADING)),
        "the stored summary follows the line"
    );
    assert!(summary.len() <= 64 * 1024);
}

// Scenario "Items after the stored summary".
#[tokio::test]
async fn items_after_the_stored_summary_are_listed_as_recent_activity_even_outside_the_window() {
    let env = minion_env().await;
    let covered = finished_run(&env, 1, &[("t1", "COVERED")]).await;
    finished_run(
        &env,
        2,
        &[
            ("t1", "AFTER-ONE"),
            ("t2", "AFTER-TWO"),
            ("t3", "AFTER-THREE"),
        ],
    )
    .await;
    store_summary(&env, covered, STORED).await;

    let summary = summary_of_run(&env, 3).await;

    for text in ["AFTER-ONE", "AFTER-TWO", "AFTER-THREE"] {
        assert!(
            summary.contains(&format!("Agent: {text}")),
            "{text}: {summary}"
        );
    }
    assert!(!summary.contains("COVERED"), "{summary}");
}

// Scenario "Long stored summary keeps the next step".
#[tokio::test]
async fn a_stored_summary_over_32_kib_keeps_its_first_8_kib_and_last_24_kib_with_a_marker() {
    let env = minion_env().await;
    let covered = finished_run(&env, 1, &[("t1", "ONE")]).await;
    let long = format!(
        "## Requests and intent\n{}\n## Next step\n{}",
        "q".repeat(20_000),
        "z".repeat(20_000)
    );
    store_summary(&env, covered, &long).await;

    let summary = summary_of_run(&env, 2).await;

    assert!(summary.contains("### Next step\nzzzz"), "the tail stays");
    assert_eq!(summary.matches('z').count(), 20_000);
    // 8 KiB of the head and the 4.5 KiB of filler that the last 24 KiB reach back to.
    let kept = summary.matches('q').count();
    assert!((12_000..=13_000).contains(&kept), "{kept} q");
    assert!(
        summary.contains("### Requests and intent\nqqqq"),
        "the head stays"
    );
    assert!(summary.contains(" bytes cut …]"), "the marker");
}

// Scenario "No stored summary yet".
#[tokio::test]
async fn without_a_stored_summary_the_summary_is_the_mechanical_one() {
    let env = minion_env().await;
    finished_run(&env, 1, &[("t1", "WHAT-HAPPENED")]).await;

    let summary = summary_of_run(&env, 2).await;

    assert!(summary.contains("Agent: WHAT-HAPPENED"), "{summary}");
    assert!(!summary.contains(HEADING) && !summary.contains("## Recent activity"));
}

// Scenario "Assign does not wait for a model".
#[tokio::test]
async fn assign_with_the_minion_strategy_does_not_wait_for_a_pending_summary_job() {
    let env = minion_env().await;
    finished_run(&env, 1, &[("t1", "WHAT-HAPPENED")]).await;
    let mut tx = env.ctx.pool.begin().await.unwrap();
    df_db::minion::enqueue_continuation_summary_unless_waiting(&mut tx, env.task.id)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let summary = tokio::time::timeout(std::time::Duration::from_secs(5), summary_of_run(&env, 2))
        .await
        .expect("Assign is built without a model");

    assert!(summary.contains("Agent: WHAT-HAPPENED"), "{summary}");
    let waiting: i64 =
        sqlx::query_scalar("SELECT count(*) FROM outbox WHERE done_at IS NULL AND kind = $1")
            .bind(df_db::minion::CONTINUATION_SUMMARY_KIND)
            .fetch_one(&env.ctx.pool)
            .await
            .unwrap();
    assert_eq!(waiting, 1, "the job is still waiting");
}

/// An environment whose continuation metrics a test can read.
fn with_probe(mut env: Env) -> (Env, Probe) {
    let probe = Probe::new();
    env.ctx.metrics = Arc::new(crate::Metrics::new(&probe.meter()));
    (env, probe)
}

#[tokio::test]
async fn a_stored_summary_is_counted_with_its_source_and_size() {
    let (env, probe) = with_probe(minion_env().await);
    let covered = finished_run(&env, 1, &[("t1", "ONE")]).await;
    store_summary(&env, covered, STORED).await;

    summary_of_run(&env, 2).await;

    let stored = [("strategy", "minion"), ("source", "stored")];
    assert_eq!(probe.total("df.continuation.summaries", &stored), 1.0);
    assert_eq!(
        probe.total("df.continuation.summaries", &[("source", "mechanical")]),
        0.0
    );
    assert_eq!(
        probe.total("df.continuation.summary_bytes", &[("strategy", "minion")]),
        1.0
    );
    assert_eq!(
        probe.total("df.continuation.dropped_entries", &[("strategy", "minion")]),
        1.0
    );
}

#[tokio::test]
async fn a_mechanical_summary_is_counted_with_the_strategy_that_was_used() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let (env, probe) = with_probe(Env::new(pool).await);
    finished_run(&env, 1, &[("t1", "ONE")]).await;

    summary_of_run(&env, 2).await;

    let attrs = [("strategy", "mechanical"), ("source", "mechanical")];
    assert_eq!(probe.total("df.continuation.summaries", &attrs), 1.0);
    assert_eq!(
        probe.total(
            "df.continuation.summary_bytes",
            &[("strategy", "mechanical")]
        ),
        1.0
    );
}

#[tokio::test]
async fn a_minion_project_without_a_stored_summary_counts_a_mechanical_source() {
    let (env, probe) = with_probe(minion_env().await);
    finished_run(&env, 1, &[("t1", "ONE")]).await;

    summary_of_run(&env, 2).await;

    let attrs = [("strategy", "minion"), ("source", "mechanical")];
    assert_eq!(probe.total("df.continuation.summaries", &attrs), 1.0);
}
