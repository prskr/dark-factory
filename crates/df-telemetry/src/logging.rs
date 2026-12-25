//! Log format and level selection (`DF_LOG_FORMAT`, `RUST_LOG`) shared by all binaries.

use tracing::Subscriber;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::SubscriberExt as _;
use tracing_subscriber::{EnvFilter, Layer, Registry};

/// Level used when `RUST_LOG` is unset, empty or invalid.
const DEFAULT_LEVEL: &str = "info";

/// An extra layer on the base registry, e.g. the OpenTelemetry span exporter.
pub type BoxedLayer = Box<dyn Layer<Registry> + Send + Sync>;

/// The layers a binary adds to the subscriber, and the filter each one gets.
///
/// Every layer carries its own filter (design D2 of `sql-query-spans`): the log layer and the
/// layers in [`ExtraLayers::rust_log`] are filtered by `RUST_LOG`, a layer in
/// [`ExtraLayers::own_filter`] keeps the filter it was built with and so can see events the log
/// level hides.
#[derive(Default)]
pub struct ExtraLayers {
    /// Layers filtered by `RUST_LOG` like the log itself (the OpenTelemetry span layer).
    pub rust_log: Vec<BoxedLayer>,
    /// Layers that keep their own filter (the SQL query spans).
    pub own_filter: Vec<BoxedLayer>,
}

/// Output format of log events.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "clap", derive(clap::ValueEnum))]
pub enum LogFormat {
    /// Human-readable lines.
    Text,
    /// One JSON object per line.
    Json,
}

impl LogFormat {
    /// The `DF_LOG_FORMAT` value of this format.
    pub fn as_str(self) -> &'static str {
        match self {
            LogFormat::Text => "text",
            LogFormat::Json => "json",
        }
    }
}

/// Installs the global subscriber, writing to stdout.
pub fn init_tracing(format: LogFormat, extra: ExtraLayers) {
    let raw = std::env::var("RUST_LOG").ok();
    // Fails only when a subscriber is already installed, which is fine.
    tracing::dispatcher::set_global_default(build(format, raw.as_deref(), std::io::stdout, extra))
        .ok();
}

/// Builds the dispatcher for the `RUST_LOG` value `raw`. An invalid value falls back to `info`
/// and is reported as a WARN through the new dispatcher.
pub(crate) fn build<W>(
    format: LogFormat,
    raw: Option<&str>,
    writer: W,
    extra: ExtraLayers,
) -> tracing::Dispatch
where
    W: for<'a> MakeWriter<'a> + Send + Sync + 'static,
{
    let (filter, invalid) = resolve_filter(raw);
    let dispatch = tracing::Dispatch::new(subscriber(format, filter, writer, extra));
    if let Some(value) = invalid {
        tracing::dispatcher::with_default(&dispatch, || {
            tracing::warn!(RUST_LOG = %value, "invalid RUST_LOG, falling back to info");
        });
    }
    dispatch
}

/// Resolves the filter; the second value is the rejected `RUST_LOG` if it was invalid.
fn resolve_filter(raw: Option<&str>) -> (EnvFilter, Option<String>) {
    match raw.map(str::trim).filter(|v| !v.is_empty()) {
        None => (EnvFilter::new(DEFAULT_LEVEL), None),
        Some(v) => match EnvFilter::try_new(v) {
            Ok(f) => (f, None),
            Err(_) => (EnvFilter::new(DEFAULT_LEVEL), Some(v.to_string())),
        },
    }
}

pub(crate) fn subscriber<W>(
    format: LogFormat,
    filter: EnvFilter,
    writer: W,
    extra: ExtraLayers,
) -> Box<dyn Subscriber + Send + Sync>
where
    W: for<'a> MakeWriter<'a> + Send + Sync + 'static,
{
    let fmt = tracing_subscriber::fmt::layer()
        .with_target(true)
        .with_writer(writer);
    // One `Vec` adds all extra layers to the registry in a single step; each carries its own
    // filter, so a layer can see events the others hide (design D2 of `sql-query-spans`).
    // Without extra layers the `Vec` stays `None`: an empty `Vec` reports `Interest::never()`
    // for every callsite and would disable all events.
    let mut layers = extra.own_filter;
    layers.extend(
        extra
            .rust_log
            .into_iter()
            .map(|layer| layer.with_filter(filter.clone()).boxed()),
    );
    let layers = (!layers.is_empty()).then_some(layers);
    let base = tracing_subscriber::registry().with(layers);
    match format {
        LogFormat::Text => Box::new(base.with(fmt.with_filter(filter))),
        LogFormat::Json => Box::new(base.with(fmt.json().with_filter(filter))),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use tracing::{Event, Level, Subscriber};
    use tracing_subscriber::filter::filter_fn;
    use tracing_subscriber::layer::Context;

    use super::*;
    use crate::testing::{buffer, capture};

    /// A layer that records the target and level of every event it sees.
    type Events = Arc<Mutex<Vec<(String, Level)>>>;

    struct Recorder {
        events: Events,
    }

    impl Recorder {
        fn new() -> (Self, Events) {
            let events = Arc::new(Mutex::new(Vec::new()));
            (
                Self {
                    events: Arc::clone(&events),
                },
                events,
            )
        }

        fn saw(events: &Events, target: &str, level: Level) -> bool {
            events
                .lock()
                .unwrap()
                .iter()
                .any(|(t, l)| t == target && *l == level)
        }
    }

    impl<S: Subscriber> Layer<S> for Recorder {
        fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
            let meta = event.metadata();
            self.events
                .lock()
                .unwrap()
                .push((meta.target().to_string(), *meta.level()));
        }
    }

    #[test]
    fn format_names_are_the_env_values() {
        assert_eq!(LogFormat::Text.as_str(), "text");
        assert_eq!(LogFormat::Json.as_str(), "json");
    }

    #[test]
    fn json_event_has_timestamp_level_and_message() -> anyhow::Result<()> {
        let (out, _guard) = capture("info");
        tracing::info!(run_id = "r1", "hello");
        let line = out.text();
        let v: serde_json::Value = serde_json::from_str(line.trim())?;
        assert!(v["timestamp"].is_string());
        assert_eq!(v["level"], "INFO");
        assert_eq!(v["fields"]["message"], "hello");
        assert_eq!(v["fields"]["run_id"], "r1");
        Ok(())
    }

    #[test]
    fn invalid_or_empty_level_falls_back_to_info() {
        assert!(resolve_filter(None).1.is_none());
        assert!(resolve_filter(Some("  ")).1.is_none());
        assert!(resolve_filter(Some("info,dark_factory=debug")).1.is_none());
        assert_eq!(
            resolve_filter(Some("dark_factory=loud")).1.as_deref(),
            Some("dark_factory=loud")
        );
    }

    #[test]
    fn invalid_level_logs_at_info_and_warns_naming_rust_log() -> anyhow::Result<()> {
        let (out, writer) = buffer();
        let dispatch = build(
            LogFormat::Json,
            Some("dark_factory=loud"),
            writer,
            ExtraLayers::default(),
        );
        tracing::dispatcher::with_default(&dispatch, || {
            tracing::info!("visible");
            tracing::debug!("hidden");
        });
        let text = out.text();
        let lines: Vec<serde_json::Value> = text
            .lines()
            .map(serde_json::from_str)
            .collect::<Result<_, _>>()?;
        assert_eq!(lines.len(), 2, "{text}");
        assert_eq!(lines[0]["level"], "WARN");
        assert!(lines[0]["fields"].get("RUST_LOG").is_some());
        assert_eq!(lines[1]["fields"]["message"], "visible");
        Ok(())
    }

    #[test]
    fn default_level_writes_info_but_not_debug() {
        let (out, writer) = buffer();
        let dispatch = build(LogFormat::Json, None, writer, ExtraLayers::default());
        tracing::dispatcher::with_default(&dispatch, || {
            tracing::info!("visible");
            tracing::debug!("hidden");
        });
        let text = out.text();
        assert!(
            text.contains("visible") && !text.contains("hidden"),
            "{text}"
        );
    }

    #[test]
    fn a_layer_with_its_own_filter_sees_debug_events_the_log_hides() {
        let (out, writer) = buffer();
        let (own, own_events) = Recorder::new();
        let (span, span_events) = Recorder::new();
        let extra = ExtraLayers {
            rust_log: vec![span.boxed()],
            own_filter: vec![
                own.with_filter(filter_fn(|meta| {
                    meta.target() == "sqlx::query" && meta.level() <= &Level::DEBUG
                }))
                .boxed(),
            ],
        };
        let dispatch = build(LogFormat::Json, None, writer, extra);
        tracing::dispatcher::with_default(&dispatch, || {
            tracing::event!(target: "sqlx::query", Level::DEBUG, "query finished");
            tracing::info!(target: "app", "request done");
        });
        // The layer with its own filter sees the DEBUG event, the `RUST_LOG` layer does not.
        assert!(
            Recorder::saw(&own_events, "sqlx::query", Level::DEBUG),
            "own-filter layer missed the DEBUG event: {own_events:?}"
        );
        assert!(
            !Recorder::saw(&span_events, "sqlx::query", Level::DEBUG),
            "RUST_LOG layer saw the DEBUG event: {span_events:?}"
        );
        assert!(
            Recorder::saw(&span_events, "app", Level::INFO),
            "RUST_LOG layer missed the info event: {span_events:?}"
        );
        // The log has no line for the query, but one for the request.
        let text = out.text();
        assert!(!text.contains("query finished"), "{text}");
        assert!(text.contains("request done"), "{text}");
    }
}
