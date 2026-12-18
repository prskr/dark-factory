//! Tests of the continuation summary.

use super::*;
use crate::assign::build_assign;
use crate::testing::Env;
use df_core::RunId;
use df_db::runs::get_run;
use df_db::transcript::ToolOutput;
use df_db::transcript::testing::store_event;
use df_orchestrator::run_context::load_run_context;
use df_proto::transcript::v1 as wire;
use df_proto::transcript::v1::{ToolCallStatus, ToolKind};
use sqlx::PgPool;
use wire::event::Kind;

fn item(kind: ItemKind) -> SummaryItem {
    SummaryItem {
        kind,
        interrupted: false,
        text: String::new(),
        title: None,
        status: None,
        tool_kind: None,
        locations: Vec::new(),
        input: None,
        recent: false,
        output: None,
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

fn with_input(item: SummaryItem, kind: ToolKind, input: &str) -> SummaryItem {
    let input = match serde_json::from_str(input) {
        Ok(serde_json::Value::Object(fields)) => RawInput::Fields(fields),
        _ => RawInput::Text(input.to_owned()),
    };
    SummaryItem {
        tool_kind: Some(kind),
        input: Some(input),
        ..item
    }
}

#[test]
fn completed_calls_stay_individual_lines() {
    let items: Vec<_> = (0..37).map(|_| completed("ls")).collect();

    let entries = fold_summary(&items, CAP);

    assert_eq!(entries.len(), 37);
    assert!(entries.iter().all(|e| e == "Tool: ls (completed)"));
}

#[test]
fn pending_and_in_progress_calls_show_their_status() {
    let items = [
        tool("b", "TOOL_CALL_STATUS_IN_PROGRESS"),
        tool("c", "TOOL_CALL_STATUS_PENDING"),
    ];

    assert_eq!(
        fold_summary(&items, CAP),
        ["Tool: b (in progress)", "Tool: c (pending)"]
    );
}

#[test]
fn an_execute_line_shows_the_kind_and_the_command() {
    let call = with_input(
        completed("Run tests"),
        ToolKind::Execute,
        r#"{"command":"cargo test -p df-db"}"#,
    );

    assert_eq!(
        fold_summary(&[call], CAP),
        ["Tool: execute Run tests `cargo test -p df-db` (completed)"]
    );
}

#[test]
fn the_input_is_left_out_when_the_title_contains_it() {
    let call = with_input(
        completed("cargo test -p df-db"),
        ToolKind::Execute,
        r#"{"command":"cargo test -p df-db"}"#,
    );

    assert_eq!(
        fold_summary(&[call], CAP),
        ["Tool: execute cargo test -p df-db (completed)"]
    );
}

#[test]
fn an_edit_line_shows_the_path_relative_to_the_workspace() {
    let call = SummaryItem {
        tool_kind: Some(ToolKind::Edit),
        locations: vec!["/data/repo/src/billing/invoice.rs".into()],
        ..completed("Edit")
    };

    let entries = fold_summary(&[call], CAP);

    assert_eq!(
        entries,
        ["Tool: edit Edit src/billing/invoice.rs (completed)"]
    );
    assert!(!entries[0].contains("/data/repo"));
}

#[test]
fn a_long_command_shows_its_first_160_bytes_without_line_breaks() {
    let command = format!("echo\\n{}", "x".repeat(5000));
    let call = with_input(
        completed("Run"),
        ToolKind::Execute,
        &format!(r#"{{"command":"{command}"}}"#),
    );

    let entries = fold_summary(&[call], CAP);

    let line = &entries[0];
    assert!(
        line.contains(&format!("`echo {}", "x".repeat(155))),
        "{line}"
    );
    assert!(!line.contains(&"x".repeat(156)), "{line}");
    assert!(!line.contains('\n'));
    assert!(line.contains("…`"), "{line}");
}

#[test]
fn a_raw_input_cut_by_the_runtime_shows_its_start() {
    let call = with_input(
        completed("Run"),
        ToolKind::Execute,
        &format!(r#"{{"command":"{}"#, "y".repeat(3000)),
    );

    let entries = fold_summary(&[call], CAP);

    let line = &entries[0];
    assert!(line.contains(r#"{"command":"yyyy"#), "{line}");
    assert!(!line.contains(&"y".repeat(160)), "{line}");
}

#[test]
fn an_interrupted_message_and_tool_call_are_marked() {
    let items = [
        interrupted(agent("I will now refactor the")),
        interrupted(with_input(
            tool("Run", "TOOL_CALL_STATUS_IN_PROGRESS"),
            ToolKind::Execute,
            r#"{"command":"cargo test"}"#,
        )),
    ];

    assert_eq!(
        fold_summary(&items, CAP),
        [
            "Agent (interrupted): I will now refactor the",
            "Tool: execute Run `cargo test` (in progress, interrupted)"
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

    let (summary, _) = render_summary("x".repeat(10 * 1024), "DF-1", &items);

    assert!(summary.len() <= SUMMARY_MAX_BYTES);
    assert!(summary.starts_with(&"x".repeat(SUMMARY_HEADER_MAX_BYTES)));
    assert!(summary.contains("msg-099"));
    assert!(!summary.contains("msg-000"));
}

fn recent_tool_with_output(title: &str, output: &str) -> SummaryItem {
    SummaryItem {
        recent: true,
        output: Some(ToolOutput {
            content: vec![wire::ToolCallContent {
                kind: Some(wire::tool_call_content::Kind::Content(
                    wire::ContentBlock::text(output),
                )),
            }],
            raw: String::new(),
        }),
        ..completed(title)
    }
}

#[test]
fn the_output_of_a_call_in_the_recent_window_follows_its_line_indented() {
    let items = [recent_tool_with_output("cargo test", "line one\nline two")];

    assert_eq!(
        fold_summary(&items, CAP),
        ["Tool: cargo test (completed)\n  line one\n  line two"]
    );
}

#[test]
fn a_call_outside_the_recent_window_shows_no_output() {
    let call = SummaryItem {
        recent: false,
        ..recent_tool_with_output("cargo test", "hidden")
    };

    assert_eq!(fold_summary(&[call], CAP), ["Tool: cargo test (completed)"]);
}

#[test]
fn old_messages_drop_before_any_output_of_the_recent_window() {
    let items = [
        agent(&"a".repeat(1000)),
        user(&"u".repeat(1000)),
        recent_tool_with_output("cargo test", &"o".repeat(1000)),
    ];
    let full = fold_summary(&items, CAP);
    // Room for everything but the old agent message.
    let budget = cost(&full) - cost(&full[..1]);

    let entries = fold_summary(&items, budget);

    assert_eq!(entries.len(), 2, "{entries:?}");
    assert!(entries[1].contains(&"o".repeat(1000)), "{entries:?}");
}

#[test]
fn outputs_of_the_recent_window_are_removed_oldest_first_before_any_user_message() {
    let items = [
        user(&"u".repeat(1000)),
        recent_tool_with_output("first", &"1".repeat(1000)),
        recent_tool_with_output("second", &"2".repeat(1000)),
        recent_tool_with_output("third", &"3".repeat(1000)),
    ];
    let full = fold_summary(&items, CAP);
    // Room for the user message and the last output only.
    let budget = cost(&full) - 2 * 1003;

    let entries = fold_summary(&items, budget);

    assert_eq!(entries.len(), 4, "{entries:?}");
    assert!(entries[0].starts_with("User: "));
    assert_eq!(entries[1], "Tool: first (completed)");
    assert_eq!(entries[2], "Tool: second (completed)");
    assert!(entries[3].contains(&"3".repeat(1000)), "{entries:?}");
}

#[test]
fn entries_of_the_recent_window_drop_last_when_everything_else_is_gone() {
    let recent = |item: SummaryItem| SummaryItem {
        recent: true,
        ..item
    };
    let items = [
        user(&"u".repeat(1000)),
        recent(agent(&"b".repeat(1000))),
        recent(user(&"v".repeat(1000))),
        recent(completed("newest")),
    ];
    let full = fold_summary(&items, CAP);
    // Room for the newest line and the recent user message.
    let budget = cost(&full[2..]);

    let entries = fold_summary(&items, budget);

    assert_eq!(entries.len(), 2, "{entries:?}");
    assert!(entries[0].starts_with("User: vvv"), "{entries:?}");
    assert_eq!(entries[1], "Tool: newest (completed)");
}

fn old_messages(count: usize) -> Vec<SummaryItem> {
    (0..count)
        .map(|i| agent(&format!("msg-{i:03} {}", "y".repeat(3000))))
        .collect()
}

#[test]
fn the_summary_names_the_number_of_dropped_entries_and_the_task_key_right_after_the_header() {
    let (summary, _) = render_summary("# Fix login\n\nbody".into(), "DF-31", &old_messages(60));

    let blocks: Vec<&str> = summary.split(SEPARATOR).collect();
    let kept = blocks.iter().filter(|b| b.starts_with("Agent: ")).count();
    let dropped = 60 - kept;
    assert!(dropped > 0 && kept > 0, "{kept}");
    assert_eq!(blocks[0], "# Fix login");
    assert_eq!(
        blocks[2],
        format!(
            "[{dropped} older entries left out. The factory tool search_history finds earlier messages of the project; hits of this task carry the key DF-31.]"
        )
    );
    assert!(summary.len() <= SUMMARY_MAX_BYTES, "{}", summary.len());
}

#[test]
fn the_summary_has_no_dropped_line_when_all_entries_fit() {
    let (summary, _) = render_summary("# Fix login".into(), "DF-31", &old_messages(3));

    assert!(!summary.contains("left out"), "{summary}");
}

#[test]
fn the_summary_has_no_dropped_line_when_only_window_outputs_were_removed() {
    let slots: Vec<Slot> = (0..3)
        .map(|i| Slot::tool_with_output(&format!("call-{i}"), "o".repeat(1000)))
        .collect();
    let lines_only: usize = slots
        .iter()
        .map(|s| s.entry.render().len() + SEPARATOR.len())
        .sum();

    let (line, entries, _) = fit::fit_with_line(&slots, lines_only + 10, "DF-31");

    assert_eq!(line, None);
    assert_eq!(entries.len(), 3);
    assert!(entries.iter().all(|e| !e.contains('\n')), "{entries:?}");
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
async fn a_tool_call_of_run_one_is_in_the_summary_of_run_two_with_its_kind_input_and_final_status()
-> anyhow::Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run1 = env.insert_run(env.task.id, 1, "running").await;
    let kinds = vec![
        Kind::ToolCall(wire::ToolCall {
            tool_call_id: "c".into(),
            title: "Run tests".into(),
            kind: wire::ToolKind::Execute.into(),
            status: ToolCallStatus::Pending.into(),
            raw_input_json: r#"{"command":"cargo test","description":"secret detail"}"#.into(),
            raw_output_json: "output of the call".into(),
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

    assert!(
        summary.contains("Tool: execute Run tests `cargo test` (failed)"),
        "{summary}"
    );
    assert!(!summary.contains("secret detail"), "{summary}");
    Ok(())
}

#[tokio::test]
async fn the_output_and_the_diff_of_the_last_turn_of_run_one_are_in_the_assign_summary_of_run_two()
-> anyhow::Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run1 = env.insert_run(env.task.id, 1, "running").await;
    let long = format!("{}{}error[E0425]", "a".repeat(5000), "b".repeat(5000));
    let call = |id: &str, content: wire::tool_call_content::Kind| {
        Kind::ToolCall(wire::ToolCall {
            tool_call_id: id.into(),
            title: id.into(),
            status: ToolCallStatus::Completed.into(),
            content: vec![wire::ToolCallContent {
                kind: Some(content),
            }],
            ..wire::ToolCall::default()
        })
    };
    let kinds = vec![
        call(
            "build",
            wire::tool_call_content::Kind::Content(wire::ContentBlock::text(&long)),
        ),
        call(
            "edit",
            wire::tool_call_content::Kind::Diff(wire::Diff {
                path: "/data/repo/src/a.rs".into(),
                old_text: Some("keep\ngone\n".into()),
                new_text: "keep\nnew\nnewer\n".into(),
                truncated: false,
            }),
        ),
    ];
    store(&pool, &env, run1, kinds).await;

    let summary = run_two_summary(&env, &pool, run1).await?;

    assert!(summary.contains(&"a".repeat(512)), "{summary}");
    assert!(!summary.contains(&"a".repeat(513)), "{summary}");
    assert!(summary.contains("error[E0425]"), "{summary}");
    assert!(summary.contains("[… 7964 bytes cut …]"), "{summary}");
    assert!(summary.contains("diff src/a.rs (+2 -1 lines)"), "{summary}");
    assert!(!summary.contains("newer"), "{summary}");
    Ok(())
}

#[tokio::test]
async fn an_edit_of_run_one_shows_its_location_relative_to_the_workspace_in_the_assign_summary()
-> anyhow::Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run1 = env.insert_run(env.task.id, 1, "running").await;
    let kinds = vec![Kind::ToolCall(wire::ToolCall {
        tool_call_id: "c".into(),
        title: "Edit".into(),
        kind: wire::ToolKind::Edit.into(),
        status: ToolCallStatus::Completed.into(),
        locations: vec![wire::Location {
            path: "/data/repo/src/billing/invoice.rs".into(),
            line: None,
        }],
        ..wire::ToolCall::default()
    })];
    store(&pool, &env, run1, kinds).await;

    let summary = run_two_summary(&env, &pool, run1).await?;

    assert!(summary.contains("src/billing/invoice.rs"), "{summary}");
    assert!(!summary.contains("/data/repo"), "{summary}");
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
        summary.contains("Agent (interrupted): I will now refactor the"),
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

#[test]
fn a_long_stored_summary_of_multibyte_characters_is_cut_on_character_boundaries() {
    let text = format!("## Next step\n{}", "é".repeat(20_000));

    let section = stored_section(&text);

    assert!(section.starts_with("### Next step\n"));
    assert!(section.contains(" bytes cut …]"), "{}", section.len());
    assert!(section.len() <= STORED_HEAD_BYTES + STORED_TAIL_BYTES + 64);
}
