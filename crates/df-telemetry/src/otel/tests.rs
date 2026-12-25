//! Tests of the OpenTelemetry setup of `otel.rs`.

use anyhow::{Context as _, Result};
use opentelemetry::logs::AnyValue;
use opentelemetry::metrics::MeterProvider as _;
use opentelemetry::trace::Tracer as _;
use opentelemetry_sdk::error::OTelSdkResult;
use opentelemetry_sdk::logs::InMemoryLogExporter;
use opentelemetry_sdk::metrics::InMemoryMetricExporter;
use opentelemetry_sdk::trace::{InMemorySpanExporter, SpanData};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tracing::Level;
use tracing_subscriber::layer::SubscriberExt as _;

use super::*;
use crate::logging::{ExtraLayers, LogFormat};
use crate::testing::buffer;

/// The variables that select the OTLP transport: the general one first, then the
/// per-signal ones.
const PROTOCOL_VARS: [&str; 4] = [
    "OTEL_EXPORTER_OTLP_PROTOCOL",
    "OTEL_EXPORTER_OTLP_METRICS_PROTOCOL",
    "OTEL_EXPORTER_OTLP_TRACES_PROTOCOL",
    "OTEL_EXPORTER_OTLP_LOGS_PROTOCOL",
];

fn settings(env: &[(&str, &str)]) -> std::result::Result<Settings, TelemetryError> {
    Settings::from_lookup(Component::Gateway, |key| {
        env.iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| (*v).to_string())
    })
}

#[test]
fn defaults_scrape_on_9464_without_traces() -> Result<()> {
    let s = settings(&[])?;
    assert_eq!(s.metrics, [MetricsExporter::Prometheus]);
    assert!(!s.traces);
    assert!(!s.logs);
    assert_eq!(s.sampling, Sampling::default());
    assert_eq!(s.prometheus, "0.0.0.0:9464".parse()?);
    assert_eq!(s.service_name, None);
    Ok(())
}

#[test]
fn prometheus_address_and_service_name_come_from_the_environment() -> Result<()> {
    let s = settings(&[
        ("OTEL_EXPORTER_PROMETHEUS_HOST", "127.0.0.1"),
        ("OTEL_EXPORTER_PROMETHEUS_PORT", "9999"),
        ("OTEL_SERVICE_NAME", "custom"),
    ])?;
    assert_eq!(s.prometheus, "127.0.0.1:9999".parse()?);
    assert_eq!(s.service_name.as_deref(), Some("custom"));
    let err = settings(&[("OTEL_EXPORTER_PROMETHEUS_PORT", "x")]).unwrap_err();
    assert!(format!("{err:#}").contains("OTEL_EXPORTER_PROMETHEUS_PORT"));
    Ok(())
}

#[test]
fn sampler_variables_are_honored() -> Result<()> {
    let s = settings(&[
        ("OTEL_TRACES_EXPORTER", "otlp"),
        ("OTEL_TRACES_SAMPLER", "parentbased_traceidratio"),
        ("OTEL_TRACES_SAMPLER_ARG", "0.1"),
    ])?;
    assert!(s.traces);
    assert_eq!(
        s.sampling,
        Sampling {
            parent_based: true,
            kind: SamplingKind::Ratio(0.1)
        }
    );
    assert_eq!(
        settings(&[("OTEL_TRACES_SAMPLER", "always_off")])?.sampling,
        Sampling {
            parent_based: false,
            kind: SamplingKind::AlwaysOff
        }
    );
    for bad in [
        &[("OTEL_TRACES_SAMPLER", "sometimes")][..],
        &[
            ("OTEL_TRACES_SAMPLER", "traceidratio"),
            ("OTEL_TRACES_SAMPLER_ARG", "2"),
        ],
    ] {
        let err = format!("{:#}", settings(bad).unwrap_err());
        assert!(err.contains("OTEL_TRACES_SAMPLER"), "{err}");
    }
    Ok(())
}

#[test]
fn sampling_decides_which_spans_are_exported() {
    let exported = |sampling| {
        let exporter = Recording::default();
        let provider = tracer_provider(
            exporter.clone(),
            Resource::builder_empty().build(),
            sampling,
        );
        provider.tracer("t").start("span");
        provider.shutdown().expect("shutdown");
        exporter.names().len()
    };
    assert_eq!(exported(Sampling::default()), 1);
    let off = Sampling {
        parent_based: false,
        kind: SamplingKind::AlwaysOff,
    };
    assert_eq!(exported(off), 0);
}

#[test]
fn the_cause_is_rendered_once_through_the_error_chain() {
    let cause = std::io::Error::new(std::io::ErrorKind::AddrInUse, "address in use");
    let bind = TelemetryError::Bind {
        addr: ([127, 0, 0, 1], 9464).into(),
        source: cause,
    };
    let exporter = TelemetryError::exporter("OTLP span exporter", "no such endpoint");
    for (err, cause) in [(bind, "address in use"), (exporter, "no such endpoint")] {
        let rendered = format!("{:#}", anyhow::Error::from(err));
        assert_eq!(rendered.matches(cause).count(), 1, "{rendered}");
    }
}

#[test]
fn the_protocol_defaults_to_grpc_per_signal() -> Result<()> {
    let s = settings(&[])?;
    assert_eq!(s.metrics_protocol, Protocol::Grpc);
    assert_eq!(s.traces_protocol, Protocol::Grpc);
    assert_eq!(s.logs_protocol, Protocol::Grpc);
    Ok(())
}

#[test]
fn an_empty_protocol_value_counts_as_unset() -> Result<()> {
    let s = settings(&[
        ("OTEL_EXPORTER_OTLP_PROTOCOL", " "),
        ("OTEL_EXPORTER_OTLP_METRICS_PROTOCOL", ""),
    ])?;
    assert_eq!(s.metrics_protocol, Protocol::Grpc);
    assert_eq!(s.traces_protocol, Protocol::Grpc);
    assert_eq!(s.logs_protocol, Protocol::Grpc);
    // An empty signal variable falls back to the general one.
    let s = settings(&[
        ("OTEL_EXPORTER_OTLP_PROTOCOL", "http/protobuf"),
        ("OTEL_EXPORTER_OTLP_TRACES_PROTOCOL", " "),
    ])?;
    assert_eq!(s.traces_protocol, Protocol::HttpProtobuf);
    assert_eq!(s.logs_protocol, Protocol::HttpProtobuf);
    Ok(())
}

#[test]
fn http_protobuf_on_the_general_variable_applies_to_all_signals() -> Result<()> {
    let s = settings(&[("OTEL_EXPORTER_OTLP_PROTOCOL", "http/protobuf")])?;
    assert_eq!(s.metrics_protocol, Protocol::HttpProtobuf);
    assert_eq!(s.traces_protocol, Protocol::HttpProtobuf);
    assert_eq!(s.logs_protocol, Protocol::HttpProtobuf);
    Ok(())
}

#[test]
fn an_unsupported_protocol_names_its_variable() {
    // All three variables are checked even though no signal is exported here.
    for var in PROTOCOL_VARS {
        let err = format!("{:#}", settings(&[(var, "http/json")]).unwrap_err());
        assert!(err.contains(var) && err.contains("http/json"), "{err}");
    }
}

#[test]
fn a_signal_protocol_wins_over_the_general_one() -> Result<()> {
    let s = settings(&[
        ("OTEL_EXPORTER_OTLP_PROTOCOL", "grpc"),
        ("OTEL_EXPORTER_OTLP_TRACES_PROTOCOL", "http/protobuf"),
    ])?;
    assert_eq!(s.metrics_protocol, Protocol::Grpc);
    assert_eq!(s.traces_protocol, Protocol::HttpProtobuf);
    let s = settings(&[
        ("OTEL_EXPORTER_OTLP_PROTOCOL", "http/protobuf"),
        ("OTEL_EXPORTER_OTLP_METRICS_PROTOCOL", "grpc"),
    ])?;
    assert_eq!(s.metrics_protocol, Protocol::Grpc);
    assert_eq!(s.traces_protocol, Protocol::HttpProtobuf);
    let s = settings(&[
        ("OTEL_EXPORTER_OTLP_PROTOCOL", "http/protobuf"),
        ("OTEL_EXPORTER_OTLP_LOGS_PROTOCOL", "grpc"),
    ])?;
    assert_eq!(s.logs_protocol, Protocol::Grpc);
    assert_eq!(s.traces_protocol, Protocol::HttpProtobuf);
    Ok(())
}

#[test]
fn an_endpoint_without_scheme_over_http_names_its_variable() {
    let err = format!(
        "{:#}",
        settings(&[
            ("OTEL_TRACES_EXPORTER", "otlp"),
            ("OTEL_EXPORTER_OTLP_PROTOCOL", "http/protobuf"),
            ("OTEL_EXPORTER_OTLP_ENDPOINT", "collector:4318"),
        ])
        .unwrap_err()
    );
    assert!(
        err.contains("OTEL_EXPORTER_OTLP_ENDPOINT") && err.contains("collector:4318"),
        "{err}"
    );
    // The signal variable wins over the general one and is the one named.
    let err = format!(
        "{:#}",
        settings(&[
            ("OTEL_TRACES_EXPORTER", "otlp"),
            ("OTEL_EXPORTER_OTLP_PROTOCOL", "http/protobuf"),
            ("OTEL_EXPORTER_OTLP_ENDPOINT", "http://collector:4318"),
            ("OTEL_EXPORTER_OTLP_TRACES_ENDPOINT", "collector:4318"),
        ])
        .unwrap_err()
    );
    assert!(
        err.contains("OTEL_EXPORTER_OTLP_TRACES_ENDPOINT") && err.contains("collector:4318"),
        "{err}"
    );
    let err = format!(
        "{:#}",
        settings(&[
            ("OTEL_METRICS_EXPORTER", "otlp"),
            ("OTEL_EXPORTER_OTLP_METRICS_PROTOCOL", "http/protobuf"),
            ("OTEL_EXPORTER_OTLP_METRICS_ENDPOINT", "collector:4318"),
        ])
        .unwrap_err()
    );
    assert!(
        err.contains("OTEL_EXPORTER_OTLP_METRICS_ENDPOINT") && err.contains("collector:4318"),
        "{err}"
    );
}

#[test]
fn an_http_endpoint_with_a_scheme_is_accepted() -> Result<()> {
    for endpoint in ["http://collector:4318", "https://collector:4318"] {
        settings(&[
            ("OTEL_TRACES_EXPORTER", "otlp"),
            ("OTEL_EXPORTER_OTLP_PROTOCOL", "http/protobuf"),
            ("OTEL_EXPORTER_OTLP_ENDPOINT", endpoint),
        ])?;
    }
    // A valid signal endpoint overrides an invalid general one: the endpoint that applies
    // is the signal's.
    settings(&[
        ("OTEL_TRACES_EXPORTER", "otlp"),
        ("OTEL_EXPORTER_OTLP_PROTOCOL", "http/protobuf"),
        ("OTEL_EXPORTER_OTLP_ENDPOINT", "collector:4318"),
        (
            "OTEL_EXPORTER_OTLP_TRACES_ENDPOINT",
            "http://collector:4318",
        ),
    ])?;
    Ok(())
}

#[test]
fn an_endpoint_without_scheme_over_grpc_is_accepted() -> Result<()> {
    settings(&[
        ("OTEL_TRACES_EXPORTER", "otlp"),
        ("OTEL_EXPORTER_OTLP_PROTOCOL", "grpc"),
        ("OTEL_EXPORTER_OTLP_ENDPOINT", "collector:4317"),
    ])?;
    Ok(())
}

#[test]
fn a_logs_endpoint_without_scheme_over_http_names_its_variable() {
    // The general variable is named when no signal variable is set.
    let err = format!(
        "{:#}",
        settings(&[
            ("OTEL_LOGS_EXPORTER", "otlp"),
            ("OTEL_EXPORTER_OTLP_LOGS_PROTOCOL", "http/protobuf"),
            ("OTEL_EXPORTER_OTLP_ENDPOINT", "collector:4318"),
        ])
        .unwrap_err()
    );
    assert!(
        err.contains("OTEL_EXPORTER_OTLP_ENDPOINT") && err.contains("collector:4318"),
        "{err}"
    );
    // The signal variable wins over the general one and is the one named.
    let err = format!(
        "{:#}",
        settings(&[
            ("OTEL_LOGS_EXPORTER", "otlp"),
            ("OTEL_EXPORTER_OTLP_LOGS_PROTOCOL", "http/protobuf"),
            ("OTEL_EXPORTER_OTLP_ENDPOINT", "http://collector:4318"),
            ("OTEL_EXPORTER_OTLP_LOGS_ENDPOINT", "collector:4318"),
        ])
        .unwrap_err()
    );
    assert!(
        err.contains("OTEL_EXPORTER_OTLP_LOGS_ENDPOINT") && err.contains("collector:4318"),
        "{err}"
    );
    // Over gRPC any endpoint is left to the library.
    settings(&[
        ("OTEL_LOGS_EXPORTER", "otlp"),
        ("OTEL_EXPORTER_OTLP_LOGS_ENDPOINT", "collector:4317"),
    ])
    .expect("grpc accepts any endpoint");
    // A valid signal endpoint overrides an invalid general one.
    settings(&[
        ("OTEL_LOGS_EXPORTER", "otlp"),
        ("OTEL_EXPORTER_OTLP_LOGS_PROTOCOL", "http/protobuf"),
        ("OTEL_EXPORTER_OTLP_ENDPOINT", "collector:4318"),
        ("OTEL_EXPORTER_OTLP_LOGS_ENDPOINT", "http://collector:4318"),
    ])
    .expect("the signal endpoint wins");
}

#[test]
fn an_unset_endpoint_keeps_the_library_default() -> Result<()> {
    settings(&[
        ("OTEL_TRACES_EXPORTER", "otlp"),
        ("OTEL_EXPORTER_OTLP_PROTOCOL", "http/protobuf"),
    ])?;
    Ok(())
}

#[test]
fn an_endpoint_is_not_checked_when_its_signal_is_not_exported() -> Result<()> {
    // No signal is exported over OTLP here.
    settings(&[
        ("OTEL_EXPORTER_OTLP_PROTOCOL", "http/protobuf"),
        ("OTEL_EXPORTER_OTLP_ENDPOINT", "collector:4318"),
        ("OTEL_EXPORTER_OTLP_TRACES_ENDPOINT", "collector:4318"),
        ("OTEL_EXPORTER_OTLP_LOGS_ENDPOINT", "collector:4318"),
    ])?;
    // Metrics go to Prometheus only: the OTLP metric endpoint is not checked.
    settings(&[
        ("OTEL_METRICS_EXPORTER", "prometheus"),
        ("OTEL_EXPORTER_OTLP_METRICS_PROTOCOL", "http/protobuf"),
        ("OTEL_EXPORTER_OTLP_METRICS_ENDPOINT", "collector:4318"),
    ])?;
    Ok(())
}

fn attrs(settings: &Settings, from_env: &[(&'static str, &'static str)]) -> Resource {
    let from_env = Resource::builder_empty()
        .with_attributes(from_env.iter().map(|(k, v)| KeyValue::new(*k, *v)))
        .build();
    resource(settings, "pod-1", &from_env)
}

fn get(r: &Resource, k: &str) -> Option<String> {
    r.get(&Key::new(k.to_string())).map(|v| v.to_string())
}

#[test]
fn resource_carries_service_attributes() -> Result<()> {
    let r = attrs(&settings(&[])?, &[]);
    assert_eq!(
        get(&r, "service.name").as_deref(),
        Some("dark-factory-gateway")
    );
    assert_eq!(get(&r, "service.instance.id").as_deref(), Some("pod-1"));
    assert_eq!(get(&r, "service.version").as_deref(), Some(crate::VERSION));
    Ok(())
}

#[test]
fn resource_attributes_override_the_defaults() -> Result<()> {
    let r = attrs(
        &settings(&[])?,
        &[("service.name", "custom"), ("service.instance.id", "pod-7")],
    );
    assert_eq!(get(&r, "service.name").as_deref(), Some("custom"));
    assert_eq!(get(&r, "service.instance.id").as_deref(), Some("pod-7"));
    Ok(())
}

#[test]
fn resource_attributes_override_the_built_in_service_version() -> Result<()> {
    let r = attrs(&settings(&[])?, &[("service.version", "custom")]);
    assert_eq!(get(&r, "service.version").as_deref(), Some("custom"));
    Ok(())
}

#[test]
fn otel_service_name_beats_resource_attributes() -> Result<()> {
    let r = attrs(
        &settings(&[("OTEL_SERVICE_NAME", "named")])?,
        &[("service.name", "custom")],
    );
    assert_eq!(get(&r, "service.name").as_deref(), Some("named"));
    Ok(())
}

async fn http_get(addr: SocketAddr, path: &str) -> Result<String> {
    let mut stream = tokio::net::TcpStream::connect(addr).await?;
    stream
        .write_all(
            format!("GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").as_bytes(),
        )
        .await?;
    let mut out = String::new();
    stream.read_to_string(&mut out).await?;
    Ok(out)
}

#[tokio::test]
async fn metrics_endpoint_serves_recorded_counters() -> Result<()> {
    let mut s = settings(&[("OTEL_EXPORTER_PROMETHEUS_HOST", "127.0.0.1")])?;
    s.prometheus.set_port(0);
    let telemetry = Telemetry::start_with(
        &s,
        resource(&s, "test-pod", &Resource::builder_empty().build()),
    )
    .await?;
    let addr = telemetry.metrics_addr().context("no metrics server")?;
    let meters = telemetry.meters.clone().context("no meter provider")?;
    meters
        .meter("test")
        .u64_counter("df.test.events")
        .build()
        .add(3, &[]);

    let response = http_get(addr, "/metrics").await?;
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    assert!(response.contains("df_test_events_total"), "{response}");
    assert!(
        response.contains("service_name=\"dark-factory-gateway\""),
        "{response}"
    );
    let series = response
        .lines()
        .find(|l| l.starts_with("df_test_events_total"))
        .context("no series line")?;
    assert!(
        series.contains("service_instance_id=\"test-pod\""),
        "{series}"
    );
    assert!(http_get(addr, "/other").await?.starts_with("HTTP/1.1 404"));
    Ok(())
}

#[tokio::test]
async fn disabled_metrics_open_no_port_and_install_no_layer() -> Result<()> {
    let s = settings(&[("OTEL_METRICS_EXPORTER", "none")])?;
    let telemetry =
        Telemetry::start_with(&s, resource(&s, "test", &Resource::builder_empty().build())).await?;
    assert!(telemetry.server.is_none() && telemetry.meters.is_none());
    assert!(telemetry.trace_layer().is_none());
    Ok(())
}

/// Prometheus pull and OTLP push together; the collector (the default endpoint) is down.
#[tokio::test(flavor = "multi_thread")]
async fn pull_and_push_run_together_and_an_unreachable_collector_is_survived() -> Result<()> {
    let mut s = settings(&[
        ("OTEL_METRICS_EXPORTER", "prometheus,otlp"),
        ("OTEL_EXPORTER_PROMETHEUS_HOST", "127.0.0.1"),
    ])?;
    s.prometheus.set_port(0);
    let telemetry =
        Telemetry::start_with(&s, resource(&s, "test", &Resource::builder_empty().build())).await?;
    let addr = telemetry.metrics_addr().context("no metrics server")?;
    let meters = telemetry.meters.clone().context("no meter provider")?;
    meters
        .meter("test")
        .u64_counter("df.test.both")
        .build()
        .add(1, &[]);

    assert!(
        http_get(addr, "/metrics")
            .await?
            .contains("df_test_both_total")
    );
    // The push reader is attached: its export fails against the missing collector (and is
    // logged by the SDK at ERROR), which neither panics nor stops the pull side.
    let flush = tokio::task::spawn_blocking({
        let meters = meters.clone();
        move || meters.force_flush()
    });
    assert!(
        tokio::time::timeout(Duration::from_secs(20), flush)
            .await??
            .is_err()
    );
    assert!(
        http_get(addr, "/metrics")
            .await?
            .contains("df_test_both_total")
    );
    tokio::time::timeout(
        Duration::from_secs(20),
        telemetry.shutdown(Duration::from_secs(5)),
    )
    .await?;
    Ok(())
}

#[tokio::test]
async fn shutdown_delivers_a_final_metrics_export() -> Result<()> {
    let exporter = InMemoryMetricExporter::default();
    // An interval that never elapses: only the flush on shutdown can deliver the counter.
    let reader = PeriodicReader::builder(exporter.clone())
        .with_interval(Duration::from_secs(3600))
        .build();
    let meters = SdkMeterProvider::builder().with_reader(reader).build();
    meters
        .meter("test")
        .u64_counter("df.test.final")
        .build()
        .add(7, &[]);
    assert!(exporter.get_finished_metrics()?.is_empty());

    let telemetry = Telemetry {
        meters: Some(meters),
        tracer: None,
        logger: None,
        server: None,
    };
    telemetry.shutdown(Duration::from_secs(5)).await;

    let exported = exporter.get_finished_metrics()?;
    let names: Vec<_> = exported
        .iter()
        .flat_map(opentelemetry_sdk::metrics::data::ResourceMetrics::scope_metrics)
        .flat_map(opentelemetry_sdk::metrics::data::ScopeMetrics::metrics)
        .map(|m| m.name().to_string())
        .collect();
    assert_eq!(names, ["df.test.final"]);
    Ok(())
}

#[tokio::test]
async fn shutdown_flushes_pending_spans() {
    let exporter = Recording::default();
    let provider = tracer_provider(
        exporter.clone(),
        Resource::builder_empty().build(),
        Sampling::default(),
    );
    provider.tracer("t").start("pending");
    let telemetry = Telemetry {
        meters: None,
        tracer: Some(provider),
        logger: None,
        server: None,
    };
    telemetry.shutdown(Duration::from_secs(5)).await;
    assert_eq!(exporter.names(), ["pending"]);
}

/// An exporter that keeps the names of the spans it got (the in-memory one forgets them on
/// shutdown, which is what these tests look at).
#[derive(Debug, Clone, Default)]
struct Recording(Arc<Mutex<Vec<String>>>);

impl Recording {
    fn names(&self) -> Vec<String> {
        self.0.lock().map_or_default(|g| g.clone())
    }
}

impl opentelemetry_sdk::trace::SpanExporter for Recording {
    #[expect(
        clippy::unused_async_trait_impl,
        reason = "the trait method is async; the test exporter only records"
    )]
    async fn export(&self, batch: Vec<SpanData>) -> OTelSdkResult {
        if let Ok(mut names) = self.0.lock() {
            names.extend(batch.iter().map(|s| s.name.to_string()));
        }
        Ok(())
    }
}

/// An exporter that never finishes.
#[derive(Debug)]
struct Hanging;

impl opentelemetry_sdk::trace::SpanExporter for Hanging {
    async fn export(&self, _batch: Vec<SpanData>) -> OTelSdkResult {
        std::future::pending().await
    }
}

#[tokio::test]
async fn a_hanging_exporter_does_not_exceed_the_grace_period() {
    let provider = tracer_provider(
        Hanging,
        Resource::builder_empty().build(),
        Sampling::default(),
    );
    provider.tracer("t").start("stuck");
    let telemetry = Telemetry {
        meters: None,
        tracer: Some(provider),
        logger: None,
        server: None,
    };
    let started = std::time::Instant::now();
    telemetry.shutdown(Duration::from_millis(200)).await;
    assert!(started.elapsed() < Duration::from_secs(3));
}

#[tokio::test]
async fn shutdown_returns_within_the_grace_period() -> Result<()> {
    let s = settings(&[("OTEL_METRICS_EXPORTER", "none")])?;
    let telemetry =
        Telemetry::start_with(&s, resource(&s, "test", &Resource::builder_empty().build())).await?;
    tokio::time::timeout(
        Duration::from_secs(5),
        telemetry.shutdown(Duration::from_secs(1)),
    )
    .await?;
    Ok(())
}

#[test]
fn metrics_default_to_prometheus() -> Result<()> {
    assert_eq!(
        parse_metrics_exporters(None)?,
        [MetricsExporter::Prometheus]
    );
    assert_eq!(
        parse_metrics_exporters(Some(" "))?,
        [MetricsExporter::Prometheus]
    );
    Ok(())
}

#[test]
fn metrics_accept_lists() -> Result<()> {
    assert_eq!(
        parse_metrics_exporters(Some("prometheus, otlp"))?,
        [MetricsExporter::Prometheus, MetricsExporter::Otlp]
    );
    assert_eq!(
        parse_metrics_exporters(Some("otlp,otlp"))?,
        [MetricsExporter::Otlp]
    );
    Ok(())
}

#[test]
fn metrics_none_disables() -> Result<()> {
    assert!(parse_metrics_exporters(Some("none"))?.is_empty());
    Ok(())
}

#[test]
fn metrics_unknown_value_names_the_variable() {
    let err = parse_metrics_exporters(Some("statsd"))
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("OTEL_METRICS_EXPORTER") && err.contains("statsd"),
        "{err}"
    );
}

/// A log event inside an entered span carries the trace ID and span ID of that span; an event
/// outside of any span has neither. The IDs come from the SDK alone: the span layer makes the
/// entered span the current OpenTelemetry context, and the logger reads it (design, task 2.2).
#[test]
fn log_events_carry_the_trace_context_of_their_span() -> Result<()> {
    let span_exporter = InMemorySpanExporter::default();
    let tracer = tracer_provider(
        span_exporter.clone(),
        Resource::builder_empty().build(),
        Sampling::default(),
    );
    let log_exporter = InMemoryLogExporter::default();
    let logger = logger_provider(log_exporter.clone(), Resource::builder_empty().build());
    let layers: Vec<BoxedLayer> = vec![trace_layer(&tracer), logs_layer(&logger)];
    let dispatch = tracing::Dispatch::new(tracing_subscriber::registry().with(layers));
    tracing::dispatcher::with_default(&dispatch, || {
        tracing::info_span!("request").in_scope(|| tracing::info!("inside"));
        tracing::info!("outside");
    });
    tracer.force_flush()?;
    logger.force_flush()?;

    let spans = span_exporter.get_finished_spans()?;
    let span = spans
        .iter()
        .find(|s| s.name == "request")
        .context("the request span was not exported")?;
    let span_context = &span.span_context;

    let logs = log_exporter.get_emitted_logs()?;
    let record = |message: &str| {
        logs.iter()
            .find(|l| match l.record.body() {
                Some(AnyValue::String(body)) => body.as_ref() == message,
                _ => false,
            })
            .map(|l| &l.record)
            .with_context(|| format!("no log record with the body {message:?}"))
    };
    let inside = record("inside")?;
    let context = inside
        .trace_context()
        .context("no trace context on the event inside the span")?;
    assert_eq!(context.trace_id, span_context.trace_id());
    assert_eq!(context.span_id, span_context.span_id());
    let outside = record("outside")?;
    assert!(
        outside.trace_context().is_none(),
        "an event outside of a span has a trace context: {:?}",
        outside.trace_context()
    );
    Ok(())
}

#[test]
fn traces_are_off_unless_otlp() -> Result<()> {
    assert!(!parse_traces_exporter(None)?);
    assert!(!parse_traces_exporter(Some("none"))?);
    assert!(parse_traces_exporter(Some("otlp"))?);
    let err = parse_traces_exporter(Some("jaeger"))
        .unwrap_err()
        .to_string();
    assert!(err.contains("OTEL_TRACES_EXPORTER"), "{err}");
    Ok(())
}

#[test]
fn logs_are_off_unless_otlp() -> Result<()> {
    assert!(!parse_logs_exporter(None)?);
    assert!(!parse_logs_exporter(Some("none"))?);
    assert!(!parse_logs_exporter(Some(" "))?);
    assert!(parse_logs_exporter(Some("otlp"))?);
    let err = parse_logs_exporter(Some("jaeger")).unwrap_err().to_string();
    assert!(
        err.contains("OTEL_LOGS_EXPORTER") && err.contains("jaeger"),
        "{err}"
    );
    Ok(())
}

#[test]
fn logs_exporter_otlp_enables_the_logs_settings() -> Result<()> {
    let s = settings(&[("OTEL_LOGS_EXPORTER", "otlp")])?;
    assert!(s.logs);
    assert!(!s.traces);
    Ok(())
}

/// The bodies of the exported log records.
fn exported_bodies(exporter: &InMemoryLogExporter) -> Result<Vec<String>> {
    Ok(exporter
        .get_emitted_logs()?
        .iter()
        .filter_map(|l| match l.record.body() {
            Some(AnyValue::String(body)) => Some(body.to_string()),
            _ => None,
        })
        .collect())
}

/// The JSON lines of a captured log, without their timestamps.
fn json_lines_without_time(text: &str) -> Result<Vec<serde_json::Value>> {
    text.lines()
        .map(|line| {
            let mut value: serde_json::Value = serde_json::from_str(line)?;
            if let Some(object) = value.as_object_mut() {
                object.remove("timestamp");
            }
            Ok(value)
        })
        .collect()
}

/// "Same events on stdout": the logs export does not change the log on stdout, only adds the
/// export. Runs the same events once without and once with the logs layer.
#[test]
fn logs_export_does_not_change_the_log_on_stdout() -> Result<()> {
    let run = |with_export: bool| -> Result<(String, Vec<String>)> {
        let log_exporter = InMemoryLogExporter::default();
        let logger = logger_provider(log_exporter.clone(), Resource::builder_empty().build());
        let (out, writer) = buffer();
        let mut extra = ExtraLayers::default();
        if with_export {
            extra.rust_log.push(logs_layer(&logger));
        }
        let dispatch = crate::testing::dispatch(LogFormat::Json, Some("info"), writer, extra);
        tracing::dispatcher::with_default(&dispatch, || {
            tracing::info!(answer = 42, "hello");
            tracing::debug!("hidden");
        });
        logger.force_flush()?;
        Ok((out.text(), exported_bodies(&log_exporter)?))
    };
    let (plain, not_exported) = run(false)?;
    let (exported_stdout, exported) = run(true)?;
    assert_eq!(
        json_lines_without_time(&plain)?,
        json_lines_without_time(&exported_stdout)?,
        "stdout differs with the logs export on"
    );
    assert!(not_exported.is_empty(), "exported without the layer");
    assert_eq!(exported, ["hello"]);
    Ok(())
}

/// "Level": with `RUST_LOG=info` a DEBUG event is neither on stdout nor exported, an INFO event
/// is both.
#[test]
fn the_logs_export_carries_only_what_rust_log_lets_through() -> Result<()> {
    let log_exporter = InMemoryLogExporter::default();
    let logger = logger_provider(log_exporter.clone(), Resource::builder_empty().build());
    let (out, writer) = buffer();
    let mut extra = ExtraLayers::default();
    extra.rust_log.push(logs_layer(&logger));
    let dispatch = crate::testing::dispatch(LogFormat::Json, Some("info"), writer, extra);
    tracing::dispatcher::with_default(&dispatch, || {
        tracing::debug!("debug event");
        tracing::info!("info event");
    });
    logger.force_flush()?;
    assert_eq!(exported_bodies(&log_exporter)?, ["info event"]);
    let text = out.text();
    assert!(text.contains("info event"), "{text}");
    assert!(!text.contains("debug event"), "{text}");
    Ok(())
}

/// Design D3: the events of the libraries that do the export stay on stdout but are not
/// exported again, while a slow `sqlx` query is a log event and is exported.
#[test]
fn the_logs_export_leaves_out_the_exporters_own_targets() -> Result<()> {
    let log_exporter = InMemoryLogExporter::default();
    let logger = logger_provider(log_exporter.clone(), Resource::builder_empty().build());
    let (out, writer) = buffer();
    let mut extra = ExtraLayers::default();
    extra.rust_log.push(logs_layer(&logger));
    // RUST_LOG lets everything through, so every event reaches stdout and the layer.
    let dispatch = crate::testing::dispatch(LogFormat::Json, Some("debug"), writer, extra);
    tracing::dispatcher::with_default(&dispatch, || {
        tracing::event!(target: "opentelemetry_sdk", Level::INFO, "export internals");
        tracing::event!(target: "hyper_util", Level::INFO, "export internals");
        tracing::event!(target: "rustls", Level::INFO, "export internals");
        tracing::event!(target: "tonic", Level::INFO, "export internals");
        tracing::event!(target: "reqwest", Level::INFO, "export internals");
        tracing::event!(target: "sqlx::query", Level::INFO, "slow query");
        tracing::info!("app event");
    });
    logger.force_flush()?;
    let mut bodies = exported_bodies(&log_exporter)?;
    bodies.sort();
    assert_eq!(bodies, ["app event", "slow query"], "exported: {bodies:?}");
    // Every event is on stdout, including the ones the export leaves out.
    let text = out.text();
    assert_eq!(text.matches("export internals").count(), 5, "{text}");
    assert!(text.contains("slow query"), "{text}");
    assert!(text.contains("app event"), "{text}");
    Ok(())
}
