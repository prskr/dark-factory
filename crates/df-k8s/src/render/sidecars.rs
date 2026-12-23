//! The sidecars of a run in its pod: native sidecar init containers and their volumes (design D2,
//! D7, D8 and D10).

use df_core::seams::RunSandboxSpec;
use df_core::sidecar::{SidecarSpec, StartProbe, effective_resources};
use df_sandbox_contract::paths::SANDBOX_SHARED_DIR;
use k8s_openapi::ByteString;
use k8s_openapi::api::core::v1::{
    ConfigMap, ConfigMapVolumeSource, Container, ContainerPort, EmptyDirVolumeSource, EnvVar,
    HTTPGetAction, KeyToPath, Probe, TCPSocketAction, Volume, VolumeMount,
};
use k8s_openapi::apimachinery::pkg::api::resource::Quantity;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::{ObjectMeta, OwnerReference};
use k8s_openapi::apimachinery::pkg::util::intstr::IntOrString;

use super::{RenderError, pod_name, restricted_security_context, run_labels, to_requirements};
use crate::build_pod::{check_path, file_key};
use crate::config::ProvisioningConfig;

const SHARED_VOLUME: &str = "shared";
const PROBE_PERIOD_SECONDS: u32 = 2;

/// The `ConfigMap` with the repository files of the run's sidecars: one binary entry per file.
/// The pod owns it. `None` for a run without files.
pub fn render_files_config_map(
    spec: &RunSandboxSpec,
    config: &ProvisioningConfig,
    owner: OwnerReference,
) -> Result<Option<ConfigMap>, RenderError> {
    if spec.sidecar_files.is_empty() {
        return Ok(None);
    }
    for file in &spec.sidecar_files {
        // Empty: the entry names the file itself.
        if !file.path.is_empty() && check_path(&file.path).is_err() {
            return Err(RenderError::InvalidFilePath(file.path.clone()));
        }
    }
    let data = spec
        .sidecar_files
        .iter()
        .enumerate()
        .map(|(index, file)| (file_key(index), ByteString(file.bytes.clone())))
        .collect();
    Ok(Some(ConfigMap {
        metadata: ObjectMeta {
            name: Some(files_config_map_name(&pod_name(spec))),
            namespace: Some(config.sandbox.namespace.clone()),
            labels: Some(run_labels(spec, config)),
            owner_references: Some(vec![owner]),
            ..Default::default()
        },
        binary_data: Some(data),
        ..Default::default()
    }))
}

pub fn files_config_map_name(pod_name: &str) -> String {
    format!("{pod_name}-files")
}

/// The name of the only key path of an entry that names a file, mounted through `subPath`.
const SINGLE_FILE: &str = "file";

/// The mounts of the sidecar's file entries and their volumes. `index` is the sidecar's place in
/// the snapshot: it keeps the volume names short and unique.
fn file_mounts(
    sidecar: &SidecarSpec,
    index: usize,
    spec: &RunSandboxSpec,
) -> Vec<(VolumeMount, Volume)> {
    let entries = sidecar.files.iter().enumerate();
    entries
        .filter_map(|(number, entry)| {
            let mut single = false;
            let items: Vec<KeyToPath> = spec
                .sidecar_files
                .iter()
                .enumerate()
                .filter(|(_, file)| file.sidecar == sidecar.name && file.entry == number)
                .map(|(key, file)| {
                    single = file.path.is_empty();
                    KeyToPath {
                        key: file_key(key),
                        path: if single { SINGLE_FILE } else { &file.path }.to_string(),
                        mode: None,
                    }
                })
                .collect();
            // A `configMap` volume without items would hold every file of the run.
            if items.is_empty() {
                return None;
            }
            let name = format!("files-{index}-{number}");
            let volume = Volume {
                name: name.clone(),
                config_map: Some(ConfigMapVolumeSource {
                    name: files_config_map_name(&pod_name(spec)),
                    items: Some(items),
                    default_mode: Some(if entry.executable { 0o555 } else { 0o444 }),
                    ..Default::default()
                }),
                ..Default::default()
            };
            let mount = VolumeMount {
                sub_path: single.then(|| SINGLE_FILE.to_string()),
                read_only: Some(true),
                ..mount(&name, &entry.mount)
            };
            Some((mount, volume))
        })
        .collect()
}

/// The mount of the shared directory and its volume, when a sidecar of the run uses it.
pub(super) fn shared_directory(
    sidecars: &[SidecarSpec],
    config: &ProvisioningConfig,
) -> Option<(VolumeMount, Volume)> {
    sidecars.iter().any(|sidecar| sidecar.shared_dir).then(|| {
        (
            mount(SHARED_VOLUME, SANDBOX_SHARED_DIR),
            empty_dir(SHARED_VOLUME, Some(&config.sandbox.shared_dir_size_limit)),
        )
    })
}

/// The init containers of the run's sidecars, in the order of the snapshot, and the volumes only
/// they mount. `proxy_env` is the agent container's proxy settings.
pub(super) fn sidecar_containers(
    spec: &RunSandboxSpec,
    config: &ProvisioningConfig,
    proxy_env: &[EnvVar],
) -> (Vec<Container>, Vec<Volume>) {
    let mut volumes = Vec::new();
    let containers = spec
        .sidecars
        .iter()
        .enumerate()
        .map(|(index, sidecar)| {
            let mut container = sidecar_container(sidecar, config, proxy_env, &mut volumes);
            for (mount, volume) in file_mounts(sidecar, index, spec) {
                container.volume_mounts.get_or_insert_default().push(mount);
                volumes.push(volume);
            }
            container
        })
        .collect();
    (containers, volumes)
}

fn sidecar_container(
    sidecar: &SidecarSpec,
    config: &ProvisioningConfig,
    proxy_env: &[EnvVar],
    volumes: &mut Vec<Volume>,
) -> Container {
    let resources = effective_resources(
        &sidecar.resources,
        config.sandbox.sidecar_default_resources.as_ref(),
    );
    let mut mounts = Vec::new();
    if let Some(path) = &sidecar.scratch_path {
        let name = format!("scratch-{}", sidecar.name);
        let limit = resources.limits.get("ephemeral-storage");
        volumes.push(empty_dir(&name, limit.map(String::as_str)));
        mounts.push(mount(&name, path));
    }
    if sidecar.shared_dir {
        mounts.push(mount(SHARED_VOLUME, SANDBOX_SHARED_DIR));
    }
    let env: Vec<EnvVar> = sidecar
        .env
        .iter()
        .map(|var| EnvVar {
            name: var.name.clone(),
            value: Some(var.value.clone()),
            ..Default::default()
        })
        .chain(proxy_env.iter().cloned())
        .collect();
    let list = |values: &[String]| (!values.is_empty()).then(|| values.to_vec());
    let ports: Vec<ContainerPort> = sidecar
        .ports
        .iter()
        .map(|port| ContainerPort {
            container_port: i32::from(*port),
            protocol: Some("TCP".to_string()),
            ..Default::default()
        })
        .collect();
    Container {
        name: sidecar.name.clone(),
        image: Some(sidecar.image.clone()),
        command: list(&sidecar.command),
        args: list(&sidecar.args),
        ports: (!ports.is_empty()).then_some(ports),
        env: Some(env),
        resources: to_requirements(&resources),
        volume_mounts: (!mounts.is_empty()).then_some(mounts),
        restart_policy: Some("Always".to_string()),
        startup_probe: startup_probe(sidecar),
        security_context: Some(restricted_security_context()),
        ..Default::default()
    }
}

/// The start probe of the definition, by default TCP on the MCP port, else on the first port,
/// else none.
fn startup_probe(sidecar: &SidecarSpec) -> Option<Probe> {
    let default_probe = || {
        let port = sidecar.mcp.as_ref().map(|mcp| mcp.port);
        port.or_else(|| sidecar.ports.first().copied())
            .map(|port| StartProbe::Tcp { port })
    };
    let int_port = |port: u16| IntOrString::Int(i32::from(port));
    let mut probe = Probe {
        period_seconds: Some(PROBE_PERIOD_SECONDS.cast_signed()),
        failure_threshold: Some(
            sidecar
                .start_timeout_seconds
                .div_ceil(PROBE_PERIOD_SECONDS)
                .cast_signed(),
        ),
        ..Default::default()
    };
    match sidecar.start_probe.clone().or_else(default_probe)? {
        StartProbe::Tcp { port } => {
            probe.tcp_socket = Some(TCPSocketAction {
                port: int_port(port),
                ..Default::default()
            });
        }
        StartProbe::Http { port, path } => {
            probe.http_get = Some(HTTPGetAction {
                port: int_port(port),
                path: Some(path),
                ..Default::default()
            });
        }
        StartProbe::None => return None,
    }
    Some(probe)
}

fn mount(volume: &str, path: &str) -> VolumeMount {
    VolumeMount {
        name: volume.to_string(),
        mount_path: path.to_string(),
        ..Default::default()
    }
}

fn empty_dir(name: &str, size_limit: Option<&str>) -> Volume {
    Volume {
        name: name.to_string(),
        empty_dir: Some(EmptyDirVolumeSource {
            size_limit: size_limit.map(|limit| Quantity(limit.to_string())),
            ..Default::default()
        }),
        ..Default::default()
    }
}
