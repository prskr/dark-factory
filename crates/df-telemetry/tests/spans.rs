//! Spans of the telemetry setup (`specs/telemetry/spec.md`, "Span coverage"): the layer, the
//! `http.request` middleware and the `http.response.body` middleware.
//!
//! A test binary of its own, with a global subscriber: tracing caches which callsites are enabled
//! per process, and tests running in parallel threads make that cache race with a scoped one.

#![expect(clippy::panic, reason = "test helpers assert on the exported spans")]

use std::sync::OnceLock;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, header};
use axum::routing::get;
use df_telemetry::{http, otel};
use http_body_util::BodyExt as _;
use opentelemetry_sdk::trace::{InMemorySpanExporter, SdkTracerProvider, SpanData};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tower::ServiceExt as _;
use tracing_subscriber::layer::SubscriberExt as _;

/// The one subscriber of the process, exporting into the returned exporter.
fn exporter() -> &'static InMemorySpanExporter {
    static EXPORTER: OnceLock<InMemorySpanExporter> = OnceLock::new();
    EXPORTER.get_or_init(|| {
        let exporter = InMemorySpanExporter::default();
        let provider = SdkTracerProvider::builder()
            .with_simple_exporter(exporter.clone())
            .build();
        let subscriber = tracing_subscriber::registry().with(Some(otel::trace_layer(&provider)));
        tracing::subscriber::set_global_default(subscriber)
            .expect("first subscriber of the process");
        exporter
    })
}

fn attr(span: &SpanData, key: &str) -> Option<String> {
    span.attributes
        .iter()
        .find(|kv| kv.key.as_str() == key)
        .map(|kv| kv.value.to_string())
}

#[test]
fn spans_reach_the_exporter_without_the_exporters_own_stack() {
    let exporter = exporter();
    tracing::info_span!("agent.persist_batch", messages = 3).in_scope(|| {});
    tracing::info_span!(target: "hyper::proto", "internal-stack-span").in_scope(|| {});
    let names: Vec<_> = exporter
        .get_finished_spans()
        .unwrap_or_default()
        .iter()
        .map(|s| s.name.to_string())
        .collect();
    assert!(names.contains(&"agent.persist_batch".to_string()));
    assert!(!names.contains(&"internal-stack-span".to_string()));
}

#[tokio::test]
async fn http_requests_are_spans_with_method_route_and_status() -> anyhow::Result<()> {
    let exporter = exporter();
    let router = Router::new()
        .route("/tasks/{id}", get(|| async { "ok" }))
        .layer(axum::middleware::from_fn(http::request_span));
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let server = tokio::spawn(axum::serve(listener, router).into_future());

    let mut stream = TcpStream::connect(addr).await?;
    stream
        .write_all(b"GET /tasks/42?token=secret HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
        .await?;
    let mut response = String::new();
    stream.read_to_string(&mut response).await?;
    server.abort();

    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    let spans = exporter.get_finished_spans()?;
    let span = spans
        .iter()
        .find(|s| {
            s.name == "http.request" && attr(s, "http.route").as_deref() == Some("/tasks/{id}")
        })
        .ok_or_else(|| anyhow::anyhow!("no http.request span: {spans:?}"))?;
    assert_eq!(attr(span, "http.request.method").as_deref(), Some("GET"));
    assert_eq!(
        attr(span, "http.response.status_code").as_deref(),
        Some("200")
    );
    assert!(!format!("{span:?}").contains("secret"));
    Ok(())
}

/// The `http.request` span of the route `route`, which only this test uses.
fn request_of<'a>(spans: &'a [SpanData], route: &str) -> &'a SpanData {
    spans
        .iter()
        .find(|s| s.name == "http.request" && attr(s, "http.route").as_deref() == Some(route))
        .unwrap_or_else(|| panic!("no http.request span for {route}: {spans:?}"))
}

/// The `http.response.body` span below `request`, if there is one.
fn body_of<'a>(spans: &'a [SpanData], request: &SpanData) -> Option<&'a SpanData> {
    spans.iter().find(|s| {
        s.name == "http.response.body" && s.parent_span_id == request.span_context.span_id()
    })
}

#[tokio::test]
async fn the_body_span_covers_the_streamed_response() -> anyhow::Result<()> {
    let exporter = exporter();
    // Layered as `serve_http` layers the UI router: the body span inside the request span.
    let router = Router::new()
        .route("/body", get(|| async { "hello body" }))
        .layer(axum::middleware::from_fn(http::response_body_span))
        .layer(axum::middleware::from_fn(http::request_span));

    let response = router
        .oneshot(Request::get("/body").body(Body::empty())?)
        .await?;
    let bytes = response.into_body().collect().await?.to_bytes();
    assert_eq!(&bytes[..], b"hello body");

    let spans = exporter.get_finished_spans()?;
    let request = request_of(&spans, "/body");
    let body = body_of(&spans, request)
        .ok_or_else(|| anyhow::anyhow!("no http.response.body span: {spans:?}"))?;
    assert_eq!(
        body.span_context.trace_id(),
        request.span_context.trace_id()
    );
    assert_eq!(attr(body, "http.response.body.size").as_deref(), Some("10"));
    // The end time of a span is its last exit, not its close: http.request ends when the handler
    // returns the response, before the body has streamed. The registry delays the close of the
    // parent until this child closes, but the timestamp stays the last exit.
    assert!(
        request.end_time <= body.end_time,
        "http.request ended at {:?} after http.response.body at {:?}",
        request.end_time,
        body.end_time
    );
    Ok(())
}

#[tokio::test]
async fn an_sse_response_gets_no_body_span() -> anyhow::Result<()> {
    let exporter = exporter();
    let router = Router::new()
        .route(
            "/sse",
            get(|| async {
                let mut headers = header::HeaderMap::new();
                headers.insert(
                    header::CONTENT_TYPE,
                    header::HeaderValue::from_static("text/event-stream"),
                );
                (headers, "data: x\n\n")
            }),
        )
        .layer(axum::middleware::from_fn(http::response_body_span))
        .layer(axum::middleware::from_fn(http::request_span));

    let response = router
        .oneshot(Request::get("/sse").body(Body::empty())?)
        .await?;
    response.into_body().collect().await?;

    let spans = exporter.get_finished_spans()?;
    let request = request_of(&spans, "/sse");
    assert!(
        body_of(&spans, request).is_none(),
        "an SSE response got a body span: {spans:?}"
    );
    Ok(())
}

#[tokio::test]
async fn a_body_the_client_drops_early_ends_the_span() -> anyhow::Result<()> {
    let exporter = exporter();
    let router = Router::new()
        .route("/drop", get(|| async { "x".repeat(1000) }))
        .layer(axum::middleware::from_fn(http::response_body_span))
        .layer(axum::middleware::from_fn(http::request_span));

    let response = router
        .oneshot(Request::get("/drop").body(Body::empty())?)
        .await?;
    // The client went away after the headers: the body is dropped unread.
    drop(response);

    let spans = exporter.get_finished_spans()?;
    let request = request_of(&spans, "/drop");
    let body = body_of(&spans, request)
        .ok_or_else(|| anyhow::anyhow!("the dropped body left no span: {spans:?}"))?;
    assert_eq!(attr(body, "http.response.body.size").as_deref(), Some("0"));
    Ok(())
}

#[tokio::test]
async fn the_body_span_wraps_the_compressed_body() -> anyhow::Result<()> {
    let exporter = exporter();
    let text = "compress me ".repeat(1000);
    let router = Router::new()
        .route(
            "/gzip",
            get(move || {
                let text = text.clone();
                async move { text }
            }),
        )
        // As in the UI router: the compression below the body span.
        .layer(tower_http::compression::CompressionLayer::new())
        .layer(axum::middleware::from_fn(http::response_body_span))
        .layer(axum::middleware::from_fn(http::request_span));

    let response = router
        .oneshot(
            Request::get("/gzip")
                .header(header::ACCEPT_ENCODING, "gzip")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(
        response
            .headers()
            .get(header::CONTENT_ENCODING)
            .and_then(|value| value.to_str().ok()),
        Some("gzip")
    );
    let bytes = response.into_body().collect().await?.to_bytes();
    assert!(
        bytes.len() < 12_000,
        "the response was not compressed: {} bytes",
        bytes.len()
    );

    let spans = exporter.get_finished_spans()?;
    let request = request_of(&spans, "/gzip");
    let body = body_of(&spans, request)
        .ok_or_else(|| anyhow::anyhow!("no http.response.body span: {spans:?}"))?;
    // The span counted the compressed bytes: the compressed stream flowed through it, so the
    // compression ran inside the span.
    assert_eq!(
        attr(body, "http.response.body.size").as_deref(),
        Some(bytes.len().to_string()).as_deref()
    );
    assert!(
        attr(body, "busy_ns").is_some_and(|v| v.parse::<u64>().unwrap() > 0),
        "no CPU time inside the body span: {body:?}"
    );
    Ok(())
}
