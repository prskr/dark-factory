//! Sandbox provider implementation for Kubernetes: one plain Pod per run.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use df_core::TaskVolumeSpec;
use df_core::ids::RunId;
use df_core::seams::{
    PeerIdentity, ProviderError, RunSandboxSpec, SandboxEvent, SandboxProvider, SidecarLog,
};
use futures::stream::{BoxStream, Stream};
use futures::{StreamExt as _, future};
use k8s_openapi::api::core::v1::{
    ConfigMap, Event, LimitRange, PersistentVolumeClaim, Pod, ResourceQuota, Service, ServicePort,
};
use k8s_openapi::api::discovery::v1::EndpointSlice;
use k8s_openapi::api::networking::v1::NetworkPolicy;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::{ObjectMeta, OwnerReference};
use k8s_openapi::apimachinery::pkg::util::intstr::IntOrString;
use kube::Client;
use kube::api::{Api, DeleteParams, Patch, PatchParams, PostParams};
use kube::runtime::WatchStreamExt as _;
use kube::runtime::reflector::{self, ObjectRef, Store};
use kube::runtime::watcher;
use tokio::sync::broadcast;
use tokio::time::Instant;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::wrappers::errors::BroadcastStreamRecvError;
use tracing::{info, warn};

use crate::K8S_API_TIMEOUT;
use crate::config::ProvisioningConfig;
use crate::quota;
use crate::render::{
    RenderError, ResolvedClusterTarget, files_config_map_name, render_files_config_map,
    render_network_policy, render_pod, render_pvc,
};

mod pull_events;
mod sidecar_events;
mod sidecar_log;

pub use pull_events::map_image_pull_event;
use sidecar_events::{SidecarFailure, map_probe_event, sidecar_failure};

/// Trait providing resolved cluster targets for sandbox provisioning.
///
/// An `Err` means the targets could not be determined (for example the allowlist cannot be read,
/// or a target is temporarily unresolvable and has no earlier resolution:
/// [`ProviderError::Unavailable`]): provisioning fails and reconciliation keeps the run's
/// existing policy. A target that no longer resolves for good is not an error; the
/// implementation drops it, or reuses its last good resolution after a transient error (see
/// [`ClusterTargetResolver`]).
#[async_trait]
pub trait ClusterTargetsProvider: Send + Sync {
    async fn get_targets(
        &self,
        project_key: Option<&str>,
    ) -> Result<Vec<ResolvedClusterTarget>, ProviderError>;
}

/// Static cluster targets provider for testing and simple setups.
#[cfg(test)]
pub struct StaticClusterTargetsProvider {
    targets: Vec<ResolvedClusterTarget>,
}

#[cfg(test)]
impl StaticClusterTargetsProvider {
    pub fn new(targets: Vec<ResolvedClusterTarget>) -> Self {
        Self { targets }
    }
}

#[cfg(test)]
#[async_trait]
impl ClusterTargetsProvider for StaticClusterTargetsProvider {
    async fn get_targets(
        &self,
        _project_key: Option<&str>,
    ) -> Result<Vec<ResolvedClusterTarget>, ProviderError> {
        Ok(self.targets.clone())
    }
}

/// Why a rule could not be resolved, which decides whether an earlier resolution may be reused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ResolveError {
    /// Timeout, `5xx`/`408`/`429` answer, connection error, or a named port without a ready
    /// endpoint: the Service is probably unchanged, an earlier resolution may be reused.
    #[error("{0}")]
    Transient(String),
    /// `404`/`403`/other `4xx` answer, or a Service that no longer satisfies the rule (headless
    /// without `allowDns`, ports that do not match, no ports): the earlier resolution is stale.
    #[error("{0}")]
    Permanent(String),
}

fn is_permanent(err: &kube::Error) -> bool {
    matches!(err, kube::Error::Api(status)
        if (400..500).contains(&status.code) && status.code != 408 && status.code != 429)
}

/// Like [`api_call`], but keeps the error class.
async fn resolve_call<T>(
    what: &str,
    call: impl Future<Output = Result<T, kube::Error>>,
) -> Result<T, ResolveError> {
    match tokio::time::timeout(K8S_API_TIMEOUT, call).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(err)) if is_permanent(&err) => {
            Err(ResolveError::Permanent(format!("failed to {what}: {err}")))
        }
        Ok(Err(err)) => Err(ResolveError::Transient(format!("failed to {what}: {err}"))),
        Err(_) => Err(ResolveError::Transient(format!("timeout trying to {what}"))),
    }
}

/// Resolves a cluster service rule into a `ResolvedClusterTarget` by querying Kubernetes.
///
/// Errors are classified for [`ClusterTargetResolver`]: see [`ResolveError`].
///
/// A named `targetPort` is resolved through the Service's `EndpointSlices`, whose port entries are
/// named after the Service port's `name`. If it cannot be resolved the call fails instead of
/// guessing the Service port number.
pub async fn resolve_cluster_target(
    client: &Client,
    namespace: &str,
    service: &str,
    configured_ports: &[u16],
    allow_dns: bool,
) -> Result<ResolvedClusterTarget, ResolveError> {
    let services: Api<Service> = Api::namespaced(client.clone(), namespace);
    let svc = resolve_call(
        &format!("get service `{namespace}/{service}`"),
        services.get(service),
    )
    .await?;

    let svc_spec = svc.spec.as_ref();
    let cluster_ip_str = svc_spec.and_then(|s| s.cluster_ip.as_deref());
    let is_headless = cluster_ip_str.is_none_or(|ip| ip.is_empty() || ip == "None");
    let cluster_ip = if is_headless {
        None
    } else {
        cluster_ip_str.and_then(|ip| ip.parse::<IpAddr>().ok())
    };

    if is_headless && !allow_dns {
        return Err(ResolveError::Permanent(format!(
            "headless service `{namespace}/{service}` not allowed without allowDns"
        )));
    }

    let pod_selector = svc_spec
        .and_then(|s| s.selector.clone())
        .filter(|sel| !sel.is_empty());

    let has_named_target_port = svc_spec
        .and_then(|s| s.ports.as_ref())
        .is_some_and(|ports| {
            ports
                .iter()
                .any(|p| matches!(p.target_port, Some(IntOrString::String(_))))
        });

    let needs_endpoints = pod_selector.is_none() || is_headless || has_named_target_port;
    let endpoint_slices = if needs_endpoints {
        list_endpoint_slices(client, namespace, service).await?
    } else {
        Vec::new()
    };

    let service_ports = svc_spec
        .and_then(|s| s.ports.as_deref())
        .unwrap_or_default();
    let target_ports = resolve_target_ports(
        service_ports,
        &endpoint_slices,
        configured_ports,
        &format!("{namespace}/{service}"),
    )?;

    let endpoint_ips = if pod_selector.is_none() || is_headless {
        endpoint_ips(&endpoint_slices)
    } else {
        Vec::new()
    };

    Ok(ResolvedClusterTarget {
        namespace: namespace.to_string(),
        service: service.to_string(),
        cluster_ip,
        is_headless,
        allow_dns,
        pod_selector,
        target_ports,
        endpoint_ips,
    })
}

/// Lists the `EndpointSlices` of a Service.
async fn list_endpoint_slices(
    client: &Client,
    namespace: &str,
    service: &str,
) -> Result<Vec<EndpointSlice>, ResolveError> {
    let slices: Api<EndpointSlice> = Api::namespaced(client.clone(), namespace);
    let lp =
        kube::api::ListParams::default().labels(&format!("kubernetes.io/service-name={service}"));
    Ok(resolve_call(
        &format!("list EndpointSlices for `{namespace}/{service}`"),
        slices.list(&lp),
    )
    .await?
    .items)
}

/// The sorted, distinct target ports of the Service ports the operator allows
/// (`configured_ports`; empty means all). `name` is `namespace/service`, for errors.
fn resolve_target_ports(
    service_ports: &[ServicePort],
    endpoint_slices: &[EndpointSlice],
    configured_ports: &[u16],
    name: &str,
) -> Result<Vec<u16>, ResolveError> {
    let mut target_ports: Vec<u16> = Vec::new();
    for p in service_ports {
        let port_num = u16::try_from(p.port).map_err(|_out_of_range| {
            ResolveError::Permanent(format!("invalid Service port: {}", p.port))
        })?;
        if !configured_ports.is_empty() && !configured_ports.contains(&port_num) {
            continue;
        }
        match &p.target_port {
            Some(IntOrString::Int(tp)) => {
                target_ports.push(u16::try_from(*tp).map_err(|_error| {
                    ResolveError::Permanent(format!("invalid numeric target port: {tp}"))
                })?);
            }
            Some(IntOrString::String(target_name)) => {
                target_ports.extend(named_target_ports(p, target_name, endpoint_slices, name)?);
            }
            None => target_ports.push(port_num),
        }
    }
    if service_ports.is_empty() {
        // A Service without ports (headless): the operator's configured ports are the source.
        target_ports.extend_from_slice(configured_ports);
    } else if target_ports.is_empty() {
        return Err(ResolveError::Permanent(format!(
            "none of the configured ports {configured_ports:?} is a port of service `{name}`"
        )));
    }
    target_ports.sort_unstable();
    target_ports.dedup();
    if target_ports.is_empty() {
        // An empty list would render a rule that allows every port.
        return Err(ResolveError::Permanent(format!(
            "service `{name}` has no ports and none are configured"
        )));
    }
    Ok(target_ports)
}

/// Resolves a named `targetPort` of the Service port `p` through the `EndpointSlices`.
fn named_target_ports(
    p: &ServicePort,
    target_name: &str,
    endpoint_slices: &[EndpointSlice],
    name: &str,
) -> Result<Vec<u16>, ResolveError> {
    // EndpointSlice ports carry the Service port's name, not the targetPort name.
    // Pods may use different numbers for the same name (separate slices): take all.
    let service_port_name = p.name.as_deref().unwrap_or_default();
    let ports: Vec<u16> = endpoint_slices
        .iter()
        .filter_map(|s| s.ports.as_ref())
        .flatten()
        .filter(|ep| ep.name.as_deref().unwrap_or_default() == service_port_name)
        .filter_map(|ep| ep.port.and_then(|pt| u16::try_from(pt).ok()))
        .collect();
    if ports.is_empty() {
        return Err(ResolveError::Transient(format!(
            "cannot resolve named targetPort `{target_name}` of port `{service_port_name}` of service `{name}`: no matching EndpointSlice port"
        )));
    }
    Ok(ports)
}

/// The addresses of all endpoints of the slices.
fn endpoint_ips(endpoint_slices: &[EndpointSlice]) -> Vec<IpAddr> {
    endpoint_slices
        .iter()
        .flat_map(|slice| slice.endpoints.iter().flatten())
        .flat_map(|ep| ep.addresses.iter().filter_map(|a| a.parse::<IpAddr>().ok()))
        .collect()
}

/// A cluster Service an egress rule allows, as configured (not yet resolved).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ClusterServiceRef {
    pub namespace: String,
    pub service: String,
    /// Allowed Service ports; empty means all of the Service's ports.
    pub ports: Vec<u16>,
    pub allow_dns: bool,
}

/// The result of [`ClusterTargetResolver::resolve`].
#[derive(Debug, Clone, Default)]
pub struct ClusterTargetResolution {
    /// The resolved targets, including rules kept at their last good resolution.
    pub targets: Vec<ResolvedClusterTarget>,
    /// Rules that failed transiently and have no cached resolution: the target list lacks them
    /// for now, but they may resolve on the next attempt.
    pub unavailable: Vec<ClusterServiceRef>,
}

impl ClusterTargetResolution {
    /// The resolved targets, or [`ProviderError::Unavailable`] naming each unavailable rule as
    /// `<namespace>/<service>` (see [`ClusterTargetsProvider`]).
    pub fn into_targets(self) -> Result<Vec<ResolvedClusterTarget>, ProviderError> {
        if self.unavailable.is_empty() {
            return Ok(self.targets);
        }
        let names = self
            .unavailable
            .iter()
            .map(|rule| format!("{}/{}", rule.namespace, rule.service))
            .collect::<Vec<_>>()
            .join(", ");
        Err(ProviderError::Unavailable(format!(
            "cluster target(s) temporarily unresolvable: {names}"
        )))
    }
}

/// Resolves allowlist rules against the cluster, one rule at a time.
///
/// A rule that cannot be resolved never blocks the others:
/// - on a transient error ([`ResolveError::Transient`]) the last good resolution of the rule is
///   used, with a warning, so a hiccup does not revoke access a live run needs;
/// - on a permanent error ([`ResolveError::Permanent`], e.g. the Service was deleted) the cached
///   resolution is evicted and the rule is skipped with a warning naming it, so stale access is
///   not kept;
/// - on a transient error without a cached resolution the rule is skipped (fail closed) and
///   reported in [`ClusterTargetResolution::unavailable`].
///
/// The cache is kept per scope (the project key of the call; per-project calls pass different
/// rule sets) and pruned to the rules of the latest call of that scope, so a removed rule that
/// is added again later starts without history.
pub struct ClusterTargetResolver {
    client: Client,
    last_good: std::sync::Mutex<LastGood>,
}

type LastGood = HashMap<Option<String>, HashMap<ClusterServiceRef, ResolvedClusterTarget>>;

impl ClusterTargetResolver {
    pub fn new(client: Client) -> Self {
        Self {
            client,
            last_good: std::sync::Mutex::default(),
        }
    }

    /// Resolves `rules`, which apply to `scope` (the project key, `None` for instance-wide).
    // ponytail: rules resolve one after another (worst case 2 API calls of K8S_API_TIMEOUT per
    // rule); resolve concurrently if allowlists grow large.
    pub async fn resolve(
        &self,
        scope: Option<&str>,
        rules: &[ClusterServiceRef],
    ) -> ClusterTargetResolution {
        let scope = scope.map(str::to_string);
        let mut targets = Vec::with_capacity(rules.len());
        let mut unavailable = Vec::new();
        for rule in rules {
            let resolved = resolve_cluster_target(
                &self.client,
                &rule.namespace,
                &rule.service,
                &rule.ports,
                rule.allow_dns,
            )
            .await;
            // The guard is never held across an await.
            let mut cache = self
                .last_good
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let scoped = cache.entry(scope.clone()).or_default();
            match resolved {
                Ok(target) => {
                    scoped.insert(rule.clone(), target.clone());
                    targets.push(target);
                }
                Err(err @ ResolveError::Transient(_)) => {
                    if let Some(previous) = scoped.get(rule) {
                        warn!(error = %err, namespace = %rule.namespace, service = %rule.service, "cannot resolve allowlist rule; using its last good resolution");
                        targets.push(previous.clone());
                    } else {
                        warn!(error = %err, namespace = %rule.namespace, service = %rule.service, "cannot resolve allowlist rule and it has no earlier resolution");
                        unavailable.push(rule.clone());
                    }
                }
                Err(err @ ResolveError::Permanent(_)) => {
                    scoped.remove(rule);
                    warn!(error = %err, namespace = %rule.namespace, service = %rule.service, "allowlist rule no longer resolves; dropping it from the policy");
                }
            }
        }
        let mut cache = self
            .last_good
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        cache
            .entry(scope)
            .or_default()
            .retain(|rule, _| rules.contains(rule));
        ClusterTargetResolution {
            targets,
            unavailable,
        }
    }
}

/// Parses a SPIFFE URI SAN formatted as `spiffe://dark-factory/ns/<ns>/pod/<name>/<uid>`.
pub fn parse_spiffe_san(san: &str) -> Option<(&str, &str, &str)> {
    let rest = san.strip_prefix("spiffe://dark-factory/ns/")?;
    let (ns, rest) = rest.split_once("/pod/")?;
    let (name, uid) = rest.split_once('/')?;
    if ns.is_empty() || name.is_empty() || uid.is_empty() || uid.contains('/') {
        return None;
    }
    Some((ns, name, uid))
}

/// Resolves peer mTLS identity using the cached Pod reflector.
pub fn resolve_identity_from_pod_store(
    peer: &PeerIdentity,
    sandbox_namespace: &str,
    instance_name: &str,
    pod_store: &Store<Pod>,
) -> Option<RunId> {
    let (ns, pod_name, uid) = parse_spiffe_san(&peer.uri_san)?;
    if ns != sandbox_namespace {
        return None;
    }

    let pod_ref = ObjectRef::new(pod_name).within(sandbox_namespace);
    let pod = pod_store.get(&pod_ref)?;

    // Verify UID
    if pod.metadata.uid.as_deref() != Some(uid) {
        return None;
    }

    // Verify peer IP matches pod IP
    let pod_ip_str = pod.status.as_ref().and_then(|s| s.pod_ip.as_ref())?;
    let pod_ip: IpAddr = pod_ip_str.parse().ok()?;
    if pod_ip != peer.peer_ip {
        return None;
    }

    // Verify instance label (a second line of defence: the reflector already filters by it)
    let labels = pod.metadata.labels.as_ref()?;
    if labels.get("dark-factory.io/instance").map(String::as_str) != Some(instance_name) {
        return None;
    }

    run_id_from_metadata(&pod.metadata)
}

/// `<reason> (exit code <n>)` of the terminated `agent` container, e.g. `OOMKilled (exit code 137)`.
fn agent_termination(status: &k8s_openapi::api::core::v1::PodStatus) -> Option<String> {
    let terminated = status
        .container_statuses
        .iter()
        .flatten()
        .find(|cs| cs.name == "agent")?
        .state
        .as_ref()?
        .terminated
        .as_ref()?;
    let reason = terminated.reason.as_deref().filter(|r| !r.is_empty())?;
    Some(format!("{reason} (exit code {})", terminated.exit_code))
}

/// The most a pod `status.message` contributes to a run detail; a longer message is cut on a
/// character boundary. The detail is stored as `TEXT` and the web UI only truncates it with CSS,
/// so this is the one place that limits its length.
const MESSAGE_CAP: usize = 256;

/// `text` cut to at most [`MESSAGE_CAP`] bytes, on a character boundary.
fn cap_message(text: &str) -> &str {
    if text.len() <= MESSAGE_CAP {
        return text;
    }
    let mut end = MESSAGE_CAP;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// The detail of a failed pod: the pod `reason` with its `message` as `<reason>: <message>`,
/// else the terminated `agent` container, else the message alone, else `pod failed`.
fn failed_pod_reason(status: &k8s_openapi::api::core::v1::PodStatus) -> String {
    let message = status
        .message
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(cap_message);
    match status.reason.as_deref().filter(|r| !r.is_empty()) {
        Some(reason) => match message {
            Some(message) => format!("{reason}: {message}"),
            None => reason.to_string(),
        },
        None => agent_termination(status)
            .or_else(|| message.map(str::to_string))
            .unwrap_or_else(|| "pod failed".to_string()),
    }
}

/// Derives a `SandboxEvent` transition from a Pod's current state.
pub fn map_pod_event(pod: &Pod) -> Option<SandboxEvent> {
    let run_id = run_id_from_metadata(&pod.metadata)?;

    // 1. Deletion timestamp set
    if pod.metadata.deletion_timestamp.is_some() {
        return Some(SandboxEvent::Gone {
            run_id,
            reason: "pod deleted".to_string(),
        });
    }

    let status = pod.status.as_ref()?;

    // 2. Failed phase
    if status.phase.as_deref() == Some("Failed") {
        return Some(SandboxEvent::Gone {
            run_id,
            reason: failed_pod_reason(status),
        });
    }

    // 3. Completed without a run report
    if status.phase.as_deref() == Some("Succeeded") {
        return Some(SandboxEvent::Gone {
            run_id,
            reason: "pod completed".to_string(),
        });
    }

    // 4. A sidecar that did not start. One killed by a signal is not reported here: the tracker
    //    waits for the probe event first.
    match sidecar_failure(pod) {
        Some(SidecarFailure::Now(reason)) => return Some(SandboxEvent::Gone { run_id, reason }),
        Some(SidecarFailure::AwaitProbeEvent(_)) => return None,
        None => {}
    }

    // 5. Container waiting errors (e.g. ErrImagePull, ImagePullBackOff, CreateContainerConfigError)
    {
        for cs in status.container_statuses.iter().flatten() {
            if let Some(ref state) = cs.state
                && let Some(ref waiting) = state.waiting
                && let Some("ErrImagePull" | "ImagePullBackOff" | "CreateContainerConfigError") =
                    waiting.reason.as_deref()
            {
                let msg = waiting.message.as_deref().unwrap_or_default();
                let reason = if msg.is_empty() {
                    waiting.reason.clone().unwrap_or_default()
                } else {
                    format!("{}: {}", waiting.reason.as_deref().unwrap_or_default(), msg)
                };
                return Some(SandboxEvent::Gone { run_id, reason });
            }
        }
    }

    // 6. Running with IP -> Started
    if status.phase.as_deref() == Some("Running")
        && let Some(ref ip_str) = status.pod_ip
        && let Ok(ip) = ip_str.parse::<IpAddr>()
    {
        return Some(SandboxEvent::Started { run_id, pod_ip: ip });
    }

    None
}

/// Extracts `RunId` from an object's `dark-factory.io/run-id` label.
pub fn run_id_from_metadata(meta: &ObjectMeta) -> Option<RunId> {
    meta.labels
        .as_ref()
        .and_then(|l| l.get("dark-factory.io/run-id"))
        .and_then(|id_str| id_str.parse::<RunId>().ok())
}

/// Derives a `SandboxEvent::Gone` event from a Pod deletion.
pub fn map_pod_delete_event(pod: &Pod) -> Option<SandboxEvent> {
    let run_id = run_id_from_metadata(&pod.metadata)?;
    Some(SandboxEvent::Gone {
        run_id,
        reason: "pod deleted".to_string(),
    })
}

/// Kubernetes sandbox and workspace volume provider.
#[derive(Clone)]
pub struct K8sSandboxProvider {
    client: Client,
    config: ProvisioningConfig,
    targets_provider: Arc<dyn ClusterTargetsProvider>,
    pod_store: Store<Pod>,
    events_tx: broadcast::Sender<SandboxEvent>,
}

impl K8sSandboxProvider {
    /// Creates a new `K8sSandboxProvider`.
    pub fn new(
        client: Client,
        config: ProvisioningConfig,
        targets_provider: Arc<dyn ClusterTargetsProvider>,
        pod_store: Store<Pod>,
    ) -> Self {
        let (events_tx, _) = broadcast::channel(128);
        Self {
            client,
            config,
            targets_provider,
            pod_store,
            events_tx,
        }
    }

    /// Starts the sandbox provider: a pod reflector and a watcher on the pods' core v1 Events
    /// (image pull failures, design D3), both with backoff.
    ///
    /// The returned future drives both watchers and the event translation; the caller owns it
    /// and must run it for the provider to see changes.
    pub fn start(
        client: Client,
        config: ProvisioningConfig,
        targets_provider: Arc<dyn ClusterTargetsProvider>,
    ) -> (
        Arc<Self>,
        std::pin::Pin<Box<dyn Future<Output = ()> + Send>>,
    ) {
        let selector = format!("dark-factory.io/instance={}", config.instance_name);

        let (pod_store, pod_writer) = reflector::store();
        let pod_api: Api<Pod> = Api::namespaced(client.clone(), &config.sandbox.namespace);
        let pod_watcher =
            watcher(pod_api, watcher::Config::default().labels(&selector)).default_backoff();
        let pod_reflector = reflector::reflector(pod_writer, pod_watcher);
        let event_api: Api<Event> = Api::namespaced(client.clone(), &config.sandbox.namespace);
        let event_watcher = watcher(
            event_api,
            watcher::Config::default().fields("involvedObject.kind=Pod"),
        )
        .default_backoff()
        .applied_objects();

        let namespace = config.sandbox.namespace.clone();
        let provider = Arc::new(Self::new(client, config, targets_provider, pod_store));

        let prov_for_events = provider.clone();
        let watcher_task = Box::pin(async move {
            let pod_store = prov_for_events.pod_store.clone();
            forward_events(
                pod_reflector.boxed(),
                event_watcher.boxed(),
                &pod_store,
                &namespace,
                |event| prov_for_events.emit_event(event),
            )
            .await;
        });

        (provider, watcher_task)
    }

    /// Emits a sandbox event to listeners.
    pub fn emit_event(&self, event: SandboxEvent) {
        // Best-effort broadcast; receivers might be closed or dropped.
        self.events_tx.send(event).ok(); // receiver may be gone
    }

    fn pod_api(&self) -> Api<Pod> {
        Api::namespaced(self.client.clone(), &self.config.sandbox.namespace)
    }

    /// Refuses a pod that the namespace's quotas can never admit, as an invalid specification:
    /// unlike a quota rejection it is not retried as `capacity`.
    async fn check_quota(&self, pod: &Pod) -> Result<(), ProviderError> {
        let namespace = &self.config.sandbox.namespace;
        let quotas: Api<ResourceQuota> = Api::namespaced(self.client.clone(), namespace);
        let ranges: Api<LimitRange> = Api::namespaced(self.client.clone(), namespace);
        let params = kube::api::ListParams::default();
        let quotas = api_call("list ResourceQuotas", quotas.list(&params)).await?;
        let ranges = api_call("list LimitRanges", ranges.list(&params)).await?;
        let Some(spec) = &pod.spec else {
            return Ok(());
        };
        quota::check_quota(spec, &quotas.items, &ranges.items).map_err(ProviderError::InvalidSpec)
    }

    /// Creates the run's policy without an owner. A policy of an earlier attempt is kept; the
    /// apply that sets the owner brings it up to date.
    async fn create_policy(
        &self,
        netpols: &Api<NetworkPolicy>,
        spec: &RunSandboxSpec,
        pod_name: &str,
        targets: &[ResolvedClusterTarget],
    ) -> Result<(), ProviderError> {
        let mut netpol = render_network_policy(
            spec.run_id,
            &spec.task_key,
            pod_name,
            "",
            targets,
            &self.config,
        );
        netpol.metadata.owner_references = None;
        api_call(&format!("create NetworkPolicy `{pod_name}`"), async {
            match netpols.create(&PostParams::default(), &netpol).await {
                Err(kube::Error::Api(status)) if status.code == 409 => Ok(()),
                other => other.map(drop),
            }
        })
        .await
    }

    /// Deletes the policies of a run that no pod owns: provisioning stopped before the pod
    /// existed or before it became the owner.
    async fn delete_ownerless_policies(&self, run_id: RunId) -> Result<(), ProviderError> {
        let netpols: Api<NetworkPolicy> =
            Api::namespaced(self.client.clone(), &self.config.sandbox.namespace);
        let selector = kube::api::ListParams::default().labels(&format!(
            "dark-factory.io/instance={},dark-factory.io/run-id={run_id}",
            self.config.instance_name
        ));
        let policies =
            api_call("list NetworkPolicies for teardown", netpols.list(&selector)).await?;
        for policy in policies {
            if policy.metadata.owner_references.is_some() {
                continue;
            }
            let Some(name) = policy.metadata.name else {
                continue;
            };
            api_call(&format!("delete NetworkPolicy `{name}`"), async {
                match netpols.delete(&name, &DeleteParams::default()).await {
                    Err(kube::Error::Api(status)) if status.code == 404 => Ok(()),
                    other => other.map(drop),
                }
            })
            .await?;
        }
        Ok(())
    }

    /// The pods of this instance labelled with `run_id`.
    async fn list_run_pods(
        &self,
        run_id: RunId,
        what: &str,
    ) -> Result<kube::api::ObjectList<Pod>, ProviderError> {
        let list_params = kube::api::ListParams::default().labels(&format!(
            "dark-factory.io/instance={},dark-factory.io/run-id={run_id}",
            self.config.instance_name
        ));
        api_call(what, self.pod_api().list(&list_params)).await
    }

    fn config_map_api(&self) -> Api<ConfigMap> {
        Api::namespaced(self.client.clone(), &self.config.sandbox.namespace)
    }

    /// Creates the `ConfigMap` with the sidecar files, owned by the pod: the kubelet mounts it
    /// as soon as it exists, and it goes with the pod. An existing one is kept.
    async fn create_files_config_map(
        &self,
        spec: &RunSandboxSpec,
        pod_name: &str,
        pod_uid: &str,
    ) -> Result<(), ProviderError> {
        let owner = OwnerReference {
            api_version: "v1".to_string(),
            kind: "Pod".to_string(),
            name: pod_name.to_string(),
            uid: pod_uid.to_string(),
            ..Default::default()
        };
        let map = render_files_config_map(spec, &self.config, owner)
            .map_err(|e| ProviderError::InvalidSpec(e.to_string()))?;
        let Some(map) = map else {
            return Ok(());
        };
        let maps = self.config_map_api();
        api_call(
            &format!("create the files ConfigMap of pod `{pod_name}`"),
            async {
                match maps.create(&PostParams::default(), &map).await {
                    Err(kube::Error::Api(status)) if status.code == 409 => Ok(()),
                    other => other.map(drop),
                }
            },
        )
        .await
    }

    /// Whether `pod` still waits to start and the files `ConfigMap` it mounts is missing: the
    /// provisioning was interrupted between the two and has to run again.
    async fn lacks_files_config_map(&self, pod: &Pod) -> Result<bool, ProviderError> {
        let phase = pod
            .status
            .as_ref()
            .and_then(|status| status.phase.as_deref());
        let Some(name) = pod.metadata.name.as_deref() else {
            return Ok(false);
        };
        let map = files_config_map_name(name);
        let mounts_it = pod
            .spec
            .iter()
            .flat_map(|spec| spec.volumes.iter().flatten())
            .any(|volume| volume.config_map.as_ref().is_some_and(|c| c.name == map));
        if !mounts_it || !matches!(phase, None | Some("Pending")) {
            return Ok(false);
        }
        let maps = self.config_map_api();
        let found = api_call(&format!("get ConfigMap `{map}`"), maps.get_opt(&map)).await?;
        Ok(found.is_none())
    }
}

#[async_trait]
impl SandboxProvider for K8sSandboxProvider {
    async fn ensure_task_volume(&self, task: &TaskVolumeSpec) -> Result<(), ProviderError> {
        let pvcs: Api<PersistentVolumeClaim> =
            Api::namespaced(self.client.clone(), &self.config.sandbox.namespace);
        let pvc = render_pvc(task, &self.config);
        let name = task.task_key.volume_name();

        let patch = Patch::Apply(&pvc);
        let params = PatchParams::apply("dark-factory").force();
        api_call(
            &format!("ensure task PVC `{name}`"),
            pvcs.patch(&name, &params, &patch),
        )
        .await?;

        info!(task_key = %task.task_key, volume = %name, "task PVC ensured");
        Ok(())
    }

    async fn sidecar_logs(&self, run_id: RunId, name: &str) -> Result<SidecarLog, ProviderError> {
        let pods = self.list_run_pods(run_id, "list pods of a run").await?;
        let pod = pods.items.first().ok_or_else(|| {
            ProviderError::NotFound(format!("the sandbox of run {run_id} is gone"))
        })?;
        sidecar_log::read(&self.pod_api(), pod, name).await
    }

    async fn delete_task_volume(&self, task: &TaskVolumeSpec) -> Result<(), ProviderError> {
        let pvcs: Api<PersistentVolumeClaim> =
            Api::namespaced(self.client.clone(), &self.config.sandbox.namespace);
        let name = task.task_key.volume_name();

        let deleted = tokio::time::timeout(
            K8S_API_TIMEOUT,
            pvcs.delete(&name, &DeleteParams::default()),
        )
        .await;
        match deleted {
            Ok(Ok(_)) => info!(task_key = %task.task_key, volume = %name, "task PVC deleted"),
            Ok(Err(kube::Error::Api(e))) if e.code == 404 => {
                info!(task_key = %task.task_key, volume = %name, "task PVC already gone");
            }
            Ok(Err(e)) => {
                return Err(ProviderError::Backend(format!(
                    "failed to delete task PVC `{name}`: {e}"
                )));
            }
            Err(_elapsed) => {
                return Err(ProviderError::Backend(format!(
                    "timeout trying to delete task PVC `{name}`"
                )));
            }
        }
        Ok(())
    }

    async fn provision(&self, spec: &RunSandboxSpec) -> Result<(), ProviderError> {
        let netpols: Api<NetworkPolicy> =
            Api::namespaced(self.client.clone(), &self.config.sandbox.namespace);

        let targets = self
            .targets_provider
            .get_targets(Some(spec.project_key.as_str()))
            .await?;

        let pod = render_pod(spec, &targets, &self.config).map_err(|e| match e {
            RenderError::HeadlessServiceNotAllowed { namespace, service } => {
                ProviderError::InvalidSpec(format!(
                    "headless service `{namespace}/{service}` not allowed without allowDns"
                ))
            }
            e @ (RenderError::NoHarnessImage { .. } | RenderError::InvalidFilePath(_)) => {
                ProviderError::InvalidSpec(e.to_string())
            }
        })?;

        let pod_name = pod
            .metadata
            .name
            .clone()
            .ok_or_else(|| ProviderError::InvalidSpec("pod name is missing".to_string()))?;
        self.check_quota(&pod).await?;
        // The policy exists before the pod, so no container of the run starts without it.
        self.create_policy(&netpols, spec, &pod_name, &targets)
            .await?;
        // A pod spec is immutable, so the pod is created, not applied: an existing pod of the
        // run is kept (its UID is needed for the policy's owner reference either way).
        let pods = self.pod_api();
        let created = api_call(&format!("create Pod `{pod_name}`"), async {
            match pods.create(&PostParams::default(), &pod).await {
                Err(kube::Error::Api(status))
                    if status.code == 409 && status.reason == "AlreadyExists" =>
                {
                    pods.get(&pod_name).await
                }
                other => other,
            }
        })
        .await?;
        let pod_uid = created.metadata.uid.ok_or_else(|| {
            ProviderError::Backend(format!("Pod `{pod_name}` has no UID in the API answer"))
        })?;

        let netpol = render_network_policy(
            spec.run_id,
            &spec.task_key,
            &pod_name,
            &pod_uid,
            &targets,
            &self.config,
        );
        let netpol_name = netpol.metadata.name.clone().ok_or_else(|| {
            ProviderError::InvalidSpec("network policy name is missing".to_string())
        })?;
        let netpol_patch = Patch::Apply(&netpol);
        let params = PatchParams::apply("dark-factory").force();
        api_call(
            &format!("apply NetworkPolicy `{netpol_name}`"),
            netpols.patch(&netpol_name, &params, &netpol_patch),
        )
        .await?;

        self.create_files_config_map(spec, &pod_name, &pod_uid)
            .await?;

        info!(run_id = %spec.run_id, pod = %pod_name, "pod and network policy provisioned");
        Ok(())
    }

    async fn teardown(&self, run_id: RunId) -> Result<(), ProviderError> {
        let pods = self.pod_api();
        let matching = self.list_run_pods(run_id, "list pods for teardown").await?;

        for pod in matching {
            if let Some(name) = pod.metadata.name {
                let deleted = tokio::time::timeout(
                    K8S_API_TIMEOUT,
                    pods.delete(&name, &DeleteParams::default()),
                )
                .await;
                match deleted {
                    Ok(Ok(_)) => {
                        info!(run_id = %run_id, pod = %name, "pod deleted during teardown");
                    }
                    Ok(Err(kube::Error::Api(e))) if e.code == 404 => {}
                    Ok(Err(e)) => {
                        return Err(ProviderError::Backend(format!(
                            "failed to delete pod `{name}`: {e}"
                        )));
                    }
                    Err(_) => {
                        return Err(ProviderError::Backend(format!(
                            "timeout deleting pod `{name}`"
                        )));
                    }
                }
            }
        }

        self.delete_ownerless_policies(run_id).await
    }

    async fn sandbox_exists(&self, run_id: RunId) -> Result<bool, ProviderError> {
        let matching = self.list_run_pods(run_id, "list pods of a run").await?;
        for pod in &matching.items {
            if self.lacks_files_config_map(pod).await? {
                return Ok(false);
            }
        }
        Ok(!matching.items.is_empty())
    }

    async fn resolve_identity(&self, peer: &PeerIdentity) -> Option<RunId> {
        resolve_identity_from_pod_store(
            peer,
            &self.config.sandbox.namespace,
            &self.config.instance_name,
            &self.pod_store,
        )
    }

    fn events(&self) -> BoxStream<'static, SandboxEvent> {
        let rx = self.events_tx.subscribe();
        BroadcastStream::new(rx)
            .filter_map(|res| {
                future::ready(match res {
                    Ok(event) => Some(event),
                    Err(BroadcastStreamRecvError::Lagged(skipped)) => {
                        warn!(skipped, "sandbox event subscriber lagged; events were lost");
                        None
                    }
                })
            })
            .boxed()
    }
}

/// Runs a Kubernetes API call under [`K8S_API_TIMEOUT`] and maps failures to a backend error
/// that names `what`.
async fn api_call<T>(
    what: &str,
    call: impl Future<Output = Result<T, kube::Error>>,
) -> Result<T, ProviderError> {
    match tokio::time::timeout(K8S_API_TIMEOUT, call).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(err)) if is_quota_rejection(&err) => {
            Err(ProviderError::Capacity(format!("failed to {what}: {err}")))
        }
        Ok(Err(err)) => Err(ProviderError::Backend(format!("failed to {what}: {err}"))),
        Err(_) => Err(ProviderError::Backend(format!("timeout trying to {what}"))),
    }
}

/// Whether the API server rejected the request because a resource quota is exceeded: a 403
/// `Forbidden` whose message or causes name the quota. Any other `Forbidden` (RBAC, admission)
/// is an ordinary failure.
fn is_quota_rejection(err: &kube::Error) -> bool {
    let kube::Error::Api(status) = err else {
        return false;
    };
    status.code == 403
        && status.reason == "Forbidden"
        && std::iter::once(status.message.as_str())
            .chain(
                status
                    .details
                    .iter()
                    .flat_map(|d| &d.causes)
                    .map(|c| c.message.as_str()),
            )
            .any(|text| text.contains("exceeded quota"))
}

/// Translates pod watch events into [`SandboxEvent`]s, at most one `Started` and one
/// `Gone` per run.
///
/// A relist (`Init` .. `InitDone`) never sends `Delete`: runs whose pod vanished while
/// the watch was down are only noticed by comparing what was known with what the relist
/// returned. Only objects seen by this process are known; after a control plane restart nothing
/// is known; a run whose pod disappeared meanwhile is ended by the scheduler's startup sweep
/// (`Scheduler::sweep_lost_sandboxes` in `df-orchestrator`).
#[derive(Default)]
struct EventTracker {
    started: HashSet<RunId>,
    // One entry per run for the process lifetime.
    // ponytail: unbounded; prune when a run's teardown completes if this ever matters.
    gone: HashSet<RunId>,
    /// Runs with a pod seen so far.
    pods: HashSet<RunId>,
    /// Runs returned between `Init` and `InitDone` of the current relist.
    relisted_pods: HashSet<RunId>,
    /// Sidecar terminations waiting for the event of a failed startup probe: when to report
    /// them, and the reason then.
    awaiting_probe: HashMap<RunId, (Instant, String)>,
}

/// How long a killed sidecar waits for the kubelet's probe event.
const PROBE_EVENT_WAIT: Duration = Duration::from_secs(5);

impl EventTracker {
    fn dedupe(&mut self, event: SandboxEvent) -> Option<SandboxEvent> {
        match event {
            SandboxEvent::Started { run_id, .. } => {
                (!self.gone.contains(&run_id) && self.started.insert(run_id)).then_some(event)
            }
            SandboxEvent::Gone { run_id, .. } => {
                self.started.remove(&run_id);
                self.gone.insert(run_id).then_some(event)
            }
        }
    }

    fn gone_events(&mut self, run_ids: Vec<RunId>, reason: &str) -> Vec<SandboxEvent> {
        run_ids
            .into_iter()
            .filter_map(|run_id| {
                self.dedupe(SandboxEvent::Gone {
                    run_id,
                    reason: reason.to_string(),
                })
            })
            .collect()
    }

    /// Maps a core v1 Event of the stored `pod` with [`map_image_pull_event`]; a run already
    /// reported `Gone` (for example through its container status) is not reported again.
    fn image_pull_event(&mut self, event: &Event, pod: Option<&Pod>) -> Option<SandboxEvent> {
        map_image_pull_event(event, pod).and_then(|event| self.dedupe(event))
    }

    /// Like [`Self::image_pull_event`], with the event of a failed startup probe of a sidecar.
    fn probe_event(&mut self, event: &Event, pod: Option<&Pod>) -> Option<SandboxEvent> {
        map_probe_event(event, pod).and_then(|event| self.dedupe(event))
    }

    /// Starts the wait for a probe event, if `pod` has a killed sidecar. Later updates of the
    /// pod do not restart it.
    fn await_probe_event(&mut self, pod: &Pod) {
        if let Some(run_id) = run_id_from_metadata(&pod.metadata)
            && let Some(SidecarFailure::AwaitProbeEvent(reason)) = sidecar_failure(pod)
        {
            let deadline = Instant::now() + PROBE_EVENT_WAIT;
            self.awaiting_probe
                .entry(run_id)
                .or_insert((deadline, reason));
        }
    }

    fn next_probe_deadline(&self) -> Option<Instant> {
        self.awaiting_probe.values().map(|(at, _)| *at).min()
    }

    /// The terminations no probe event arrived for. A run reported `Gone` meanwhile is dropped.
    fn probe_wait_over(&mut self) -> Vec<SandboxEvent> {
        let now = Instant::now();
        let due: Vec<(RunId, String)> = self
            .awaiting_probe
            .iter()
            .filter(|(_, (at, _))| *at <= now)
            .map(|(run_id, (_, reason))| (*run_id, reason.clone()))
            .collect();
        due.into_iter()
            .filter_map(|(run_id, reason)| {
                self.awaiting_probe.remove(&run_id);
                self.dedupe(SandboxEvent::Gone { run_id, reason })
            })
            .collect()
    }

    fn pod_event(&mut self, event: watcher::Event<Pod>) -> Vec<SandboxEvent> {
        let events: Vec<SandboxEvent> = match event {
            watcher::Event::Init => {
                self.relisted_pods.clear();
                Vec::new()
            }
            watcher::Event::InitApply(pod) => {
                if let Some(run_id) = run_id_from_metadata(&pod.metadata) {
                    self.relisted_pods.insert(run_id);
                    self.pods.insert(run_id);
                }
                self.await_probe_event(&pod);
                map_pod_event(&pod).into_iter().collect()
            }
            watcher::Event::Apply(pod) => {
                if let Some(run_id) = run_id_from_metadata(&pod.metadata) {
                    self.pods.insert(run_id);
                }
                self.await_probe_event(&pod);
                map_pod_event(&pod).into_iter().collect()
            }
            watcher::Event::Delete(pod) => {
                if let Some(run_id) = run_id_from_metadata(&pod.metadata) {
                    self.pods.remove(&run_id);
                }
                map_pod_delete_event(&pod).into_iter().collect()
            }
            watcher::Event::InitDone => {
                let vanished: Vec<RunId> =
                    self.pods.difference(&self.relisted_pods).copied().collect();
                for run_id in &vanished {
                    self.pods.remove(run_id);
                }
                return self.gone_events(vanished, "pod no longer present");
            }
        };
        events
            .into_iter()
            .filter_map(|event| self.dedupe(event))
            .collect()
    }
}

/// An item of one of the two watch streams [`forward_events`] consumes (boxed: both are large).
enum Watched {
    Pod(Box<Result<watcher::Event<Pod>, watcher::Error>>),
    Event(Box<Result<Event, watcher::Error>>),
}

/// Consumes the pod watch stream and the stream of the pods' core v1 Events until both end, and
/// calls `emit` for every resulting event. Both go through one [`EventTracker`], so a run is
/// reported `Gone` once, whichever stream reports it first.
///
/// An Event is matched to its pod by name in `pod_store` (the pods of `namespace`), which the
/// pod reflector keeps current; Events of pods not in the store are ignored. Stream errors are
/// logged; the streams retry with backoff on their own.
async fn forward_events<P, E>(
    pods: P,
    pod_events: E,
    pod_store: &Store<Pod>,
    namespace: &str,
    emit: impl Fn(SandboxEvent),
) where
    P: Stream<Item = Result<watcher::Event<Pod>, watcher::Error>> + Unpin,
    E: Stream<Item = Result<Event, watcher::Error>> + Unpin,
{
    let mut tracker = EventTracker::default();
    let mut watched = futures::stream::select(
        pods.map(|item| Watched::Pod(Box::new(item))),
        pod_events.map(|item| Watched::Event(Box::new(item))),
    );
    loop {
        let deadline = tracker.next_probe_deadline();
        let item = tokio::select! {
            item = watched.next() => item,
            () = tokio::time::sleep_until(deadline.unwrap_or_else(Instant::now)),
                if deadline.is_some() =>
            {
                tracker.probe_wait_over().into_iter().for_each(&emit);
                continue;
            }
        };
        let Some(item) = item else { break };
        match item {
            Watched::Pod(item) => match *item {
                Ok(event) => tracker.pod_event(event).into_iter().for_each(&emit),
                Err(err) => warn!(error = %err, "pod reflector error"),
            },
            Watched::Event(item) => match *item {
                Ok(event) => {
                    let pod =
                        event.involved_object.name.as_deref().and_then(|name| {
                            pod_store.get(&ObjectRef::new(name).within(namespace))
                        });
                    tracker
                        .image_pull_event(&event, pod.as_deref())
                        .into_iter()
                        .chain(tracker.probe_event(&event, pod.as_deref()))
                        .for_each(&emit);
                }
                Err(err) => warn!(error = %err, "pod event watcher error"),
            },
        }
    }
}

#[cfg(test)]
mod tests;
