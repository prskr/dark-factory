//! Spans for the SQL queries and the waits for a connection that `sqlx` reports (design D1 of
//! `sql-query-spans`).
//!
//! `sqlx` emits one event per finished query (target `sqlx::query`) with the summary, the
//! statement, the rows returned and the elapsed seconds. This layer turns the event into a
//! child span of the current OpenTelemetry span, with the real start (`now - elapsed`) and
//! duration, without touching the log: the layer keeps its own filter, so the events reach it
//! whatever `RUST_LOG` says (design D2).

use std::borrow::Cow;
use std::time::{Duration, SystemTime};

use opentelemetry::trace::{
    Span as _, SpanBuilder, SpanKind, TraceContextExt as _, TracerProvider as _,
};
use opentelemetry::{Context as OtelContext, KeyValue};
use opentelemetry_sdk::trace::{SdkTracerProvider, Tracer};
use tracing::field::{Field, Visit};
use tracing::level_filters::LevelFilter;
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::filter::filter_fn;
use tracing_subscriber::layer::{Context, Layer};

use crate::logging::BoxedLayer;

/// The target of the `sqlx` event that reports a finished query.
pub(super) const QUERY_TARGET: &str = "sqlx::query";

/// The target of the `sqlx` event that reports a wait for a connection of the pool.
pub(super) const ACQUIRE_TARGET: &str = "sqlx::pool::acquire";

/// A wait for a connection shorter than this gets no span.
const MIN_WAIT: Duration = Duration::from_millis(1);

/// The layer that turns the `sqlx` events into spans, with the tracer of `provider`. Boxed
/// with its own filter: the two `sqlx` targets from DEBUG, independent of `RUST_LOG`. The max
/// level hint keeps TRACE callsites disabled process-wide (tracing-core falls back to TRACE
/// when a layer gives no hint).
pub fn queries_layer(provider: &SdkTracerProvider) -> BoxedLayer {
    SqlxSpans {
        tracer: provider.tracer(super::TRACER_NAME),
    }
    .with_filter(
        filter_fn(|meta| {
            matches!(meta.target(), QUERY_TARGET | ACQUIRE_TARGET) && meta.level() <= &Level::DEBUG
        })
        .with_max_level_hint(LevelFilter::DEBUG),
    )
    .boxed()
}

/// The layer that turns the `sqlx` events into child spans of the current span.
struct SqlxSpans {
    tracer: Tracer,
}

impl<S: Subscriber> Layer<S> for SqlxSpans {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        // The parent is the span that is entered on this thread (context activation of the
        // OpenTelemetry layer). Without one the event gets no span of its own.
        let parent = OtelContext::current();
        if !parent.span().span_context().is_valid() {
            return;
        }
        let mut fields = SqlxFields::default();
        event.record(&mut fields);
        match event.metadata().target() {
            QUERY_TARGET => self.query_span(&parent, fields),
            ACQUIRE_TARGET => self.wait_span(&parent, fields),
            _ => {}
        }
    }
}

impl SqlxSpans {
    /// The span of a finished query: the name from the summary, the text and the rows returned.
    fn query_span(&self, parent: &OtelContext, fields: SqlxFields) {
        let Some(elapsed_secs) = fields.elapsed_secs else {
            return;
        };
        // `sqlx` leaves `db.statement` empty when the summary is already the whole text, and
        // wraps the full text in blank lines otherwise.
        let statement = fields.db_statement.trim();
        let text = if statement.is_empty() {
            fields.summary.as_str()
        } else {
            statement
        };
        let mut attributes = vec![
            KeyValue::new("db.system.name", "postgresql"),
            KeyValue::new("db.query.text", text.to_string()),
        ];
        if let Some(rows) = fields.rows_returned {
            attributes.push(KeyValue::new("db.response.returned_rows", rows));
        }
        self.span(parent, Cow::Owned(fields.summary), elapsed_secs, attributes);
    }

    /// The span of a wait for a connection; a shorter wait than `MIN_WAIT` gets none.
    fn wait_span(&self, parent: &OtelContext, fields: SqlxFields) {
        let Some(wait_secs) = fields.acquired_after_secs else {
            return;
        };
        if wait_secs < MIN_WAIT.as_secs_f64() {
            return;
        }
        self.span(
            parent,
            Cow::Borrowed("db.acquire"),
            wait_secs,
            vec![KeyValue::new("db.system.name", "postgresql")],
        );
    }

    /// A client span that starts `secs` ago and ends now, as a child of `parent`. The sampler
    /// of the provider decides with the parent: a request that is not sampled exports no spans
    /// either. An invalid `secs` (negative, not finite) or a start before the unix epoch gets
    /// no span instead of a panic: `sqlx` measures the times itself.
    fn span(
        &self,
        parent: &OtelContext,
        name: Cow<'static, str>,
        secs: f64,
        attributes: Vec<KeyValue>,
    ) {
        let end = SystemTime::now();
        let Ok(elapsed) = Duration::try_from_secs_f64(secs) else {
            return;
        };
        let Some(start) = end.checked_sub(elapsed) else {
            return;
        };
        let builder = SpanBuilder::from_name(name)
            .with_kind(SpanKind::Client)
            .with_start_time(start)
            .with_attributes(attributes);
        let mut span = builder.start_with_context(&self.tracer, parent);
        span.end();
    }
}

/// The fields of the `sqlx` events this layer reads.
#[derive(Default)]
struct SqlxFields {
    summary: String,
    db_statement: String,
    rows_returned: Option<i64>,
    elapsed_secs: Option<f64>,
    acquired_after_secs: Option<f64>,
}

impl Visit for SqlxFields {
    fn record_str(&mut self, field: &Field, value: &str) {
        match field.name() {
            "summary" => self.summary = value.to_string(),
            "db.statement" => self.db_statement = value.to_string(),
            _ => {}
        }
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        if field.name() == "rows_returned" {
            self.rows_returned = i64::try_from(value).ok();
        }
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        if field.name() == "rows_returned" {
            self.rows_returned = Some(value);
        }
    }

    fn record_f64(&mut self, field: &Field, value: f64) {
        match field.name() {
            "elapsed_secs" => self.elapsed_secs = Some(value),
            "acquired_after_secs" => self.acquired_after_secs = Some(value),
            _ => {}
        }
    }

    fn record_debug(&mut self, _field: &Field, _value: &dyn std::fmt::Debug) {}
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use opentelemetry::trace::SpanKind;
    use opentelemetry_sdk::trace::{InMemorySpanExporter, Sampler, SdkTracerProvider, SpanData};
    use tracing::Level;
    use tracing::level_filters::LevelFilter;
    use tracing_subscriber::EnvFilter;

    use super::queries_layer;
    use crate::logging::{self, ExtraLayers, LogFormat};
    use crate::otel::trace_layer;
    use crate::testing::{Captured, buffer};

    /// The subscriber of a test: the log, the span layer and the query layer, exporting into
    /// the in-memory exporter. `raw` is the `RUST_LOG` value.
    fn test_subscriber(
        exporter: &InMemorySpanExporter,
        sampler: Sampler,
        raw: Option<&str>,
    ) -> (tracing::Dispatch, Captured, SdkTracerProvider) {
        let provider = SdkTracerProvider::builder()
            .with_simple_exporter(exporter.clone())
            .with_sampler(sampler)
            .build();
        let (out, writer) = buffer();
        let extra = ExtraLayers {
            rust_log: vec![trace_layer(&provider)],
            own_filter: vec![queries_layer(&provider)],
        };
        (
            logging::build(LogFormat::Json, raw, writer, extra),
            out,
            provider,
        )
    }

    fn always_on() -> Sampler {
        Sampler::ParentBased(Box::new(Sampler::AlwaysOn))
    }

    fn attr(span: &SpanData, key: &str) -> Option<String> {
        span.attributes
            .iter()
            .find(|kv| kv.key.as_str() == key)
            .map(|kv| kv.value.to_string())
    }

    #[test]
    fn queries_of_a_view_are_child_spans_with_text_rows_and_duration() {
        let exporter = InMemorySpanExporter::default();
        let (dispatch, _out, _provider) = test_subscriber(&exporter, always_on(), None);
        tracing::dispatcher::with_default(&dispatch, || {
            tracing::info_span!("http.request").in_scope(|| {
                // A short query: the summary is the whole text, `db.statement` is empty.
                tracing::event!(
                    target: "sqlx::query",
                    Level::DEBUG,
                    summary = "SELECT 1",
                    db.statement = "",
                    rows_returned = 1u64,
                    elapsed_secs = 0.05
                );
                // A long query: `db.statement` carries the full text in blank lines.
                tracing::event!(
                    target: "sqlx::query",
                    Level::DEBUG,
                    summary = "SELECT id, name FROM tasks …",
                    db.statement = "\n\nSELECT id, name FROM tasks WHERE id = $1\n",
                    rows_returned = 3u64,
                    elapsed_secs = 0.0
                );
            });
        });

        let spans = exporter.get_finished_spans().unwrap();
        assert_eq!(spans.len(), 3, "{spans:?}");
        let request = spans.iter().find(|s| s.name == "http.request").unwrap();
        let queries: Vec<_> = spans.iter().filter(|s| s.name != "http.request").collect();
        assert_eq!(queries.len(), 2, "{spans:?}");
        for query in &queries {
            assert_eq!(query.parent_span_id, request.span_context.span_id());
            assert_eq!(
                query.span_context.trace_id(),
                request.span_context.trace_id()
            );
            assert_eq!(query.span_kind, SpanKind::Client);
            assert_eq!(attr(query, "db.system.name").as_deref(), Some("postgresql"));
        }
        let short = queries.iter().find(|s| s.name == "SELECT 1").unwrap();
        assert_eq!(attr(short, "db.query.text").as_deref(), Some("SELECT 1"));
        assert_eq!(
            attr(short, "db.response.returned_rows").as_deref(),
            Some("1")
        );
        let duration = short.end_time.duration_since(short.start_time).unwrap();
        assert!(
            duration >= Duration::from_millis(49) && duration <= Duration::from_secs(1),
            "{duration:?}"
        );
        let long = queries.iter().find(|s| s.name != "SELECT 1").unwrap();
        assert_eq!(long.name, "SELECT id, name FROM tasks …");
        assert_eq!(
            attr(long, "db.query.text").as_deref(),
            Some("SELECT id, name FROM tasks WHERE id = $1")
        );
        assert_eq!(
            attr(long, "db.response.returned_rows").as_deref(),
            Some("3")
        );
        // The second query starts after the first one ends.
        assert!(long.start_time >= short.end_time, "{spans:?}");
    }

    #[test]
    fn a_query_outside_of_a_span_gets_no_span() {
        let exporter = InMemorySpanExporter::default();
        let (dispatch, _out, _provider) = test_subscriber(&exporter, always_on(), None);
        tracing::dispatcher::with_default(&dispatch, || {
            tracing::event!(
                target: "sqlx::query",
                Level::DEBUG,
                summary = "SELECT 1",
                db.statement = "",
                rows_returned = 1u64,
                elapsed_secs = 0.05
            );
        });
        let spans = exporter.get_finished_spans().unwrap();
        assert!(spans.is_empty(), "{spans:?}");
    }

    #[test]
    fn a_request_that_is_not_sampled_exports_no_query_spans() {
        let exporter = InMemorySpanExporter::default();
        let sampler = Sampler::ParentBased(Box::new(Sampler::AlwaysOff));
        let (dispatch, _out, _provider) = test_subscriber(&exporter, sampler, None);
        tracing::dispatcher::with_default(&dispatch, || {
            tracing::info_span!("http.request").in_scope(|| {
                tracing::event!(
                    target: "sqlx::query",
                    Level::DEBUG,
                    summary = "SELECT 1",
                    db.statement = "",
                    rows_returned = 1u64,
                    elapsed_secs = 0.05
                );
            });
        });
        let spans = exporter.get_finished_spans().unwrap();
        assert!(spans.is_empty(), "{spans:?}");
    }

    #[test]
    fn default_log_level_exports_the_query_span_without_a_log_line() {
        let exporter = InMemorySpanExporter::default();
        let (dispatch, out, _provider) = test_subscriber(&exporter, always_on(), None);
        tracing::dispatcher::with_default(&dispatch, || {
            tracing::info_span!("http.request").in_scope(|| {
                tracing::event!(
                    target: "sqlx::query",
                    Level::DEBUG,
                    summary = "SELECT 1",
                    db.statement = "",
                    rows_returned = 1u64,
                    elapsed_secs = 0.01
                );
            });
        });
        let spans = exporter.get_finished_spans().unwrap();
        assert_eq!(spans.len(), 2, "{spans:?}");
        let text = out.text();
        assert!(!text.contains("SELECT 1"), "{text}");
    }

    #[test]
    fn a_wait_for_a_connection_of_50_ms_is_a_span() {
        let exporter = InMemorySpanExporter::default();
        let (dispatch, _out, _provider) = test_subscriber(&exporter, always_on(), None);
        tracing::dispatcher::with_default(&dispatch, || {
            tracing::info_span!("http.request").in_scope(|| {
                tracing::event!(
                    target: "sqlx::pool::acquire",
                    Level::DEBUG,
                    acquired_after_secs = 0.05,
                    "acquired connection"
                );
            });
        });
        let spans = exporter.get_finished_spans().unwrap();
        assert_eq!(spans.len(), 2, "{spans:?}");
        let request = spans.iter().find(|s| s.name == "http.request").unwrap();
        let wait = spans.iter().find(|s| s.name == "db.acquire").unwrap();
        assert_eq!(wait.parent_span_id, request.span_context.span_id());
        assert_eq!(wait.span_kind, SpanKind::Client);
        assert_eq!(attr(wait, "db.system.name").as_deref(), Some("postgresql"));
        let duration = wait.end_time.duration_since(wait.start_time).unwrap();
        assert!(
            duration >= Duration::from_millis(49) && duration <= Duration::from_secs(1),
            "{duration:?}"
        );
    }

    #[test]
    fn a_free_connection_gets_no_wait_span() {
        let exporter = InMemorySpanExporter::default();
        let (dispatch, _out, _provider) = test_subscriber(&exporter, always_on(), None);
        tracing::dispatcher::with_default(&dispatch, || {
            tracing::info_span!("http.request").in_scope(|| {
                tracing::event!(
                    target: "sqlx::pool::acquire",
                    Level::DEBUG,
                    acquired_after_secs = 0.0005,
                    "acquired connection"
                );
            });
        });
        let spans = exporter.get_finished_spans().unwrap();
        assert_eq!(spans.len(), 1, "{spans:?}");
        assert_eq!(spans[0].name, "http.request");
    }

    #[test]
    fn a_slow_query_is_in_the_trace_once_as_a_span_and_in_the_log_once() {
        let exporter = InMemorySpanExporter::default();
        let (dispatch, out, _provider) = test_subscriber(&exporter, always_on(), None);
        tracing::dispatcher::with_default(&dispatch, || {
            tracing::info_span!("http.request").in_scope(|| {
                // A slow query: `sqlx` emits it at WARN, which the log at the default level
                // shows and the span layer would also record as an event on the parent span.
                tracing::event!(
                    target: "sqlx::query",
                    Level::WARN,
                    summary = "SELECT id, name FROM tasks …",
                    db.statement = "\n\nSELECT id, name FROM tasks WHERE id = $1\n",
                    rows_returned = 3u64,
                    elapsed_secs = 1.5,
                    "slow statement: execution time exceeded alert threshold"
                );
            });
        });
        let spans = exporter.get_finished_spans().unwrap();
        assert_eq!(spans.len(), 2, "{spans:?}");
        let request = spans.iter().find(|s| s.name == "http.request").unwrap();
        assert!(
            request.events.events.is_empty(),
            "the slow query reached the span layer as an event: {:?}",
            request.events
        );
        let text = out.text();
        assert_eq!(text.matches("slow statement").count(), 1, "{text}");
    }

    #[test]
    fn a_query_with_an_invalid_elapsed_time_gets_no_span() {
        let exporter = InMemorySpanExporter::default();
        let (dispatch, _out, _provider) = test_subscriber(&exporter, always_on(), None);
        tracing::dispatcher::with_default(&dispatch, || {
            tracing::info_span!("http.request").in_scope(|| {
                // Negative, non-finite and huge values must not panic: `sqlx` measures the
                // times itself, and a panic here would take the process down for every query.
                for elapsed_secs in [-1.0, f64::NAN, f64::INFINITY, 1e19] {
                    tracing::event!(
                        target: "sqlx::query",
                        Level::DEBUG,
                        summary = "SELECT 1",
                        db.statement = "",
                        rows_returned = 1u64,
                        elapsed_secs = elapsed_secs
                    );
                }
            });
        });
        let spans = exporter.get_finished_spans().unwrap();
        assert_eq!(spans.len(), 1, "{spans:?}");
        assert_eq!(spans[0].name, "http.request");
    }

    #[test]
    fn the_subscriber_hints_debug_as_its_max_level() {
        let exporter = InMemorySpanExporter::default();
        let provider = SdkTracerProvider::builder()
            .with_simple_exporter(exporter)
            .with_sampler(always_on())
            .build();
        let extra = ExtraLayers {
            rust_log: vec![trace_layer(&provider)],
            own_filter: vec![queries_layer(&provider)],
        };
        let subscriber = logging::subscriber(
            LogFormat::Json,
            EnvFilter::new("info"),
            std::io::sink,
            extra,
        );
        // Without a hint from every layer tracing assumes TRACE and keeps every TRACE
        // callsite enabled process-wide (tracing-core, callsite.rs: rebuild_interest).
        assert_eq!(
            subscriber.max_level_hint(),
            Some(LevelFilter::DEBUG),
            "a layer without a max level hint keeps TRACE callsites enabled"
        );
    }
}
