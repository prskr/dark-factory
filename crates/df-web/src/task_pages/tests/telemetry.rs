//! The `transcript.load` and `transcript.render` spans of a task page load
//! (`docs/content/observability/telemetry.md`, "Spans"). Needs the test database.

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use opentelemetry_sdk::trace::SpanData;
use tower::ServiceExt as _;

use crate::span_testkit::{span_attr, span_dispatch, span_test_lock};
use crate::testkit::{TestApp, add_event, chunk, insert_run, new_task, seed};

fn find<'a>(spans: &'a [SpanData], name: &str) -> &'a SpanData {
    spans
        .iter()
        .find(|s| s.name == name)
        .unwrap_or_else(|| panic!("no {name} span: {spans:?}"))
}

#[tokio::test]
// The lock is held across the awaits on purpose: it serializes the process-wide callsite
// interest cache for the whole test, and the current-thread runtime runs no other task here.
#[expect(
    clippy::await_holding_lock,
    reason = "serializes the process-wide callsite cache for the whole test"
)]
async fn the_transcript_phases_are_child_spans_of_the_request() {
    let _serial = span_test_lock();
    let (dispatch, exporter, _provider) = span_dispatch("info");
    let _guard = tracing::dispatcher::set_default(&dispatch);

    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let task = new_task(&app.pool, &seed, "t").await;
    let run = insert_run(&app.pool, task.id, 1, "running").await;
    // Two chunks fold into one item.
    add_event(&app.pool, task.id, run, 1, "t1", chunk("m1", "hello")).await;
    add_event(&app.pool, task.id, run, 2, "t1", chunk("m1", " world")).await;

    let response = app
        .router
        .clone()
        .layer(axum::middleware::from_fn(df_telemetry::http::request_span))
        .oneshot(
            Request::get("/tasks/DF-1")
                .header(header::COOKIE, cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let spans = exporter.get_finished_spans().unwrap();
    let http = find(&spans, "http.request");
    let load = find(&spans, "transcript.load");
    assert_eq!(load.parent_span_id, http.span_context.span_id());
    assert_eq!(span_attr(load, "transcript.items").as_deref(), Some("1"));
    let render = find(&spans, "transcript.render");
    assert_eq!(render.parent_span_id, http.span_context.span_id());
    assert_eq!(span_attr(render, "transcript.items").as_deref(), Some("1"));
    assert!(
        span_attr(render, "transcript.html_bytes").is_some_and(|v| v.parse::<u64>().unwrap() > 0),
        "{spans:?}"
    );
}
