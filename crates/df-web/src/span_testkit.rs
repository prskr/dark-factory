//! Span assertions for tests: a thread-default dispatcher that exports the spans created on
//! the calling thread into an in-memory exporter, and the lock that serializes the tests that
//! install one.

use std::sync::{Mutex, OnceLock};

/// A dispatcher that exports the spans created on the calling thread into an in-memory
/// exporter, the span layer filtered by `rust_log` like `RUST_LOG` filters it in a binary.
/// Set it as the thread default with `tracing::dispatcher::set_default`; the returned provider
/// must outlive the reads of the exporter. Hold [`span_test_lock`] for the whole test, before
/// calling this.
pub(crate) fn span_dispatch(
    rust_log: &str,
) -> (
    tracing::Dispatch,
    opentelemetry_sdk::trace::InMemorySpanExporter,
    opentelemetry_sdk::trace::SdkTracerProvider,
) {
    // The process-wide dispatcher must exist before this one: its creation rebuilds the
    // callsite interest cache with it alive.
    interest_dispatch();
    let exporter = opentelemetry_sdk::trace::InMemorySpanExporter::default();
    let provider = opentelemetry_sdk::trace::SdkTracerProvider::builder()
        .with_simple_exporter(exporter.clone())
        .build();
    let extra = df_telemetry::logging::ExtraLayers {
        rust_log: vec![df_telemetry::otel::trace_layer(&provider)],
        own_filter: Vec::new(),
    };
    let (_log, writer) = df_telemetry::testing::buffer();
    let dispatch = df_telemetry::testing::dispatch(
        df_telemetry::logging::LogFormat::Json,
        Some(rust_log),
        writer,
        extra,
    );
    (dispatch, exporter, provider)
}

/// The dispatcher that keeps the callsite interest cache of tracing-core permissive for the
/// whole test process. tracing caches per callsite which dispatchers enable it: with at most
/// one live dispatcher a new callsite asks only the default dispatcher of the thread that
/// reaches it first (`Rebuilder::JustOne`), so a thread without a subscriber caches the
/// callsite as disabled for the whole process, and the cache combines the live dispatchers
/// with `and`, so one test's `rust_log` filter can disable another test's callsites. This
/// dispatcher enables everything and never dies: while a test dispatcher is alive a new
/// callsite asks it too, and no filter vetoes another's while the span tests are serialized by
/// [`span_test_lock`]. It is never any thread's default, so it only shapes the cache.
fn interest_dispatch() -> &'static tracing::Dispatch {
    static DISPATCH: OnceLock<tracing::Dispatch> = OnceLock::new();
    DISPATCH.get_or_init(|| {
        let (_captured, writer) = df_telemetry::testing::buffer();
        df_telemetry::testing::dispatch(
            df_telemetry::logging::LogFormat::Json,
            Some("trace"),
            writer,
            df_telemetry::logging::ExtraLayers {
                rust_log: Vec::new(),
                own_filter: Vec::new(),
            },
        )
    })
}

/// Serializes the tests that install a thread-default dispatcher. The callsite interest cache
/// is process-wide and combines the interests of all live dispatchers with `and`, so two span
/// tests with different `rust_log` filters would disable each other's callsites. Declare the
/// guard before the dispatcher, so it drops after it.
pub(crate) fn span_test_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The value of the attribute `key` of `span` as a string.
pub(crate) fn span_attr(span: &opentelemetry_sdk::trace::SpanData, key: &str) -> Option<String> {
    span.attributes
        .iter()
        .find(|kv| kv.key.as_str() == key)
        .map(|kv| kv.value.to_string())
}
