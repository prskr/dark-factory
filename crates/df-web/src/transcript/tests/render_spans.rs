//! The `transcript.render` span of a page render and the `transcript.load` span of the read
//! behind it (`docs/content/observability/telemetry.md`, "Spans").

use jiff::Timestamp;
use opentelemetry_sdk::trace::SpanData;

use super::super::{
    Item, ItemKind, Panel, ToolContent, ToolItem, render_item, render_transcript,
    render_transcript_page,
};
use crate::components::transcript::{Markers, ToolStatus};
use crate::span_testkit::{span_attr, span_dispatch, span_test_lock};

fn agent_item(dom_id: &str, text: &str) -> Item {
    Item {
        dom_id: dom_id.to_string(),
        kind: ItemKind::Agent {
            text: text.to_string(),
            complete: true,
            markers: Markers::default(),
        },
        author: String::new(),
        persona: None,
        at: Timestamp::now(),
        group: None,
    }
}

fn find<'a>(spans: &'a [SpanData], name: &str) -> &'a SpanData {
    spans
        .iter()
        .find(|s| s.name == name)
        .unwrap_or_else(|| panic!("no {name} span: {spans:?}"))
}

/// The fresh callsite of the interest cache regression test below; only this test ever reaches
/// it, so the first reach decides its cached interest.
fn probe() -> tracing::Span {
    tracing::info_span!("df_web.test.callsite_probe")
}

#[test]
fn the_page_render_is_a_child_span_of_the_request_with_item_count_and_html_size() {
    let _serial = span_test_lock();
    let (dispatch, exporter, _provider) = span_dispatch("info");
    let _guard = tracing::dispatcher::set_default(&dispatch);
    let items = vec![agent_item("item-1", "hello"), agent_item("item-2", "world")];

    let request = tracing::info_span!("http.request");
    let markup = {
        let _entered = request.enter();
        render_transcript_page(&items, &[], "/tasks/DF-1")
    };
    drop(request);

    let spans = exporter.get_finished_spans().unwrap();
    let render = find(&spans, "transcript.render");
    let http = find(&spans, "http.request");
    assert_eq!(render.parent_span_id, http.span_context.span_id());
    assert_eq!(render.span_context.trace_id(), http.span_context.trace_id());
    assert_eq!(span_attr(render, "transcript.items").as_deref(), Some("2"));
    assert_eq!(
        span_attr(render, "transcript.html_bytes").as_deref(),
        Some(markup.0.len().to_string()).as_deref()
    );
}

#[test]
fn a_render_outside_a_page_gets_no_span() {
    let _serial = span_test_lock();
    let (dispatch, exporter, _provider) = span_dispatch("info");
    let _guard = tracing::dispatcher::set_default(&dispatch);
    let items = vec![agent_item("item-1", "hello")];

    render_transcript(&items, &[], "/tasks/DF-1");

    assert!(
        exporter.get_finished_spans().unwrap().is_empty(),
        "a live update render got a span: {:?}",
        exporter.get_finished_spans().unwrap()
    );
}

fn tool_item(dom_id: &str, tool: ToolItem) -> Item {
    Item {
        dom_id: dom_id.to_string(),
        kind: ItemKind::Tool(tool),
        author: String::new(),
        persona: None,
        at: Timestamp::now(),
        group: None,
    }
}

#[test]
fn the_page_render_totals_cover_only_the_visible_messages() {
    let _serial = span_test_lock();
    let (dispatch, exporter, _provider) = span_dispatch("info");
    let _guard = tracing::dispatcher::set_default(&dispatch);

    // A Markdown fence in an agent message, and two tool calls whose content a page does not
    // render (design D2 of `lazy-tool-call-content`): their input, output and diff must not
    // reach any attribute and cost no highlighting on the page.
    let items = vec![
        agent_item("item-1", "Code:\n\n```rust\nfn super_secret_fn() {}\n```\n"),
        tool_item(
            "item-2",
            ToolItem {
                title: "Execute".to_string(),
                kind: "TOOL_KIND_EXECUTE".to_string(),
                status: ToolStatus::Completed,
                content: Vec::new(),
                locations: Vec::new(),
                raw_input: r#"{"command":"secret-command"}"#.to_string(),
                raw_output: String::new(),
                truncated: false,
            },
        ),
        tool_item(
            "item-3",
            ToolItem {
                title: "Edit".to_string(),
                kind: "TOOL_KIND_EDIT".to_string(),
                status: ToolStatus::Completed,
                content: vec![ToolContent::Diff {
                    path: "src/secret.rs".to_string(),
                    old: Some("fn secret_old() {}\n".to_string()),
                    new: "fn secret_new() {}\n".to_string(),
                    truncated: false,
                }],
                locations: Vec::new(),
                raw_input: String::new(),
                raw_output: String::new(),
                truncated: false,
            },
        ),
    ];

    let request = tracing::info_span!("http.request");
    {
        let _entered = request.enter();
        render_transcript_page(&items, &[], "/tasks/DF-1");
    }
    drop(request);

    let spans = exporter.get_finished_spans().unwrap();
    let render = find(&spans, "transcript.render");
    let int = |key: &str| span_attr(render, key).unwrap().parse::<u64>().unwrap();
    let secs = |key: &str| span_attr(render, key).unwrap().parse::<f64>().unwrap();

    // One Markdown render and one highlighted fence; the tool calls contribute nothing.
    assert_eq!(int("markdown.calls"), 1, "{spans:?}");
    assert_eq!(int("highlight.calls"), 1, "{spans:?}");
    assert_eq!(int("diff_line.calls"), 0, "{spans:?}");
    assert_eq!(int("diff_word.calls"), 0, "{spans:?}");

    // Exclusive: the phase times add up to at most the duration of the span, so no work is
    // counted twice.
    let duration = render
        .end_time
        .duration_since(render.start_time)
        .unwrap()
        .as_secs_f64();
    let phases = secs("markdown.secs")
        + secs("highlight.secs")
        + secs("diff_line.secs")
        + secs("diff_word.secs");
    assert!(
        phases <= duration,
        "phase times {phases} exceed the span duration {duration}: {spans:?}"
    );
    assert!(secs("markdown.secs") > 0.0, "{spans:?}");
    assert!(secs("highlight.secs") > 0.0, "{spans:?}");

    // No prompt content, tool input/output or path in any attribute of any span.
    for span in &spans {
        for kv in &span.attributes {
            let value = kv.value.to_string();
            assert!(
                !value.contains("secret"),
                "attribute {} of span {} leaks content: {value}",
                kv.key,
                span.name
            );
        }
    }
}

#[test]
fn a_transcript_of_only_tool_calls_has_no_highlight_calls() {
    let _serial = span_test_lock();
    let (dispatch, exporter, _provider) = span_dispatch("info");
    let _guard = tracing::dispatcher::set_default(&dispatch);

    let items = vec![
        tool_item(
            "item-1",
            ToolItem {
                title: "Execute".to_string(),
                kind: "TOOL_KIND_EXECUTE".to_string(),
                status: ToolStatus::Completed,
                content: vec![ToolContent::Text("41 passed".to_string())],
                locations: Vec::new(),
                raw_input: r#"{"command":"cargo test"}"#.to_string(),
                raw_output: r#"{"exit":0}"#.to_string(),
                truncated: false,
            },
        ),
        tool_item(
            "item-2",
            ToolItem {
                title: "Edit".to_string(),
                kind: "TOOL_KIND_EDIT".to_string(),
                status: ToolStatus::Completed,
                content: vec![ToolContent::Diff {
                    path: "src/lib.rs".to_string(),
                    old: Some("fn old() {}\n".to_string()),
                    new: "fn new() {}\n".to_string(),
                    truncated: false,
                }],
                locations: Vec::new(),
                raw_input: String::new(),
                raw_output: String::new(),
                truncated: false,
            },
        ),
    ];

    render_transcript_page(&items, &[], "/tasks/DF-1");

    let spans = exporter.get_finished_spans().unwrap();
    let render = find(&spans, "transcript.render");
    let int = |key: &str| span_attr(render, key).unwrap().parse::<u64>().unwrap();
    assert_eq!(int("highlight.calls"), 0, "{spans:?}");
    assert_eq!(int("markdown.calls"), 0, "{spans:?}");
    assert_eq!(int("diff_line.calls"), 0, "{spans:?}");
    assert_eq!(int("diff_word.calls"), 0, "{spans:?}");
}

#[test]
fn every_highlighter_call_is_a_debug_span_with_syntax_name_and_input_size() {
    let _serial = span_test_lock();
    let (dispatch, exporter, _provider) = span_dispatch("debug");
    let _guard = tracing::dispatcher::set_default(&dispatch);

    // The content of a tool call, as a changed row and the load endpoint render it (design D3):
    // the command of the JSON input and the JSON itself.
    let items = vec![
        agent_item("item-1", "Code:\n\n```rust\nfn main() {}\n```\n"),
        tool_item(
            "item-2",
            ToolItem {
                title: "Execute".to_string(),
                kind: "TOOL_KIND_EXECUTE".to_string(),
                status: ToolStatus::Completed,
                content: Vec::new(),
                locations: Vec::new(),
                raw_input: r#"{"command":"ls"}"#.to_string(),
                raw_output: String::new(),
                truncated: false,
            },
        ),
    ];

    let request = tracing::info_span!("http.request");
    {
        let _entered = request.enter();
        for item in &items {
            render_item(item, Panel::Content);
        }
    }
    drop(request);

    let spans = exporter.get_finished_spans().unwrap();
    let http = find(&spans, "http.request");
    let highlights: Vec<_> = spans
        .iter()
        .filter(|s| s.name == "syntax.highlight")
        .collect();
    // The fence of the message, the command of the JSON input and the JSON itself.
    assert_eq!(highlights.len(), 3, "{spans:?}");
    let mut names: Vec<String> = highlights
        .iter()
        .map(|s| span_attr(s, "syntax.name").expect("syntax.name"))
        .collect();
    names.sort();
    assert_eq!(
        names,
        ["Bourne Again Shell (bash)", "JSON", "Rust"],
        "{spans:?}"
    );
    for highlight in &highlights {
        assert_eq!(highlight.parent_span_id, http.span_context.span_id());
        assert!(
            span_attr(highlight, "input.bytes").is_some_and(|v| v.parse::<u64>().unwrap() > 0),
            "{spans:?}"
        );
    }
}

#[test]
fn the_highlight_spans_are_hidden_at_the_default_level() {
    let _serial = span_test_lock();
    let (dispatch, exporter, _provider) = span_dispatch("info");
    let _guard = tracing::dispatcher::set_default(&dispatch);
    let items = vec![agent_item(
        "item-1",
        "Code:\n\n```rust\nfn main() {}\n```\n",
    )];

    render_transcript_page(&items, &[], "/tasks/DF-1");

    let spans = exporter.get_finished_spans().unwrap();
    assert!(
        spans.iter().any(|s| s.name == "transcript.render"),
        "{spans:?}"
    );
    assert!(
        spans.iter().all(|s| s.name != "syntax.highlight"),
        "a DEBUG span reached the exporter at the default level: {spans:?}"
    );
}

/// Regresses the callsite interest cache of tracing-core: a callsite first reached on a thread
/// without a subscriber must not stay cached as disabled for the whole process. With only one
/// live dispatcher, a new callsite asks only the default dispatcher of the reaching thread
/// (`Rebuilder::JustOne`), so the thread without a subscriber caches it as `never` and the span
/// test below would find no span.
#[test]
fn a_callsite_first_reached_without_a_subscriber_is_not_cached_as_disabled() {
    let _serial = span_test_lock();
    let (dispatch, exporter, _provider) = span_dispatch("info");
    let _guard = tracing::dispatcher::set_default(&dispatch);

    // A thread without a subscriber reaches the fresh callsite first.
    std::thread::spawn(|| drop(probe())).join().unwrap();
    drop(probe());

    let spans = exporter.get_finished_spans().unwrap();
    assert!(
        spans.iter().any(|s| s.name == "df_web.test.callsite_probe"),
        "the probe span was not recorded, the callsite stayed cached as disabled: {spans:?}"
    );
}
