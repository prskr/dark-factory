//! OpenTelemetry setup of the control plane and the gateway (`OTEL_*` variables).
//!
//! Library crates record through `opentelemetry::global`; this module owns the SDK: it selects
//! the exporters, registers the meter provider and offers the span layer for the subscriber
//! (`specs/telemetry/spec.md`, design D1-D3, D6).

use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

use axum::Router;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::get;
use opentelemetry::trace::TracerProvider as _;
use opentelemetry::{Key, KeyValue};
use opentelemetry_appender_tracing::layer::OpenTelemetryTracingBridge;
use opentelemetry_otlp::{
    LogExporter, MetricExporter, Protocol as OtlpProtocol, SpanExporter, WithExportConfig as _,
};
use opentelemetry_sdk::Resource;
use opentelemetry_sdk::logs::SdkLoggerProvider;
use opentelemetry_sdk::metrics::{PeriodicReader, SdkMeterProvider};
use opentelemetry_sdk::resource::EnvResourceDetector;
use opentelemetry_sdk::trace::{Sampler, SdkTracerProvider};
use prometheus::{Encoder as _, Registry, TextEncoder};
use thiserror::Error;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use tracing_subscriber::Layer as _;
use tracing_subscriber::filter::filter_fn;

use crate::logging::BoxedLayer;

mod queries;

pub use queries::queries_layer;

const DEFAULT_PROMETHEUS_HOST: IpAddr = IpAddr::V4(Ipv4Addr::UNSPECIFIED);
const DEFAULT_PROMETHEUS_PORT: u16 = 9464;
/// Name of the tracer (instrumentation scope) of all spans.
const TRACER_NAME: &str = "dark-factory";
/// Targets whose events must not become spans: exporting them would produce more of them.
const EXPORT_TARGETS: [&str; 6] = ["opentelemetry", "tonic", "hyper", "h2", "tower", "reqwest"];
/// The OTLP transport of an exporter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    Grpc,
    HttpProtobuf,
}

/// Why the telemetry could not be set up.
#[derive(Debug, Error)]
pub enum TelemetryError {
    /// An `OTEL_*` variable has a value that is not supported.
    #[error(
        "invalid {var} value `{value}`{}",
        .reason.as_ref().map_or_default(|r| format!(": {r}"))
    )]
    InvalidVariable {
        var: &'static str,
        value: String,
        /// What is expected instead, if the value does not say it all.
        reason: Option<String>,
    },
    #[error("failed to bind the metrics endpoint on {addr}")]
    Bind {
        addr: SocketAddr,
        source: std::io::Error,
    },
    #[error("failed to build the {what}")]
    Exporter {
        what: &'static str,
        source: Box<dyn std::error::Error + Send + Sync>,
    },
}

impl TelemetryError {
    fn invalid(var: &'static str, value: &str, reason: Option<&str>) -> Self {
        Self::InvalidVariable {
            var,
            value: value.to_string(),
            reason: reason.map(str::to_string),
        }
    }

    fn exporter(
        what: &'static str,
        source: impl Into<Box<dyn std::error::Error + Send + Sync>>,
    ) -> Self {
        Self::Exporter {
            what,
            source: source.into(),
        }
    }
}

/// The process whose telemetry is set up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Component {
    ControlPlane,
    Gateway,
}

impl Component {
    /// Default `service.name`.
    fn service_name(self) -> &'static str {
        match self {
            Component::ControlPlane => "dark-factory-control-plane",
            Component::Gateway => "dark-factory-gateway",
        }
    }
}

/// Where metrics go (`OTEL_METRICS_EXPORTER`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetricsExporter {
    Prometheus,
    Otlp,
}

/// Trace sampling (`OTEL_TRACES_SAMPLER`, `OTEL_TRACES_SAMPLER_ARG`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sampling {
    parent_based: bool,
    kind: SamplingKind,
}

impl Default for Sampling {
    fn default() -> Self {
        Self {
            parent_based: true,
            kind: SamplingKind::AlwaysOn,
        }
    }
}

impl Sampling {
    fn sampler(self) -> Sampler {
        let root = match self.kind {
            SamplingKind::AlwaysOn => Sampler::AlwaysOn,
            SamplingKind::AlwaysOff => Sampler::AlwaysOff,
            SamplingKind::Ratio(ratio) => Sampler::TraceIdRatioBased(ratio),
        };
        if self.parent_based {
            Sampler::ParentBased(Box::new(root))
        } else {
            root
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum SamplingKind {
    AlwaysOn,
    AlwaysOff,
    Ratio(f64),
}

/// Telemetry configuration from the environment.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub metrics: Vec<MetricsExporter>,
    /// Spans are exported over OTLP.
    pub traces: bool,
    /// Log events are exported over OTLP.
    pub logs: bool,
    /// The transport of the OTLP metric exporter (`OTEL_EXPORTER_OTLP_METRICS_PROTOCOL`, else
    /// the general variable, else `grpc`).
    pub metrics_protocol: Protocol,
    /// The transport of the OTLP span exporter (`OTEL_EXPORTER_OTLP_TRACES_PROTOCOL`, else the
    /// general variable, else `grpc`).
    pub traces_protocol: Protocol,
    /// The transport of the OTLP log exporter (`OTEL_EXPORTER_OTLP_LOGS_PROTOCOL`, else the
    /// general variable, else `grpc`).
    pub logs_protocol: Protocol,
    pub sampling: Sampling,
    pub prometheus: SocketAddr,
    /// `OTEL_SERVICE_NAME`, when set.
    service_name: Option<String>,
    component_name: &'static str,
}

impl Settings {
    /// Reads the settings through `lookup` (an environment lookup, faked in tests).
    pub fn from_lookup(
        component: Component,
        lookup: impl Fn(&str) -> Option<String>,
    ) -> Result<Self> {
        let host = match lookup("OTEL_EXPORTER_PROMETHEUS_HOST") {
            Some(v) if !v.trim().is_empty() => {
                v.trim().parse().map_err(|e: std::net::AddrParseError| {
                    TelemetryError::invalid(
                        "OTEL_EXPORTER_PROMETHEUS_HOST",
                        &v,
                        Some(&e.to_string()),
                    )
                })?
            }
            _ => DEFAULT_PROMETHEUS_HOST,
        };
        let port = match lookup("OTEL_EXPORTER_PROMETHEUS_PORT") {
            Some(v) if !v.trim().is_empty() => {
                v.trim().parse().map_err(|e: std::num::ParseIntError| {
                    TelemetryError::invalid(
                        "OTEL_EXPORTER_PROMETHEUS_PORT",
                        &v,
                        Some(&e.to_string()),
                    )
                })?
            }
            _ => DEFAULT_PROMETHEUS_PORT,
        };
        // Every set protocol variable is validated, even when its signal is not exported.
        let general = parse_protocol(
            "OTEL_EXPORTER_OTLP_PROTOCOL",
            lookup("OTEL_EXPORTER_OTLP_PROTOCOL").as_deref(),
        )?;
        let metrics_protocol = signal_protocol(
            "OTEL_EXPORTER_OTLP_METRICS_PROTOCOL",
            lookup("OTEL_EXPORTER_OTLP_METRICS_PROTOCOL"),
            general,
        )?;
        let traces_protocol = signal_protocol(
            "OTEL_EXPORTER_OTLP_TRACES_PROTOCOL",
            lookup("OTEL_EXPORTER_OTLP_TRACES_PROTOCOL"),
            general,
        )?;
        let logs_protocol = signal_protocol(
            "OTEL_EXPORTER_OTLP_LOGS_PROTOCOL",
            lookup("OTEL_EXPORTER_OTLP_LOGS_PROTOCOL"),
            general,
        )?;
        let metrics = parse_metrics_exporters(lookup("OTEL_METRICS_EXPORTER").as_deref())?;
        let traces = parse_traces_exporter(lookup("OTEL_TRACES_EXPORTER").as_deref())?;
        let logs = parse_logs_exporter(lookup("OTEL_LOGS_EXPORTER").as_deref())?;
        // Over HTTP the endpoint of an exported signal must be a URL with a scheme; over gRPC
        // any value is left to the library (design D3).
        let general_endpoint = lookup("OTEL_EXPORTER_OTLP_ENDPOINT");
        if metrics.contains(&MetricsExporter::Otlp) && metrics_protocol == Protocol::HttpProtobuf {
            check_endpoint(
                "OTEL_EXPORTER_OTLP_METRICS_ENDPOINT",
                lookup("OTEL_EXPORTER_OTLP_METRICS_ENDPOINT").as_deref(),
                general_endpoint.as_deref(),
            )?;
        }
        if traces && traces_protocol == Protocol::HttpProtobuf {
            check_endpoint(
                "OTEL_EXPORTER_OTLP_TRACES_ENDPOINT",
                lookup("OTEL_EXPORTER_OTLP_TRACES_ENDPOINT").as_deref(),
                general_endpoint.as_deref(),
            )?;
        }
        if logs && logs_protocol == Protocol::HttpProtobuf {
            check_endpoint(
                "OTEL_EXPORTER_OTLP_LOGS_ENDPOINT",
                lookup("OTEL_EXPORTER_OTLP_LOGS_ENDPOINT").as_deref(),
                general_endpoint.as_deref(),
            )?;
        }
        Ok(Self {
            metrics,
            traces,
            logs,
            metrics_protocol,
            traces_protocol,
            logs_protocol,
            sampling: parse_sampling(
                lookup("OTEL_TRACES_SAMPLER").as_deref(),
                lookup("OTEL_TRACES_SAMPLER_ARG").as_deref(),
            )?,
            prometheus: SocketAddr::new(host, port),
            service_name: lookup("OTEL_SERVICE_NAME").filter(|v| !v.trim().is_empty()),
            component_name: component.service_name(),
        })
    }
}

/// The installed telemetry. Shut it down with [`Telemetry::shutdown`] to flush OTLP exports.
#[derive(Debug)]
pub struct Telemetry {
    meters: Option<SdkMeterProvider>,
    tracer: Option<SdkTracerProvider>,
    logger: Option<SdkLoggerProvider>,
    server: Option<MetricsServer>,
}

impl Telemetry {
    /// Telemetry of `component` configured from the process environment. Registers the global
    /// meter provider; the span layer is handed out by [`Telemetry::trace_layer`].
    pub async fn start(component: Component) -> Result<Self> {
        let settings = Settings::from_lookup(component, |key| std::env::var(key).ok())?;
        let telemetry = Self::start_with(
            &settings,
            resource(&settings, &instance_id(), &env_resource()),
        )
        .await?;
        if let Some(meters) = &telemetry.meters {
            opentelemetry::global::set_meter_provider(meters.clone());
        }
        Ok(telemetry)
    }

    async fn start_with(settings: &Settings, resource: Resource) -> Result<Self> {
        let mut telemetry = Telemetry {
            meters: None,
            tracer: None,
            logger: None,
            server: None,
        };
        if !settings.metrics.is_empty() {
            let mut meters = SdkMeterProvider::builder().with_resource(resource.clone());
            if settings.metrics.contains(&MetricsExporter::Prometheus) {
                let registry = Registry::new();
                // Resource attributes only reach `target_info` by default; every series carries
                // the instance, so that pods can be told apart after relabeling.
                let reader = opentelemetry_prometheus::exporter()
                    .with_registry(registry.clone())
                    .with_resource_selector(HashSet::from([Key::new("service.instance.id")]))
                    .build()
                    .map_err(|e| TelemetryError::exporter("Prometheus exporter", e))?;
                meters = meters.with_reader(reader);
                telemetry.server = Some(serve_metrics(settings.prometheus, registry).await?);
            }
            if settings.metrics.contains(&MetricsExporter::Otlp) {
                let exporter = metric_exporter(settings.metrics_protocol)?;
                meters = meters.with_reader(PeriodicReader::builder(exporter).build());
            }
            telemetry.meters = Some(meters.build());
        }
        if settings.traces {
            let exporter = span_exporter(settings.traces_protocol)?;
            telemetry.tracer = Some(tracer_provider(
                exporter,
                resource.clone(),
                settings.sampling,
            ));
        }
        if settings.logs {
            let exporter = log_exporter(settings.logs_protocol)?;
            telemetry.logger = Some(logger_provider(exporter, resource));
        }
        Ok(telemetry)
    }

    /// The address `/metrics` is served on, if it is.
    pub fn metrics_addr(&self) -> Option<SocketAddr> {
        self.server.as_ref().map(|s| s.addr)
    }

    /// The layer that exports spans; `None` unless traces are enabled.
    pub fn trace_layer(&self) -> Option<BoxedLayer> {
        self.tracer.as_ref().map(trace_layer)
    }

    /// The layer that turns `sqlx` query events into spans; `None` unless traces are enabled.
    pub fn queries_layer(&self) -> Option<BoxedLayer> {
        self.tracer.as_ref().map(queries_layer)
    }

    /// The layer that exports log events; `None` unless logs are enabled.
    pub fn logs_layer(&self) -> Option<BoxedLayer> {
        self.logger.as_ref().map(logs_layer)
    }

    /// Flushes pending exports and stops the exporters, waiting at most `grace` (a collector
    /// that does not answer must not delay the shutdown).
    pub async fn shutdown(mut self, grace: Duration) {
        let meters = self.meters.take();
        let tracer = self.tracer.take();
        let logger = self.logger.take();
        if meters.is_none() && tracer.is_none() && logger.is_none() {
            return;
        }
        let (done, flushed) = tokio::sync::oneshot::channel();
        // A plain thread: a flush stuck on an unreachable collector must not keep the runtime
        // (and with it the process) alive after the grace period.
        let spawned = std::thread::Builder::new()
            .name("telemetry-flush".into())
            .spawn(move || {
                if let Some(Err(err)) = meters.map(|m| m.shutdown()) {
                    tracing::warn!(error = %err, "failed to flush metrics");
                }
                if let Some(Err(err)) = tracer.map(|t| t.shutdown()) {
                    tracing::warn!(error = %err, "failed to flush spans");
                }
                // Logs last: a warning about a failed flush above can still be exported
                // (design D4).
                if let Some(Err(err)) = logger.map(|l| l.shutdown()) {
                    tracing::warn!(error = %err, "failed to flush logs");
                }
                // The receiver is gone after the grace period; nothing left to tell.
                done.send(()).ok(); // receiver may be gone
            });
        if let Err(err) = spawned {
            tracing::warn!(error = %err, "failed to start the telemetry flush");
            return;
        }
        if tokio::time::timeout(grace, flushed).await.is_err() {
            tracing::warn!("telemetry flush did not finish within the grace period");
        }
    }
}

/// The span layer for `provider`. Events of the exporters' own stack are left out, and so are
/// the `sqlx` targets: the query layer turns them into spans, and a slow query would otherwise
/// be in the trace twice, as a span and as an event on its parent (design D2).
pub fn trace_layer(provider: &SdkTracerProvider) -> BoxedLayer {
    tracing_opentelemetry::layer()
        .with_tracer(provider.tracer(TRACER_NAME))
        .with_filter(filter_fn(|meta| {
            let target = meta.target();
            !EXPORT_TARGETS.iter().any(|t| target.starts_with(t))
                && !matches!(target, queries::QUERY_TARGET | queries::ACQUIRE_TARGET)
        }))
        .boxed()
}

fn tracer_provider(
    exporter: impl opentelemetry_sdk::trace::SpanExporter + 'static,
    resource: Resource,
    sampling: Sampling,
) -> SdkTracerProvider {
    SdkTracerProvider::builder()
        .with_resource(resource)
        .with_sampler(sampling.sampler())
        .with_batch_exporter(exporter)
        .build()
}

/// The layer that turns `tracing` events into log records and exports them (design D1). The
/// trace ID and span ID of the entered span are added by the SDK (design, task 2.2).
///
/// Events of the exporters' own stack are left out, as the span layer leaves them out, and so
/// is `rustls`: with HTTP the client runs on a thread of its own, where the SDK's own
/// protection does not apply, and at `RUST_LOG=debug` rustls logs each handshake. All these
/// events stay on stdout (design D3). The `sqlx` targets stay in: a slow query is a log event.
pub fn logs_layer(provider: &SdkLoggerProvider) -> BoxedLayer {
    OpenTelemetryTracingBridge::new(provider)
        .with_filter(filter_fn(|meta| {
            let target = meta.target();
            !EXPORT_TARGETS.iter().any(|t| target.starts_with(t)) && !target.starts_with("rustls")
        }))
        .boxed()
}

fn logger_provider(
    exporter: impl opentelemetry_sdk::logs::LogExporter + 'static,
    resource: Resource,
) -> SdkLoggerProvider {
    SdkLoggerProvider::builder()
        .with_resource(resource)
        .with_batch_exporter(exporter)
        .build()
}

type Result<T, E = TelemetryError> = std::result::Result<T, E>;

/// The `/metrics` listener; stopped when dropped.
#[derive(Debug)]
struct MetricsServer {
    addr: SocketAddr,
    task: JoinHandle<()>,
}

impl Drop for MetricsServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Parses `OTEL_METRICS_EXPORTER`: a comma-separated list; unset or empty means `prometheus`.
fn parse_metrics_exporters(raw: Option<&str>) -> Result<Vec<MetricsExporter>> {
    let raw = raw.map(str::trim).filter(|v| !v.is_empty());
    let Some(raw) = raw else {
        return Ok(vec![MetricsExporter::Prometheus]);
    };
    let mut exporters = Vec::new();
    for name in raw.split(',').map(str::trim) {
        let exporter = match name {
            "prometheus" => MetricsExporter::Prometheus,
            "otlp" => MetricsExporter::Otlp,
            "none" => continue,
            other => {
                return Err(TelemetryError::invalid(
                    "OTEL_METRICS_EXPORTER",
                    other,
                    None,
                ));
            }
        };
        if !exporters.contains(&exporter) {
            exporters.push(exporter);
        }
    }
    Ok(exporters)
}

/// Parses an exporter variable that only `otlp` enables (`OTEL_TRACES_EXPORTER`,
/// `OTEL_LOGS_EXPORTER`); unset or empty means off, unlike the OpenTelemetry default.
fn parse_otlp_exporter(var: &'static str, raw: Option<&str>) -> Result<bool> {
    let raw = raw.map(str::trim).filter(|v| !v.is_empty());
    let Some(raw) = raw else {
        return Ok(false);
    };
    let mut enabled = false;
    for name in raw.split(',').map(str::trim) {
        match name {
            "otlp" => enabled = true,
            "none" => {}
            other => return Err(TelemetryError::invalid(var, other, None)),
        }
    }
    Ok(enabled)
}

/// Parses `OTEL_TRACES_EXPORTER`; `true` if traces are exported (only `otlp` does).
fn parse_traces_exporter(raw: Option<&str>) -> Result<bool> {
    parse_otlp_exporter("OTEL_TRACES_EXPORTER", raw)
}

/// Parses `OTEL_LOGS_EXPORTER`; `true` if logs are exported (only `otlp` does).
fn parse_logs_exporter(raw: Option<&str>) -> Result<bool> {
    parse_otlp_exporter("OTEL_LOGS_EXPORTER", raw)
}

/// Parses `OTEL_TRACES_SAMPLER` and its argument; unset means `parentbased_always_on`.
fn parse_sampling(name: Option<&str>, arg: Option<&str>) -> Result<Sampling> {
    let Some(name) = name.map(str::trim).filter(|v| !v.is_empty()) else {
        return Ok(Sampling::default());
    };
    let (parent_based, base) = match name.strip_prefix("parentbased_") {
        Some(base) => (true, base),
        None => (false, name),
    };
    let kind = match base {
        "always_on" => SamplingKind::AlwaysOn,
        "always_off" => SamplingKind::AlwaysOff,
        "traceidratio" => {
            let ratio = match arg.map(str::trim).filter(|v| !v.is_empty()) {
                Some(v) => v
                    .parse::<f64>()
                    .ok()
                    .filter(|r| (0.0..=1.0).contains(r))
                    .ok_or_else(|| {
                        TelemetryError::invalid(
                            "OTEL_TRACES_SAMPLER_ARG",
                            v,
                            Some("a ratio from 0 to 1"),
                        )
                    })?,
                None => 1.0,
            };
            SamplingKind::Ratio(ratio)
        }
        _ => return Err(TelemetryError::invalid("OTEL_TRACES_SAMPLER", name, None)),
    };
    Ok(Sampling { parent_based, kind })
}

/// Parses a protocol variable; unset or empty means `grpc`.
fn parse_protocol(var: &'static str, raw: Option<&str>) -> Result<Protocol> {
    match raw.map(str::trim).filter(|v| !v.is_empty()) {
        None | Some("grpc") => Ok(Protocol::Grpc),
        Some("http/protobuf") => Ok(Protocol::HttpProtobuf),
        Some(other) => Err(TelemetryError::invalid(
            var,
            other,
            Some("`grpc` or `http/protobuf`"),
        )),
    }
}

/// The protocol of one signal: its own variable, else the general one. An empty value counts as
/// unset; a set value is validated and names its own variable on error.
fn signal_protocol(var: &'static str, raw: Option<String>, general: Protocol) -> Result<Protocol> {
    match raw.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        Some(value) => parse_protocol(var, Some(value)),
        None => Ok(general),
    }
}

/// The endpoint of a signal exported over HTTP must start with `http://` or `https://`; the
/// error names the variable the value came from (the signal variable, else the general one).
/// An unset endpoint keeps the library's default.
fn check_endpoint(
    signal_var: &'static str,
    signal: Option<&str>,
    general: Option<&str>,
) -> Result<()> {
    let signal = signal.map(str::trim).filter(|v| !v.is_empty());
    let general = general.map(str::trim).filter(|v| !v.is_empty());
    let (var, value) = match signal {
        Some(value) => (signal_var, value),
        None => match general {
            Some(value) => ("OTEL_EXPORTER_OTLP_ENDPOINT", value),
            None => return Ok(()),
        },
    };
    if value.starts_with("http://") || value.starts_with("https://") {
        Ok(())
    } else {
        Err(TelemetryError::invalid(
            var,
            value,
            Some("an `http://` or `https://` URL"),
        ))
    }
}

/// The OTLP metric exporter over `protocol`. The protocol is chosen explicitly, so the
/// library's own default, which depends on its build features, never applies; over HTTP the
/// payload format is pinned too, because `.with_http()` alone would read the protocol variable
/// of the environment again (`resolve_protocol` in `opentelemetry-otlp`).
fn metric_exporter(protocol: Protocol) -> Result<MetricExporter> {
    match protocol {
        Protocol::Grpc => MetricExporter::builder()
            .with_tonic()
            .with_protocol(OtlpProtocol::Grpc)
            .build()
            .map_err(|e| TelemetryError::exporter("OTLP metric exporter", e)),
        Protocol::HttpProtobuf => MetricExporter::builder()
            .with_http()
            .with_protocol(OtlpProtocol::HttpBinary)
            .build()
            .map_err(|e| TelemetryError::exporter("OTLP metric exporter", e)),
    }
}

/// The OTLP span exporter over `protocol`, see [`metric_exporter`].
fn span_exporter(protocol: Protocol) -> Result<SpanExporter> {
    match protocol {
        Protocol::Grpc => SpanExporter::builder()
            .with_tonic()
            .with_protocol(OtlpProtocol::Grpc)
            .build()
            .map_err(|e| TelemetryError::exporter("OTLP span exporter", e)),
        Protocol::HttpProtobuf => SpanExporter::builder()
            .with_http()
            .with_protocol(OtlpProtocol::HttpBinary)
            .build()
            .map_err(|e| TelemetryError::exporter("OTLP span exporter", e)),
    }
}

/// The OTLP log exporter over `protocol`, see [`metric_exporter`].
fn log_exporter(protocol: Protocol) -> Result<LogExporter> {
    match protocol {
        Protocol::Grpc => LogExporter::builder()
            .with_tonic()
            .with_protocol(OtlpProtocol::Grpc)
            .build()
            .map_err(|e| TelemetryError::exporter("OTLP log exporter", e)),
        Protocol::HttpProtobuf => LogExporter::builder()
            .with_http()
            .with_protocol(OtlpProtocol::HttpBinary)
            .build()
            .map_err(|e| TelemetryError::exporter("OTLP log exporter", e)),
    }
}

/// The attributes of `OTEL_RESOURCE_ATTRIBUTES`.
fn env_resource() -> Resource {
    Resource::builder_empty()
        .with_detector(Box::new(EnvResourceDetector::new()))
        .build()
}

/// Resource precedence, lowest first: the defaults (component `service.name`, `service.version`,
/// `service.instance.id` = `instance_id`), the `from_env` attributes (`OTEL_RESOURCE_ATTRIBUTES`),
/// `OTEL_SERVICE_NAME` for `service.name`.
fn resource(settings: &Settings, instance_id: &str, from_env: &Resource) -> Resource {
    let copy = |r: &Resource| {
        r.iter()
            .map(|(k, v)| KeyValue::new(k.clone(), v.clone()))
            .collect::<Vec<_>>()
    };
    let builder = Resource::builder_empty()
        .with_attributes([
            KeyValue::new("service.name", settings.component_name),
            KeyValue::new("service.version", crate::VERSION),
            KeyValue::new("service.instance.id", instance_id.to_string()),
        ])
        .with_attributes(copy(from_env));
    match &settings.service_name {
        Some(name) => builder.with_service_name(name.clone()),
        None => builder,
    }
    .build()
}

/// The pod name (Kubernetes sets `HOSTNAME` to it), else the host name.
fn instance_id() -> String {
    std::env::var("HOSTNAME")
        .ok()
        .filter(|v| !v.is_empty())
        .or_else(|| {
            std::fs::read_to_string("/proc/sys/kernel/hostname")
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        })
        .unwrap_or_else(|| "unknown".to_string())
}

/// Serves `GET /metrics` from `registry` on `addr`.
async fn serve_metrics(addr: SocketAddr, registry: Registry) -> Result<MetricsServer> {
    let bind = |source| TelemetryError::Bind { addr, source };
    let listener = TcpListener::bind(addr).await.map_err(bind)?;
    let addr = listener.local_addr().map_err(bind)?;
    // No `http.request` span on purpose: a scrape every few seconds would drown the real ones.
    let router = Router::new()
        .route("/metrics", get(scrape))
        .with_state(registry);
    let task = tokio::spawn(async move {
        if let Err(err) = axum::serve(listener, router).await {
            tracing::error!(error = %err, "metrics listener failed");
        }
    });
    Ok(MetricsServer { addr, task })
}

async fn scrape(State(registry): State<Registry>) -> impl IntoResponse {
    let encoder = TextEncoder::new();
    let mut body = Vec::new();
    match encoder.encode(&registry.gather(), &mut body) {
        Ok(()) => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, encoder.format_type().to_string())],
            body,
        ),
        Err(err) => {
            tracing::error!(error = %err, "failed to encode metrics");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                [(header::CONTENT_TYPE, "text/plain".to_string())],
                Vec::new(),
            )
        }
    }
}

#[cfg(test)]
mod tests;
