//! Container-backed test of the SQL query spans (task 3.1 of the change
//! `sql-query-spans`): the layers of the production wiring (`otel::trace_layer` filtered by
//! `RUST_LOG`, `otel::queries_layer` with its own filter) on the subscriber of
//! `df_telemetry::logging`, a real PostgreSQL from `df-test-postgres` and the pool of
//! `df_db::connect_pool` with one connection.
//!
//! It needs a container socket, so it runs in CI and not in a sandbox without one.

#![expect(clippy::disallowed_methods, reason = "test fixtures")]
#![expect(
    clippy::unwrap_used,
    reason = "helper functions of an integration test"
)]

use std::io::Write as _;
use std::time::Duration;

use df_core::config::{DatabaseConfig, MigrateRoleConfig};
use df_telemetry::logging::{ExtraLayers, LogFormat};
use df_telemetry::otel::{queries_layer, trace_layer};
use df_telemetry::testing::{Captured, buffer, dispatch};
use opentelemetry::trace::SpanKind;
use opentelemetry_sdk::trace::{InMemorySpanExporter, Sampler, SdkTracerProvider, SpanData};
use sqlx::PgPool;
use tempfile::NamedTempFile;
use tracing::Instrument as _;

/// The production wiring with an in-memory exporter; `out` captures the log.
fn telemetry() -> (tracing::Dispatch, Captured, InMemorySpanExporter) {
    let exporter = InMemorySpanExporter::default();
    let provider = SdkTracerProvider::builder()
        .with_simple_exporter(exporter.clone())
        .with_sampler(Sampler::ParentBased(Box::new(Sampler::AlwaysOn)))
        .build();
    let (out, writer) = buffer();
    let extra = ExtraLayers {
        rust_log: vec![trace_layer(&provider)],
        own_filter: vec![queries_layer(&provider)],
    };
    (
        dispatch(LogFormat::Json, None, writer, extra),
        out,
        exporter,
    )
}

fn attr(span: &SpanData, key: &str) -> Option<String> {
    span.attributes
        .iter()
        .find(|kv| kv.key.as_str() == key)
        .map(|kv| kv.value.to_string())
}

/// A pool of `df_db::connect_pool` with one connection to a fresh database of the test server.
async fn one_connection_pool() -> PgPool {
    let server = df_test_postgres::server().await;
    let admin = server.database().await;
    let (database,): (String,) = sqlx::query_as("SELECT current_database()")
        .fetch_one(&admin)
        .await
        .unwrap();
    let mut password = NamedTempFile::new().unwrap();
    writeln!(password, "postgres").unwrap();
    df_db::connect_pool(&DatabaseConfig {
        host: server.host().to_string(),
        port: server.port(),
        database,
        user: "postgres".to_string(),
        password_file: password.path().to_path_buf(),
        schema: "public".to_string(),
        max_connections: 1,
        migrate: MigrateRoleConfig::default(),
    })
    .await
    .unwrap()
}

/// The parent span of `span`, which must be the `http.request` span of its phase.
fn request_span<'a>(spans: &'a [SpanData], span: &SpanData) -> &'a SpanData {
    let request = spans
        .iter()
        .find(|s| s.span_context.span_id() == span.parent_span_id)
        .expect("the span has no parent");
    assert_eq!(request.name, "http.request");
    request
}

/// "Query outside of a span": a real query while no span is active gets no span. It also warms
/// the one connection of the pool for the phases below.
async fn outside_of_a_span(pool: &PgPool, exporter: &InMemorySpanExporter) {
    sqlx::query("SELECT 0").fetch_one(pool).await.unwrap();
    assert!(
        exporter.get_finished_spans().unwrap().is_empty(),
        "a query outside of a span got a span"
    );
}

/// "Queries of a view" and "Bound values": two real queries inside one request span.
async fn queries_of_a_view(pool: &PgPool, exporter: &InMemorySpanExporter) {
    async {
        sqlx::query("SELECT 1").fetch_one(pool).await.unwrap();
        sqlx::query("SELECT $1::text AS v WHERE $1::text = $1::text")
            .bind("binding-secret")
            .fetch_one(pool)
            .await
            .unwrap();
    }
    .instrument(tracing::info_span!("http.request"))
    .await;

    let spans = exporter.get_finished_spans().unwrap();
    let short = spans
        .iter()
        .find(|s| attr(s, "db.query.text").as_deref() == Some("SELECT 1"))
        .expect("no span for SELECT 1");
    let request = request_span(&spans, short);
    let queries: Vec<_> = spans
        .iter()
        .filter(|s| {
            s.parent_span_id == request.span_context.span_id() && attr(s, "db.query.text").is_some()
        })
        .collect();
    assert_eq!(queries.len(), 2, "{spans:?}");
    for query in &queries {
        assert_eq!(
            query.span_context.trace_id(),
            request.span_context.trace_id()
        );
        assert_eq!(query.span_kind, SpanKind::Client);
        assert_eq!(attr(query, "db.system.name").as_deref(), Some("postgresql"));
        assert!(
            query.start_time >= request.start_time && query.end_time <= request.end_time,
            "the query span is not inside its request: {spans:?}"
        );
    }
    assert_eq!(
        attr(short, "db.response.returned_rows").as_deref(),
        Some("1")
    );
    let bound = queries
        .iter()
        .find(|s| s.span_context.span_id() != short.span_context.span_id())
        .unwrap();
    let text = attr(bound, "db.query.text").unwrap();
    assert!(text.contains("$1"), "the placeholder is missing: {text}");
    assert!(text.contains("WHERE"), "not the full statement: {text}");
    assert!(
        !text.contains("binding-secret"),
        "the span leaked a bound value: {text}"
    );
    assert_eq!(
        attr(bound, "db.response.returned_rows").as_deref(),
        Some("1")
    );
    // The second query starts after the first one ends.
    assert!(bound.start_time >= short.end_time, "{spans:?}");
}

/// "Busy pool": the one connection is held outside the span, the query waits ~50 ms for it.
async fn busy_pool(pool: &PgPool, exporter: &InMemorySpanExporter) {
    let held = pool.acquire().await.unwrap();
    let query = async {
        sqlx::query("SELECT 2").fetch_one(pool).await.unwrap();
    }
    .instrument(tracing::info_span!("http.request"));
    let release = async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        drop(held);
    };
    tokio::join!(query, release);

    let spans = exporter.get_finished_spans().unwrap();
    let waiting = spans
        .iter()
        .find(|s| attr(s, "db.query.text").as_deref() == Some("SELECT 2"))
        .expect("no span for SELECT 2");
    let request = request_span(&spans, waiting);
    let wait = spans
        .iter()
        .find(|s| s.name == "db.acquire" && s.parent_span_id == request.span_context.span_id())
        .expect("no wait span for the busy pool");
    assert_eq!(wait.span_kind, SpanKind::Client);
    let waited = wait.end_time.duration_since(wait.start_time).unwrap();
    assert!(
        waited >= Duration::from_millis(40) && waited <= Duration::from_secs(5),
        "the wait span does not cover the ~50 ms wait: {waited:?}"
    );
    // The wait ends before the query starts.
    assert!(waiting.start_time >= wait.end_time, "{spans:?}");
}

#[tokio::test(flavor = "current_thread")]
async fn sql_query_spans_with_a_real_database() {
    let (dispatch, out, exporter) = telemetry();
    // A thread-local default on a current-thread runtime: every poll stays on this thread, so
    // the `sqlx` events see this dispatcher and the span that is entered at that moment.
    let _guard = tracing::dispatcher::set_default(&dispatch);

    let pool = one_connection_pool().await;
    outside_of_a_span(&pool, &exporter).await;
    queries_of_a_view(&pool, &exporter).await;
    busy_pool(&pool, &exporter).await;

    // "Default log level": the queries and the wait produced spans, but no log line.
    let text = out.text();
    assert!(!text.contains("SELECT"), "the log gained a query: {text}");
    assert!(
        !text.contains("binding-secret"),
        "the log leaked a bound value: {text}"
    );
}
