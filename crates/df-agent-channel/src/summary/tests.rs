//! Tests of the continuation summary.

use super::*;
use crate::assign::build_assign;
use crate::testing::Env;
use df_core::RunId;
use df_db::runs::get_run;
use df_db::transcript::testing::store_event;
use df_orchestrator::run_context::load_run_context;
use df_proto::transcript::v1 as wire;
use df_proto::transcript::v1::ToolCallStatus;
use sqlx::PgPool;
use wire::event::Kind;

fn item(kind: ItemKind) -> SummaryItem {
    SummaryItem {
        kind,
        interrupted: false,
        text: String::new(),
        title: None,
        status: None,
    }
}

fn user(text: &str) -> SummaryItem {
    SummaryItem {
        text: text.into(),
        ..item(ItemKind::UserMessage)
    }
}

fn agent(text: &str) -> SummaryItem {
    SummaryItem {
        text: text.into(),
        ..item(ItemKind::AgentMessage)
    }
}

fn status(name: &str) -> Option<ToolCallStatus> {
    ToolCallStatus::from_str_name(name)
}

fn tool(title: &str, name: &str) -> SummaryItem {
    SummaryItem {
        title: Some(title.to_string()).filter(|t| !t.is_empty()),
        status: status(name),
        ..item(ItemKind::ToolCall)
    }
}

fn completed(title: &str) -> SummaryItem {
    tool(title, "TOOL_CALL_STATUS_COMPLETED")
}

fn interrupted(item: SummaryItem) -> SummaryItem {
    SummaryItem {
        interrupted: true,
        ..item
    }
}

const CAP: usize = 64 * 1024;

fn cost(entries: &[String]) -> usize {
    entries.iter().map(|e| e.len() + SEPARATOR.len()).sum()
}

#[test]
fn each_item_is_one_entry() {
    let items = [user("please fix"), agent("on it"), agent("done")];

    assert_eq!(
        fold_summary(&items, CAP),
        ["User: please fix", "Agent: on it", "Agent: done"]
    );
}

#[test]
fn a_tool_call_is_one_line_with_its_title_and_status() {
    let items = [tool("cargo test", "TOOL_CALL_STATUS_FAILED")];

    assert_eq!(fold_summary(&items, CAP), ["Tool: cargo test (failed)"]);
}

#[test]
fn a_tool_call_without_a_title_is_named_tool_call() {
    let items = [tool("", "TOOL_CALL_STATUS_FAILED")];

    assert_eq!(fold_summary(&items, CAP), ["Tool: tool call (failed)"]);
}

#[test]
fn consecutive_completed_calls_collapse_into_one_counted_line() {
    let items: Vec<_> = (0..37).map(|_| completed("ls")).collect();

    assert_eq!(fold_summary(&items, CAP), ["Tool: 37 calls completed"]);
}

#[test]
fn a_single_completed_call_keeps_its_own_line() {
    assert_eq!(
        fold_summary(&[completed("ls")], CAP),
        ["Tool: ls (completed)"]
    );
}

#[test]
fn a_failed_call_breaks_a_streak_and_stays_individual() {
    let items = [
        completed("a"),
        completed("b"),
        tool("cargo test", "TOOL_CALL_STATUS_FAILED"),
        completed("c"),
        completed("d"),
        completed("e"),
    ];

    assert_eq!(
        fold_summary(&items, CAP),
        [
            "Tool: 2 calls completed",
            "Tool: cargo test (failed)",
            "Tool: 3 calls completed"
        ]
    );
}

#[test]
fn pending_and_in_progress_calls_are_not_collapsed() {
    let items = [
        completed("a"),
        tool("b", "TOOL_CALL_STATUS_IN_PROGRESS"),
        tool("c", "TOOL_CALL_STATUS_PENDING"),
        completed("d"),
    ];

    assert_eq!(
        fold_summary(&items, CAP),
        [
            "Tool: a (completed)",
            "Tool: b (in progress)",
            "Tool: c (pending)",
            "Tool: d (completed)"
        ]
    );
}

#[test]
fn a_message_between_completed_calls_breaks_the_streak() {
    let items = [completed("a"), completed("b"), agent("hm"), completed("c")];

    assert_eq!(
        fold_summary(&items, CAP),
        [
            "Tool: 2 calls completed",
            "Agent: hm",
            "Tool: c (completed)"
        ]
    );
}

#[test]
fn an_interrupted_message_and_tool_call_are_marked() {
    let items = [
        interrupted(agent("I will now refactor the")),
        interrupted(tool("cargo test", "TOOL_CALL_STATUS_IN_PROGRESS")),
    ];

    assert_eq!(
        fold_summary(&items, CAP),
        [
            "Agent: I will now refactor the (interrupted)",
            "Tool: cargo test (interrupted)"
        ]
    );
}

#[test]
fn tool_lines_and_agent_messages_drop_before_user_messages_at_the_cap() {
    let items = [
        tool("old tool", "TOOL_CALL_STATUS_FAILED"),
        agent(&"a".repeat(100)),
        user(&"u".repeat(100)),
        tool("new tool", "TOOL_CALL_STATUS_FAILED"),
        agent(&"b".repeat(100)),
    ];
    let full = fold_summary(&items, CAP);
    // Room for everything but the older tool line and the older agent message.
    let budget = cost(&full) - cost(&full[..2]);

    let entries = fold_summary(&items, budget);

    assert_eq!(entries.len(), 3, "{entries:?}");
    assert!(entries[0].starts_with("User: "));
    assert!(!entries.iter().any(|e| e.contains("old tool")));
    assert!(!entries.iter().any(|e| e.contains(&"a".repeat(100))));
}

#[test]
fn the_newest_entry_stays_when_it_is_a_tool_line_and_user_messages_drop() {
    let items = [
        user(&"u".repeat(100)),
        agent(&"a".repeat(100)),
        tool("cargo test", "TOOL_CALL_STATUS_FAILED"),
    ];
    let full = fold_summary(&items, CAP);

    let entries = fold_summary(&items, cost(&full[2..]));

    assert_eq!(entries, ["Tool: cargo test (failed)"]);
}

#[test]
fn user_messages_drop_oldest_first_only_when_nothing_else_is_left() {
    let items = [
        user(&format!("first {}", "x".repeat(100))),
        agent("agent"),
        user(&format!("second {}", "x".repeat(100))),
        user(&format!("third {}", "x".repeat(100))),
    ];
    let full = fold_summary(&items, CAP);
    let budget = cost(&full) - cost(&full[..2]) + 1; // room for the last two users only

    let entries = fold_summary(&items, budget);

    assert_eq!(entries.len(), 2, "{entries:?}");
    assert!(entries[0].starts_with("User: second"));
    assert!(entries[1].starts_with("User: third"));
}

#[test]
fn the_newest_entry_is_kept_and_shortened_when_it_alone_exceeds_the_budget() {
    let items = [user("old"), user(&"z".repeat(40_000))];

    let entries = fold_summary(&items, 1000);

    assert_eq!(entries.len(), 1);
    assert!(cost(&entries) <= 1000);
    assert!(entries[0].starts_with("User: zzz"));
}

#[test]
fn kept_entries_stay_in_transcript_order_after_dropping() {
    let items: Vec<_> = (0..20)
        .map(|i| agent(&format!("msg-{i:02} {}", "y".repeat(1000))))
        .collect();

    let entries = fold_summary(&items, 5000);

    assert!(cost(&entries) <= 5000);
    assert!(entries.last().unwrap().contains("msg-19"));
    assert!(!entries.iter().any(|e| e.contains("msg-00")));
    let mut sorted = entries.clone();
    sorted.sort();
    assert_eq!(entries, sorted);
}

#[test]
fn truncation_keeps_char_boundaries() {
    assert_eq!(truncate_utf8("aäb".into(), 2), "a");
    assert_eq!(truncate_utf8("abc".into(), 10), "abc");
}

#[test]
fn a_long_header_is_cut_and_the_whole_summary_stays_within_the_cap() {
    let items: Vec<_> = (0..100)
        .map(|i| agent(&format!("msg-{i:03} {}", "y".repeat(1000))))
        .collect();

    let summary = render_summary("x".repeat(10 * 1024), &items);

    assert!(summary.len() <= SUMMARY_MAX_BYTES);
    assert!(summary.starts_with(&"x".repeat(SUMMARY_HEADER_MAX_BYTES)));
    assert!(summary.contains("msg-099"));
    assert!(!summary.contains("msg-000"));
}

fn event(kind: Kind) -> wire::Event {
    wire::Event {
        schema_version: 1,
        occurred_at: None,
        turn_id: "t".into(),
        kind: Some(kind),
    }
}

fn text_chunk(message_id: &str, text: &str) -> Kind {
    Kind::AgentMessageChunk(wire::AgentMessageChunk {
        message_id: message_id.into(),
        content: Some(wire::ContentBlock::text(text)),
    })
}

fn thought_chunk(text: &str) -> Kind {
    Kind::AgentThoughtChunk(wire::AgentThoughtChunk {
        message_id: "th".into(),
        content: Some(wire::ContentBlock::text(text)),
    })
}

fn user_message(blocks: Vec<wire::ContentBlock>) -> Kind {
    Kind::UserMessage(wire::UserMessage {
        content: blocks,
        ..wire::UserMessage::default()
    })
}

/// Stores `kinds` as the events 1.. of `run`.
async fn store(pool: &PgPool, env: &Env, run: RunId, kinds: Vec<Kind>) {
    for (seq, kind) in (1..).zip(kinds) {
        store_event(pool, env.task.id, run, seq, event(kind))
            .await
            .unwrap();
    }
}

/// Task with run 1 (`succeeded`, session `S`) and a `connecting` run 2; returns the `Assign`
/// summary of run 2.
async fn run_two_summary(env: &Env, pool: &PgPool, run1: RunId) -> anyhow::Result<String> {
    sqlx::query(
        "UPDATE runs SET harness_session_id = 'S',
         state = CASE WHEN state = 'running' THEN 'succeeded' ELSE state END WHERE id = $1",
    )
    .bind(run1.as_uuid())
    .execute(pool)
    .await?;
    let run2 = env.insert_run(env.task.id, 2, "connecting").await;
    let rc = load_run_context(pool, get_run(pool, run2).await?.expect("run")).await?;
    Ok(build_assign(&env.ctx, &rc)
        .await?
        .continuation
        .expect("continuation")
        .summary)
}

#[tokio::test]
async fn the_assign_summary_has_run_one_items_and_none_of_the_assigned_run() -> anyhow::Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run1 = env.insert_run(env.task.id, 1, "running").await;
    store(&pool, &env, run1, vec![text_chunk("m", "one")]).await;
    sqlx::query("UPDATE runs SET state = 'succeeded', harness_session_id = 'S' WHERE id = $1")
        .bind(run1.as_uuid())
        .execute(&pool)
        .await?;
    let run2 = env.insert_run(env.task.id, 2, "connecting").await;
    store(&pool, &env, run2, vec![text_chunk("m", "two")]).await;
    let rc = load_run_context(&pool, get_run(&pool, run2).await?.expect("run")).await?;

    let summary = build_assign(&env.ctx, &rc)
        .await?
        .continuation
        .expect("continuation")
        .summary;

    assert!(summary.contains("Agent: one"), "{summary}");
    assert!(!summary.contains("Agent: two"), "{summary}");
    assert!(summary.contains("Fix login"), "{summary}");
    Ok(())
}

#[tokio::test]
async fn a_run_that_ended_without_a_report_is_in_the_summary() -> anyhow::Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run1 = env.insert_run(env.task.id, 1, "running").await;
    store(&pool, &env, run1, vec![text_chunk("m", "lost")]).await;
    // Run 1 ends as `failed` (lost sandbox) and never sent a report.
    sqlx::query("UPDATE runs SET state = 'failed' WHERE id = $1")
        .bind(run1.as_uuid())
        .execute(&pool)
        .await?;

    let summary = run_two_summary(&env, &pool, run1).await?;

    assert!(summary.contains("Agent: lost"), "{summary}");
    Ok(())
}

#[tokio::test]
async fn the_oldest_item_of_a_long_transcript_is_in_the_summary() -> anyhow::Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run1 = env.insert_run(env.task.id, 1, "running").await;
    let mut kinds = vec![user_message(vec![wire::ContentBlock::text("oldest")])];
    for n in 2..=601 {
        kinds.push(text_chunk(&format!("m{n}"), &format!("m{n}")));
        // A tool call between two messages: they are two items.
        kinds.push(Kind::Notice(wire::Notice::default()));
    }
    store(&pool, &env, run1, kinds).await;

    let summary = run_two_summary(&env, &pool, run1).await?;

    assert!(summary.contains("User: oldest"), "{summary}");
    assert!(summary.contains("Agent: m601"), "{summary}");
    Ok(())
}

#[tokio::test]
async fn a_tool_call_of_run_one_is_in_the_summary_of_run_two_with_its_final_status()
-> anyhow::Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run1 = env.insert_run(env.task.id, 1, "running").await;
    let kinds = vec![
        Kind::ToolCall(wire::ToolCall {
            tool_call_id: "c".into(),
            title: "cargo test".into(),
            status: ToolCallStatus::Pending.into(),
            raw_input_json: "x".repeat(100),
            ..wire::ToolCall::default()
        }),
        Kind::ToolCallUpdate(wire::ToolCallUpdate {
            tool_call_id: "c".into(),
            status: Some(ToolCallStatus::Failed.into()),
            ..wire::ToolCallUpdate::default()
        }),
    ];
    store(&pool, &env, run1, kinds).await;

    let summary = run_two_summary(&env, &pool, run1).await?;

    assert!(summary.contains("Tool: cargo test (failed)"), "{summary}");
    assert!(!summary.contains(&"x".repeat(100)), "{summary}");
    Ok(())
}

#[tokio::test]
async fn hidden_blocks_of_a_user_message_stay_out_of_the_assign_summary() -> anyhow::Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run1 = env.insert_run(env.task.id, 1, "running").await;
    let blocks = vec![
        wire::ContentBlock::text("please fix"),
        wire::ContentBlock::hidden_text("secret instruction"),
    ];
    store(&pool, &env, run1, vec![user_message(blocks)]).await;

    let summary = run_two_summary(&env, &pool, run1).await?;

    assert!(summary.contains("User: please fix"), "{summary}");
    assert!(!summary.contains("secret instruction"), "{summary}");
    Ok(())
}

#[tokio::test]
async fn a_thought_stays_out_of_the_assign_summary() -> anyhow::Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run1 = env.insert_run(env.task.id, 1, "running").await;
    let kinds = vec![
        thought_chunk("maybe the cache is stale"),
        text_chunk("m", "on it"),
    ];
    store(&pool, &env, run1, kinds).await;

    let summary = run_two_summary(&env, &pool, run1).await?;

    assert!(summary.contains("Agent: on it"), "{summary}");
    assert!(!summary.contains("cache is stale"), "{summary}");
    Ok(())
}

#[tokio::test]
async fn an_interrupted_message_is_in_the_assign_summary_marked() -> anyhow::Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run1 = env.insert_run(env.task.id, 1, "running").await;
    store(
        &pool,
        &env,
        run1,
        vec![text_chunk("m", "I will now refactor the")],
    )
    .await;
    let mut tx = pool.begin().await?;
    let lock = df_db::transcript::lock_run_and_task(&mut tx, run1, env.task.id).await?;
    df_db::transcript::interrupt_at_run_end(&mut tx, &lock, df_core::RunOutcome::SandboxLost, "")
        .await?;
    tx.commit().await?;

    let summary = run_two_summary(&env, &pool, run1).await?;

    assert!(
        summary.contains("Agent: I will now refactor the (interrupted)"),
        "{summary}"
    );
    Ok(())
}

#[tokio::test]
async fn forge_and_factory_activity_stay_out_of_the_assign_summary() -> anyhow::Result<()> {
    use wire::{ArtifactKind, ArtifactWritten, FactoryActivity, factory_activity};

    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run1 = env.insert_run(env.task.id, 1, "running").await;
    store(
        &pool,
        &env,
        run1,
        vec![user_message(vec![wire::ContentBlock::text("please fix")])],
    )
    .await;
    let written = df_db::transcript::factory_event(FactoryActivity {
        kind: Some(factory_activity::Kind::ArtifactWritten(ArtifactWritten {
            name: "findings-xyz.md".into(),
            kind: ArtifactKind::Text.into(),
            mime_type: "text/markdown".into(),
            size: 12,
        })),
    });
    let mut tx = pool.begin().await?;
    let lock = df_db::transcript::lock_run_and_task(&mut tx, run1, env.task.id).await?;
    let mut writer = df_db::transcript::ItemWriter::new(&lock);
    writer
        .append_control(&mut tx, "artifact:c1", &written)
        .await?;
    writer.finish(&mut tx).await?;
    tx.commit().await?;

    let summary = run_two_summary(&env, &pool, run1).await?;

    assert!(summary.contains("User: please fix"), "{summary}");
    assert!(!summary.contains("findings-xyz"), "{summary}");
    Ok(())
}
