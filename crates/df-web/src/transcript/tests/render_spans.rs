//! The `transcript.render` span of a page render and the `transcript.load` span of the read
//! behind it (`docs/content/observability/telemetry.md`, "Spans").

use jiff::Timestamp;
use opentelemetry_sdk::trace::SpanData;

use super::super::{Item, ItemKind, render_transcript, render_transcript_page};
use crate::components::transcript::Markers;
use crate::span_testkit::{span_attr, span_dispatch};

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

#[test]
fn the_page_render_is_a_child_span_of_the_request_with_item_count_and_html_size() {
    let (dispatch, exporter, _provider) = span_dispatch("info");
    let _guard = tracing::dispatcher::set_default(&dispatch);
    let items = vec![agent_item("item-1", "hello"), agent_item("item-2", "world")];

    let request = tracing::info_span!("http.request");
    let markup = {
        let _entered = request.enter();
        render_transcript_page(&items, &[])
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
    let (dispatch, exporter, _provider) = span_dispatch("info");
    let _guard = tracing::dispatcher::set_default(&dispatch);
    let items = vec![agent_item("item-1", "hello")];

    render_transcript(&items, &[]);

    assert!(
        exporter.get_finished_spans().unwrap().is_empty(),
        "a live update render got a span: {:?}",
        exporter.get_finished_spans().unwrap()
    );
}
