//! Pure functions rendering the pod and the context `ConfigMap` of an image build (design D3).
//!
//! The builder is an init container without credentials; the pusher starts after it succeeded and
//! alone mounts the push Secret. Arguments use Kubernetes' `$(VAR)` expansion of the `DF_*`
//! environment, so builder and pusher are configuration.

use std::collections::BTreeMap;

use df_core::config::ImageBuildConfig;
use df_core::{BuildContainer, BuildPodSpec, ImageBuildId};
use k8s_openapi::ByteString;
use k8s_openapi::api::core::v1::{
    ConfigMap, ConfigMapVolumeSource, Container, EmptyDirVolumeSource, EnvVar, KeyToPath, Pod,
    PodSecurityContext, PodSpec, ResourceRequirements, SeccompProfile, SecretVolumeSource, Volume,
    VolumeMount,
};
use k8s_openapi::apimachinery::pkg::api::resource::Quantity;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::{ObjectMeta, OwnerReference};
use thiserror::Error;

use crate::render::{non_empty, tolerations};

/// Label with the id of the build, on the pod and its `ConfigMap`.
pub const BUILD_ID_LABEL: &str = "dark-factory.io/image-build-id";

/// Where the context `ConfigMap` is mounted, read-only, in the builder. Kaniko runs `RUN` steps in
/// its own filesystem and keeps `/kaniko` out of the image; a mount elsewhere (`/workspace`) breaks
/// every step that writes there.
const CONTEXT_DIR: &str = "/kaniko/buildcontext";
/// Where the builder writes the image tarball and the pusher reads it.
const OUTPUT_DIR: &str = "/kaniko/output";
const OUTPUT_FILE: &str = "/kaniko/output/image.tar";
/// Where the pusher finds the registry credentials (`DOCKER_CONFIG`).
const DOCKER_CONFIG_DIR: &str = "/docker";
const PUSH_SECRET_VOLUME: &str = "push-secret";
const PUSH_SECRET_KEY: &str = ".dockerconfigjson";

/// A build cannot be rendered.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum BuildRenderError {
    #[error("the context path `{0}` is not a relative path below the context directory")]
    InvalidPath(String),
}

/// The name of the pod and the `ConfigMap` of a build: `build-<project key>-<number>`.
pub fn build_name(project_key: &str, number: i64) -> String {
    format!("build-{}-{number}", project_key.to_lowercase())
}

fn labels(spec: &BuildPodSpec, instance: &str) -> BTreeMap<String, String> {
    BTreeMap::from([
        (
            "app.kubernetes.io/managed-by".to_owned(),
            "dark-factory".to_owned(),
        ),
        ("dark-factory.io/instance".to_owned(), instance.to_owned()),
        (BUILD_ID_LABEL.to_owned(), spec.build_id.to_string()),
        (
            "dark-factory.io/project".to_owned(),
            spec.project_key.clone(),
        ),
    ])
}

/// The key of file `index` in the `ConfigMap`: paths contain `/`, which keys cannot.
pub(crate) fn file_key(index: usize) -> String {
    format!("f{index}")
}

pub(crate) fn check_path(path: &str) -> Result<(), BuildRenderError> {
    let bad = path.is_empty()
        || path.starts_with('/')
        || path
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..");
    if bad {
        return Err(BuildRenderError::InvalidPath(path.to_owned()));
    }
    Ok(())
}

/// The `ConfigMap` with the build context: one binary entry per file. The pod owns it, so it goes
/// with the pod.
pub fn render_context(
    spec: &BuildPodSpec,
    instance: &str,
    namespace: &str,
    owner: OwnerReference,
) -> Result<ConfigMap, BuildRenderError> {
    for file in &spec.files {
        check_path(&file.path)?;
    }
    Ok(ConfigMap {
        metadata: ObjectMeta {
            name: Some(build_name(&spec.project_key, spec.number)),
            namespace: Some(namespace.to_owned()),
            labels: Some(labels(spec, instance)),
            owner_references: Some(vec![owner]),
            ..Default::default()
        },
        binary_data: Some(
            spec.files
                .iter()
                .enumerate()
                .map(|(index, file)| (file_key(index), ByteString(file.bytes.clone())))
                .collect(),
        ),
        ..Default::default()
    })
}

fn env(name: &str, value: &str) -> EnvVar {
    EnvVar {
        name: name.to_owned(),
        value: Some(value.to_owned()),
        ..Default::default()
    }
}

fn resources(config: &ImageBuildConfig) -> Option<ResourceRequirements> {
    let quantities = |entries: &BTreeMap<String, String>| {
        (!entries.is_empty()).then(|| {
            entries
                .iter()
                .map(|(name, quantity)| (name.clone(), Quantity(quantity.clone())))
                .collect::<BTreeMap<_, _>>()
        })
    };
    let requests = quantities(&config.resources.requests);
    let limits = quantities(&config.resources.limits);
    (requests.is_some() || limits.is_some()).then_some(ResourceRequirements {
        requests,
        limits,
        ..Default::default()
    })
}

/// The volumes of the pod: the context (the `ConfigMap` `name`), the shared output and the push
/// Secret, which is required: without it the kubelet starts no container and reports `FailedMount`.
fn pod_volumes(spec: &BuildPodSpec, config: &ImageBuildConfig, name: &str) -> Vec<Volume> {
    let files: Vec<KeyToPath> = spec
        .files
        .iter()
        .enumerate()
        .map(|(index, file)| KeyToPath {
            key: file_key(index),
            path: file.path.clone(),
            ..Default::default()
        })
        .collect();
    vec![
        Volume {
            name: "context".to_owned(),
            config_map: Some(ConfigMapVolumeSource {
                name: name.to_owned(),
                default_mode: Some(0o644),
                items: Some(files),
                ..Default::default()
            }),
            ..Default::default()
        },
        Volume {
            name: "output".to_owned(),
            empty_dir: Some(EmptyDirVolumeSource::default()),
            ..Default::default()
        },
        Volume {
            name: PUSH_SECRET_VOLUME.to_owned(),
            secret: Some(SecretVolumeSource {
                secret_name: Some(config.push_secret.clone()),
                optional: Some(false),
                items: Some(vec![KeyToPath {
                    key: PUSH_SECRET_KEY.to_owned(),
                    path: "config.json".to_owned(),
                    ..Default::default()
                }]),
                ..Default::default()
            }),
            ..Default::default()
        },
    ]
}

/// The pod of a build.
pub fn render_pod(
    spec: &BuildPodSpec,
    config: &ImageBuildConfig,
    instance: &str,
) -> Result<Pod, BuildRenderError> {
    for file in &spec.files {
        check_path(&file.path)?;
    }
    let name = build_name(&spec.project_key, spec.number);
    let builder_env = vec![
        env("DF_CONTEXT_DIR", CONTEXT_DIR),
        env("DF_CONTAINERFILE", &format!("{CONTEXT_DIR}/Containerfile")),
        env("DF_OUTPUT", OUTPUT_FILE),
        env("DF_IMAGE_REF", &spec.image_ref),
    ];
    let pusher_env = vec![
        env("DF_OUTPUT", OUTPUT_FILE),
        env("DF_IMAGE_REF", &spec.image_ref),
        env("DOCKER_CONFIG", DOCKER_CONFIG_DIR),
    ];
    let mount = |volume: &str, path: &str, read_only: bool| VolumeMount {
        name: volume.to_owned(),
        mount_path: path.to_owned(),
        read_only: read_only.then_some(true),
        ..Default::default()
    };
    let builder = Container {
        name: BuildContainer::Builder.as_str().to_owned(),
        image: Some(config.builder.image.clone()),
        args: Some(config.builder_args()),
        env: Some(builder_env),
        volume_mounts: Some(vec![
            mount("context", CONTEXT_DIR, true),
            mount("output", OUTPUT_DIR, false),
        ]),
        resources: resources(config),
        ..Default::default()
    };
    let pusher = Container {
        name: BuildContainer::Pusher.as_str().to_owned(),
        image: Some(config.pusher.image.clone()),
        args: Some(config.pusher_args()),
        env: Some(pusher_env),
        volume_mounts: Some(vec![
            mount("output", OUTPUT_DIR, true),
            mount(PUSH_SECRET_VOLUME, DOCKER_CONFIG_DIR, true),
        ]),
        resources: resources(config),
        ..Default::default()
    };
    let volumes = pod_volumes(spec, config, &name);
    Ok(Pod {
        metadata: ObjectMeta {
            name: Some(name),
            namespace: Some(config.namespace.clone()),
            labels: Some(labels(spec, instance)),
            ..Default::default()
        },
        spec: Some(PodSpec {
            restart_policy: Some("Never".to_owned()),
            active_deadline_seconds: i64::try_from(config.deadline_seconds).ok(),
            automount_service_account_token: Some(false),
            security_context: Some(PodSecurityContext {
                seccomp_profile: Some(SeccompProfile {
                    type_: "RuntimeDefault".to_owned(),
                    ..Default::default()
                }),
                ..Default::default()
            }),
            node_selector: non_empty(config.node_selector.clone()),
            tolerations: tolerations(&config.tolerations),
            init_containers: Some(vec![builder]),
            containers: vec![pusher],
            volumes: Some(volumes),
            ..Default::default()
        }),
        status: None,
    })
}

/// The id of the build a pod or `ConfigMap` belongs to, from its label.
pub fn build_id_of(meta: &ObjectMeta) -> Option<ImageBuildId> {
    meta.labels
        .as_ref()
        .and_then(|labels| labels.get(BUILD_ID_LABEL))
        .and_then(|id| id.parse().ok())
}

#[cfg(test)]
mod tests;
