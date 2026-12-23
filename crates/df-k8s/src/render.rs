//! Pure functions rendering Kubernetes PVCs, run Pods, and `NetworkPolicies`.

use std::collections::BTreeMap;
use std::net::IpAddr;

use df_core::config::{SandboxResources, SandboxToleration};
use df_core::seams::{DataVolume, RunSandboxSpec};
use df_core::{RunId, TaskKey, TaskVolumeSpec};
use k8s_openapi::api::core::v1::{
    CSIVolumeSource, Capabilities, Container, EmptyDirVolumeSource, EnvVar, HostAlias,
    ImageVolumeSource, LocalObjectReference, PersistentVolumeClaim, PersistentVolumeClaimSpec,
    PersistentVolumeClaimVolumeSource, Pod, PodSecurityContext, PodSpec, ResourceRequirements,
    SeccompProfile, SecurityContext, Toleration, Volume, VolumeMount, VolumeResourceRequirements,
};
use k8s_openapi::api::networking::v1::{
    IPBlock, NetworkPolicy, NetworkPolicyEgressRule, NetworkPolicyPeer, NetworkPolicyPort,
    NetworkPolicySpec,
};
use k8s_openapi::apimachinery::pkg::api::resource::Quantity;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::{LabelSelector, ObjectMeta, OwnerReference};
use k8s_openapi::apimachinery::pkg::util::intstr::IntOrString;
use thiserror::Error;

use crate::config::ProvisioningConfig;

mod sidecars;

/// Errors encountered while rendering resources.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RenderError {
    #[error("headless service `{namespace}/{service}` is not allowed without allowDns")]
    HeadlessServiceNotAllowed { namespace: String, service: String },
    #[error("no image is configured for harness `{harness}`")]
    NoHarnessImage { harness: String },
    #[error("sidecar file path `{0}` leaves its mount")]
    InvalidFilePath(String),
}

pub use sidecars::{files_config_map_name, render_files_config_map};

/// A resolved cluster service target for network wiring and policies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedClusterTarget {
    pub namespace: String,
    pub service: String,
    pub cluster_ip: Option<IpAddr>,
    pub is_headless: bool,
    pub allow_dns: bool,
    pub pod_selector: Option<BTreeMap<String, String>>,
    pub target_ports: Vec<u16>,
    pub endpoint_ips: Vec<IpAddr>,
}

/// Renders the persistent task workspace PVC (`ReadWriteOnce`).
pub fn render_pvc(task: &TaskVolumeSpec, config: &ProvisioningConfig) -> PersistentVolumeClaim {
    let name = task.task_key.volume_name();
    let size = task
        .storage_size
        .as_deref()
        .unwrap_or(&config.sandbox.pvc_size);

    let mut labels = BTreeMap::new();
    labels.insert(
        "app.kubernetes.io/managed-by".to_string(),
        "dark-factory".to_string(),
    );
    labels.insert(
        "dark-factory.io/instance".to_string(),
        config.instance_name.clone(),
    );
    labels.insert(
        "dark-factory.io/task-key".to_string(),
        task.task_key.to_string(),
    );

    let mut requests = BTreeMap::new();
    requests.insert("storage".to_string(), Quantity(size.to_string()));

    PersistentVolumeClaim {
        metadata: ObjectMeta {
            name: Some(name),
            namespace: Some(config.sandbox.namespace.clone()),
            labels: Some(labels),
            ..Default::default()
        },
        spec: Some(PersistentVolumeClaimSpec {
            access_modes: Some(vec!["ReadWriteOnce".to_string()]),
            storage_class_name: config.sandbox.storage_class.clone(),
            resources: Some(VolumeResourceRequirements {
                requests: Some(requests),
                ..Default::default()
            }),
            ..Default::default()
        }),
        ..Default::default()
    }
}

/// The name of the run's pod.
fn pod_name(spec: &RunSandboxSpec) -> String {
    format!(
        "run-{}-{}",
        spec.task_key.to_string().to_lowercase(),
        spec.run_number
    )
}

/// Renders the plain `Pod` of a run (`restartPolicy: Never`, no owner).
pub fn render_pod(
    spec: &RunSandboxSpec,
    cluster_targets: &[ResolvedClusterTarget],
    config: &ProvisioningConfig,
) -> Result<Pod, RenderError> {
    for target in cluster_targets {
        if target.is_headless && !target.allow_dns {
            return Err(RenderError::HeadlessServiceNotAllowed {
                namespace: target.namespace.clone(),
                service: target.service.clone(),
            });
        }
    }

    let name = pod_name(spec);
    let labels = run_labels(spec, config);
    let (host_aliases, no_proxy_entries) = cluster_target_networking(cluster_targets, config);
    let (mut volume_mounts, mut volumes) = agent_volumes(spec, config)?;
    if let Some((mount, volume)) = sidecars::shared_directory(&spec.sidecars, config) {
        volume_mounts.push(mount);
        volumes.push(volume);
    }
    let proxy_env = proxy_env(config, &no_proxy_entries.join(","));
    let (sidecar_containers, sidecar_volumes) =
        sidecars::sidecar_containers(spec, config, &proxy_env);
    volumes.extend(sidecar_volumes);

    let pod_spec = PodSpec {
        restart_policy: Some("Never".to_string()),
        runtime_class_name: config.sandbox.runtime_class_name.clone(),
        automount_service_account_token: Some(false),
        service_account_name: Some(config.sandbox.service_account_name.clone()),
        security_context: Some(PodSecurityContext {
            run_as_non_root: Some(true),
            run_as_user: Some(1000),
            run_as_group: Some(1000),
            fs_group: Some(1000),
            seccomp_profile: Some(SeccompProfile {
                type_: "RuntimeDefault".to_string(),
                ..Default::default()
            }),
            ..Default::default()
        }),
        host_aliases: Some(host_aliases),
        init_containers: (!sidecar_containers.is_empty()).then_some(sidecar_containers),
        containers: vec![agent_container(
            spec,
            agent_env(config, proxy_env),
            volume_mounts,
            to_requirements(&config.sandbox.resources),
        )],
        volumes: Some(volumes),
        image_pull_secrets: image_pull_secrets(config),
        node_selector: non_empty(config.sandbox.node_selector.clone()),
        tolerations: tolerations(&config.sandbox.tolerations),
        affinity: config.affinity.clone(),
        ..Default::default()
    };

    Ok(Pod {
        metadata: ObjectMeta {
            name: Some(name),
            namespace: Some(config.sandbox.namespace.clone()),
            labels: Some(labels),
            ..Default::default()
        },
        spec: Some(pod_spec),
        status: None,
    })
}

/// Labels of the run's pod: the user labels plus the reserved system labels.
fn run_labels(spec: &RunSandboxSpec, config: &ProvisioningConfig) -> BTreeMap<String, String> {
    let mut labels = BTreeMap::new();
    // User labels are merged first so reserved system labels cannot be overridden
    for (k, v) in &spec.labels {
        labels.insert(k.clone(), v.clone());
    }
    labels.insert(
        "app.kubernetes.io/managed-by".to_string(),
        "dark-factory".to_string(),
    );
    labels.insert(
        "dark-factory.io/instance".to_string(),
        config.instance_name.clone(),
    );
    labels.insert(
        "dark-factory.io/run-id".to_string(),
        spec.run_id.to_string(),
    );
    labels.insert(
        "dark-factory.io/task-key".to_string(),
        spec.task_key.to_string(),
    );
    labels.insert(
        "dark-factory.io/project".to_string(),
        spec.project_key.as_str().to_string(),
    );
    labels.insert(
        "dark-factory.io/persona".to_string(),
        spec.persona_id.to_string(),
    );
    labels
}

/// Host aliases for the gateway Git proxy and the cluster targets, and the `NO_PROXY` entries
/// (control plane, Git proxy and targets).
fn cluster_target_networking(
    cluster_targets: &[ResolvedClusterTarget],
    config: &ProvisioningConfig,
) -> (Vec<HostAlias>, Vec<String>) {
    let mut host_aliases = vec![HostAlias {
        ip: config.gateway_ip.to_string(),
        hostnames: Some(vec![config.gateway_git_host.clone()]),
    }];
    let mut no_proxy_entries = vec![
        config.control_plane_ip.to_string(),
        config.gateway_git_host.clone(),
    ];
    // The sidecars of the run listen on the pod's loopback.
    no_proxy_entries.extend(["localhost", "127.0.0.1", "::1"].map(String::from));

    for target in cluster_targets {
        let fqdn = format!(
            "{}.{}.svc.{}",
            target.service, target.namespace, config.sandbox.cluster_domain
        );
        let short_svc = format!("{}.{}.svc", target.service, target.namespace);
        // Every target is reached directly, also a headless one (no ClusterIP to alias).
        no_proxy_entries.push(fqdn.clone());
        no_proxy_entries.push(short_svc.clone());

        if let Some(ip) = target.cluster_ip {
            no_proxy_entries.push(ip.to_string());
            host_aliases.push(HostAlias {
                ip: ip.to_string(),
                hostnames: Some(vec![fqdn, short_svc]),
            });
        }
    }
    (host_aliases, no_proxy_entries)
}

fn env_var(name: &str, value: String) -> EnvVar {
    EnvVar {
        name: name.to_string(),
        value: Some(value),
        ..Default::default()
    }
}

/// The proxy settings of the agent container and of every sidecar.
fn proxy_env(config: &ProvisioningConfig, no_proxy: &str) -> Vec<EnvVar> {
    let proxy_url = format!("http://{}:{}", config.gateway_ip, config.gateway_proxy_port);
    vec![
        env_var("HTTP_PROXY", proxy_url.clone()),
        env_var("HTTPS_PROXY", proxy_url.clone()),
        env_var("http_proxy", proxy_url.clone()),
        env_var("https_proxy", proxy_url),
        env_var("NO_PROXY", no_proxy.to_string()),
        env_var("no_proxy", no_proxy.to_string()),
    ]
}

/// Environment of the agent container: proxy settings, control plane address and logging.
fn agent_env(config: &ProvisioningConfig, proxy_env: Vec<EnvVar>) -> Vec<EnvVar> {
    let var = env_var;
    let mut env = proxy_env;
    env.extend([
        // Names and meaning: crates/factory-agent/docs/configuration.md.
        var(
            "DF_CONTROL_PLANE_ADDR",
            format!("{}:{}", config.control_plane_ip, config.control_plane_port),
        ),
        var(
            "DF_CONTROL_PLANE_SERVER_NAME",
            config.control_plane_tls_server_name.clone(),
        ),
        var("DF_LOG_FORMAT", config.log_format.as_str().to_string()),
        var("RUST_LOG", config.sandbox.log_level.clone()),
        var("DF_LANDLOCK", config.sandbox.landlock.as_str().to_string()),
        var(
            "DF_GIT_NETWORK_TIMEOUT_SECONDS",
            config.sandbox.git_network_timeout_seconds.to_string(),
        ),
    ]);
    env
}

/// Volume mounts of the agent container and the volumes of the pod.
fn agent_volumes(
    spec: &RunSandboxSpec,
    config: &ProvisioningConfig,
) -> Result<(Vec<VolumeMount>, Vec<Volume>), RenderError> {
    let mount = |name: &str, path: &str, read_only: Option<bool>| VolumeMount {
        name: name.to_string(),
        mount_path: path.to_string(),
        read_only,
        ..Default::default()
    };
    let mut volume_mounts = vec![
        mount("factory-runtime", "/opt/factory", Some(true)),
        mount(
            "tls",
            df_sandbox_contract::paths::SANDBOX_TLS_DIR,
            Some(true),
        ),
        mount("task-data", "/data", None),
        mount("tmpfs", "/run/factory", None),
    ];

    let mut volumes = vec![image_volume(
        "factory-runtime".to_string(),
        &config.sandbox.runtime_image,
    )];

    // Below /opt/harness/<harness> so the mount does not hide other content of /opt/harness.
    if let Some(harness) = &spec.harness {
        let image =
            config
                .harness_images
                .get(harness)
                .ok_or_else(|| RenderError::NoHarnessImage {
                    harness: harness.clone(),
                })?;
        let name = format!("harness-{harness}");
        volume_mounts.push(mount(&name, &format!("/opt/harness/{harness}"), Some(true)));
        volumes.push(image_volume(name, image));
    }

    volumes.push(tls_volume(config));
    volumes.push(data_volume(&spec.data_volume));
    volumes.push(Volume {
        name: "tmpfs".to_string(),
        empty_dir: Some(EmptyDirVolumeSource {
            medium: Some("Memory".to_string()),
            ..Default::default()
        }),
        ..Default::default()
    });
    Ok((volume_mounts, volumes))
}

/// The volume `task-data` that is mounted at `/data`.
fn data_volume(data_volume: &DataVolume) -> Volume {
    let mut volume = Volume {
        name: "task-data".to_string(),
        ..Default::default()
    };
    match data_volume {
        DataVolume::Pvc { claim_name } => {
            volume.persistent_volume_claim = Some(PersistentVolumeClaimVolumeSource {
                claim_name: claim_name.clone(),
                ..Default::default()
            });
        }
        DataVolume::EmptyDir { size_limit } => {
            volume.empty_dir = Some(EmptyDirVolumeSource {
                size_limit: Some(Quantity(size_limit.clone())),
                ..Default::default()
            });
        }
    }
    volume
}

/// A volume that mounts an OCI image.
fn image_volume(name: String, reference: &str) -> Volume {
    Volume {
        name,
        image: Some(ImageVolumeSource {
            reference: Some(reference.to_string()),
            pull_policy: Some("IfNotPresent".to_string()),
        }),
        ..Default::default()
    }
}

/// The CSI volume that issues the pod certificate through cert-manager.
fn tls_volume(config: &ProvisioningConfig) -> Volume {
    let sandbox = &config.sandbox;
    let csi_attrs = BTreeMap::from([
        (
            "csi.cert-manager.io/issuer-name".to_string(),
            sandbox.issuer_name.clone(),
        ),
        (
            "csi.cert-manager.io/issuer-kind".to_string(),
            sandbox.issuer_kind.clone(),
        ),
        (
            "csi.cert-manager.io/issuer-group".to_string(),
            sandbox.issuer_group.clone(),
        ),
        (
            "csi.cert-manager.io/uri-sans".to_string(),
            "spiffe://dark-factory/ns/${POD_NAMESPACE}/pod/${POD_NAME}/${POD_UID}".to_string(),
        ),
        (
            "csi.cert-manager.io/duration".to_string(),
            sandbox.certificate_duration.clone(),
        ),
        (
            "csi.cert-manager.io/renew-before".to_string(),
            sandbox.certificate_renew_before.clone(),
        ),
    ]);
    Volume {
        name: "tls".to_string(),
        csi: Some(CSIVolumeSource {
            driver: "csi.cert-manager.io".to_string(),
            read_only: Some(true),
            volume_attributes: Some(csi_attrs),
            ..Default::default()
        }),
        ..Default::default()
    }
}

/// The pod-level image pull secrets of the instance configuration. `None` for an empty list so
/// Pods without configured secrets stay unchanged.
fn image_pull_secrets(config: &ProvisioningConfig) -> Option<Vec<LocalObjectReference>> {
    let secrets = &config.sandbox.image_pull_secrets;
    (!secrets.is_empty()).then(|| {
        secrets
            .iter()
            .map(|name| LocalObjectReference { name: name.clone() })
            .collect()
    })
}

/// `None` for an empty map so Pods without configured entries stay unchanged.
pub(crate) fn non_empty(map: BTreeMap<String, String>) -> Option<BTreeMap<String, String>> {
    (!map.is_empty()).then_some(map)
}

/// Configured tolerations as Kubernetes tolerations; `None` for an empty list.
pub(crate) fn tolerations(configured: &[SandboxToleration]) -> Option<Vec<Toleration>> {
    (!configured.is_empty()).then(|| {
        configured
            .iter()
            .map(|t| Toleration {
                key: t.key.clone().filter(|key| !key.is_empty()),
                operator: Some(t.operator.as_str().to_string()),
                value: t.value.clone(),
                effect: t.effect.map(|effect| effect.as_str().to_string()),
                toleration_seconds: t.toleration_seconds,
            })
            .collect()
    })
}

/// Configured resources as a container's requirements; `None` when there are none.
fn to_requirements(resources: &SandboxResources) -> Option<ResourceRequirements> {
    let to_quantities = |entries: &BTreeMap<String, String>| {
        (!entries.is_empty()).then(|| {
            entries
                .iter()
                .map(|(name, quantity)| (name.clone(), Quantity(quantity.clone())))
                .collect::<BTreeMap<_, _>>()
        })
    };
    let requests = to_quantities(&resources.requests);
    let limits = to_quantities(&resources.limits);
    (requests.is_some() || limits.is_some()).then_some(ResourceRequirements {
        requests,
        limits,
        ..Default::default()
    })
}

/// The agent container: unprivileged, all capabilities dropped.
fn agent_container(
    spec: &RunSandboxSpec,
    env: Vec<EnvVar>,
    volume_mounts: Vec<VolumeMount>,
    resources: Option<ResourceRequirements>,
) -> Container {
    Container {
        name: "agent".to_string(),
        image: Some(spec.image.clone()),
        command: Some(vec![
            "/opt/factory/factory-agent".to_string(),
            "run".to_string(),
        ]),
        env: Some(env),
        volume_mounts: Some(volume_mounts),
        resources,
        security_context: Some(restricted_security_context()),
        ..Default::default()
    }
}

/// The security context of every container of the pod: unprivileged, all capabilities dropped.
fn restricted_security_context() -> SecurityContext {
    SecurityContext {
        allow_privilege_escalation: Some(false),
        capabilities: Some(Capabilities {
            drop: Some(vec!["ALL".to_string()]),
            ..Default::default()
        }),
        ..Default::default()
    }
}

/// Renders the per-run `NetworkPolicy` owned by the Pod `pod_name` with UID `pod_uid`.
pub fn render_network_policy(
    run_id: RunId,
    task_key: &TaskKey,
    pod_name: &str,
    pod_uid: &str,
    cluster_targets: &[ResolvedClusterTarget],
    config: &ProvisioningConfig,
) -> NetworkPolicy {
    let mut labels = BTreeMap::new();
    labels.insert(
        "app.kubernetes.io/managed-by".to_string(),
        "dark-factory".to_string(),
    );
    labels.insert(
        "dark-factory.io/instance".to_string(),
        config.instance_name.clone(),
    );
    labels.insert("dark-factory.io/run-id".to_string(), run_id.to_string());
    labels.insert("dark-factory.io/task-key".to_string(), task_key.to_string());

    let mut pod_match_labels = BTreeMap::new();
    pod_match_labels.insert("dark-factory.io/run-id".to_string(), run_id.to_string());

    NetworkPolicy {
        metadata: ObjectMeta {
            name: Some(pod_name.to_string()),
            namespace: Some(config.sandbox.namespace.clone()),
            labels: Some(labels),
            // No blockOwnerDeletion: it needs `pods/finalizers` update where
            // OwnerReferencesPermissionEnforcement is enabled.
            owner_references: Some(vec![OwnerReference {
                api_version: "v1".to_string(),
                kind: "Pod".to_string(),
                name: pod_name.to_string(),
                uid: pod_uid.to_string(),
                controller: Some(true),
                block_owner_deletion: None,
            }]),
            ..Default::default()
        },
        spec: Some(NetworkPolicySpec {
            pod_selector: Some(LabelSelector {
                match_labels: Some(pod_match_labels),
                ..Default::default()
            }),
            policy_types: Some(vec!["Ingress".to_string(), "Egress".to_string()]),
            ingress: None,
            egress: Some(egress_rules(cluster_targets, config)),
        }),
    }
}

/// The egress rules: control plane, gateway, the cluster targets and, if a target allows DNS,
/// the cluster DNS. Ingress is denied by having no rule.
fn egress_rules(
    cluster_targets: &[ResolvedClusterTarget],
    config: &ProvisioningConfig,
) -> Vec<NetworkPolicyEgressRule> {
    let instance_namespace = &config.sandbox.instance_namespace;
    let mut rules = vec![
        component_rule(
            instance_namespace,
            "app.kubernetes.io/component",
            "control-plane",
            vec![tcp_port(config.control_plane_port)],
        ),
        component_rule(
            instance_namespace,
            "app.kubernetes.io/component",
            "gateway",
            vec![
                tcp_port(config.gateway_proxy_port),
                tcp_port(config.gateway_git_port),
            ],
        ),
    ];
    rules.extend(cluster_targets.iter().filter_map(cluster_target_rule));

    if cluster_targets.iter().any(|target| target.allow_dns) {
        rules.push(component_rule(
            "kube-system",
            "k8s-app",
            "kube-dns",
            vec![
                NetworkPolicyPort {
                    protocol: Some("UDP".to_string()),
                    port: Some(IntOrString::Int(53)),
                    ..Default::default()
                },
                NetworkPolicyPort {
                    protocol: Some("TCP".to_string()),
                    port: Some(IntOrString::Int(53)),
                    ..Default::default()
                },
            ],
        ));
    }
    rules
}

fn tcp_port(port: u16) -> NetworkPolicyPort {
    NetworkPolicyPort {
        protocol: Some("TCP".to_string()),
        port: Some(IntOrString::Int(i32::from(port))),
        ..Default::default()
    }
}

/// A rule that allows `ports` to the pods labeled `label=value` in `namespace`.
fn component_rule(
    namespace: &str,
    label: &str,
    value: &str,
    ports: Vec<NetworkPolicyPort>,
) -> NetworkPolicyEgressRule {
    namespaced_pods_rule(
        namespace,
        BTreeMap::from([(label.to_string(), value.to_string())]),
        ports,
    )
}

fn namespaced_pods_rule(
    namespace: &str,
    pod_labels: BTreeMap<String, String>,
    ports: Vec<NetworkPolicyPort>,
) -> NetworkPolicyEgressRule {
    NetworkPolicyEgressRule {
        to: Some(vec![NetworkPolicyPeer {
            namespace_selector: Some(LabelSelector {
                match_labels: Some(BTreeMap::from([(
                    "kubernetes.io/metadata.name".to_string(),
                    namespace.to_string(),
                )])),
                ..Default::default()
            }),
            pod_selector: Some(LabelSelector {
                match_labels: Some(pod_labels),
                ..Default::default()
            }),
            ..Default::default()
        }]),
        ports: Some(ports),
    }
}

/// The rule for one cluster target: its pods if the Service has a selector, else its endpoint IPs.
/// `None` if the target allows nothing (no ports, or neither selector nor endpoints).
fn cluster_target_rule(target: &ResolvedClusterTarget) -> Option<NetworkPolicyEgressRule> {
    if target.target_ports.is_empty() {
        // A rule without ports would allow every port; the resolver never returns such a
        // target, so fail closed if one gets here anyway.
        return None;
    }
    let ports: Vec<NetworkPolicyPort> = target.target_ports.iter().map(|&p| tcp_port(p)).collect();

    if let Some(selector) = &target.pod_selector {
        return Some(namespaced_pods_rule(
            &target.namespace,
            selector.clone(),
            ports,
        ));
    }
    if target.endpoint_ips.is_empty() {
        return None;
    }
    // Service without selector -> ipBlocks /32 for IPv4, /128 for IPv6
    let peers: Vec<NetworkPolicyPeer> = target
        .endpoint_ips
        .iter()
        .map(|ip| {
            let cidr = match ip {
                IpAddr::V4(_) => format!("{ip}/32"),
                IpAddr::V6(_) => format!("{ip}/128"),
            };
            NetworkPolicyPeer {
                ip_block: Some(IPBlock { cidr, except: None }),
                ..Default::default()
            }
        })
        .collect();
    Some(NetworkPolicyEgressRule {
        to: Some(peers),
        ports: Some(ports),
    })
}

#[cfg(test)]
mod tests;
