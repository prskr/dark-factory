//! Render tests of the build pod and its `ConfigMap` (design D3).

use df_core::BuildFile;
use df_core::config::BuildContainerConfig;

use super::*;

fn config() -> ImageBuildConfig {
    ImageBuildConfig {
        namespace: "df-builds".into(),
        registry_prefix: "registry.example.org/df".into(),
        push_secret: "df-push".into(),
        builder: BuildContainerConfig {
            image: "builder:1".into(),
            ..Default::default()
        },
        pusher: BuildContainerConfig {
            image: "pusher:1".into(),
            ..Default::default()
        },
        deadline_seconds: 900,
        ..ImageBuildConfig::default()
    }
}

fn spec(paths: &[&str]) -> BuildPodSpec {
    BuildPodSpec {
        build_id: ImageBuildId::new(),
        project_key: "DF".into(),
        number: 4,
        image_ref: "registry.example.org/df/df:ab12-4".into(),
        files: paths
            .iter()
            .map(|path| BuildFile {
                path: (*path).into(),
                bytes: path.as_bytes().to_vec(),
            })
            .collect(),
    }
}

fn pod(paths: &[&str]) -> Pod {
    render_pod(&spec(paths), &config(), "homelab").unwrap()
}

fn builder_of(pod: &Pod) -> &Container {
    &pod.spec.as_ref().unwrap().init_containers.as_ref().unwrap()[0]
}

fn pusher_of(pod: &Pod) -> &Container {
    &pod.spec.as_ref().unwrap().containers[0]
}

fn mounted_volumes(container: &Container) -> Vec<&str> {
    container
        .volume_mounts
        .iter()
        .flatten()
        .map(|m| m.name.as_str())
        .collect()
}

#[test]
fn the_builder_runs_first_without_credentials_and_the_pusher_alone_mounts_the_push_secret() {
    let pod = pod(&["Containerfile"]);
    let spec = pod.spec.as_ref().unwrap();

    assert_eq!(builder_of(&pod).name, "builder");
    assert_eq!(pusher_of(&pod).name, "pusher");
    assert_eq!(mounted_volumes(builder_of(&pod)), ["context", "output"]);
    assert_eq!(mounted_volumes(pusher_of(&pod)), ["output", "push-secret"]);
    let secrets: Vec<&str> = spec
        .volumes
        .iter()
        .flatten()
        .filter_map(|v| v.secret.as_ref()?.secret_name.as_deref())
        .collect();
    assert_eq!(secrets, ["df-push"]);
    // Required: the kubelet starts nothing while the Secret is missing and reports `FailedMount`.
    let secret = spec
        .volumes
        .iter()
        .flatten()
        .find_map(|v| v.secret.as_ref())
        .unwrap();
    assert_eq!(secret.optional, Some(false));
    assert_eq!(spec.automount_service_account_token, Some(false));
    assert_eq!(spec.restart_policy.as_deref(), Some("Never"));
}

/// Kaniko runs `RUN` steps in its own filesystem: a mount at a path the Containerfile uses, such
/// as `/workspace`, makes that step fail. Kaniko keeps `/kaniko` out of the image.
#[test]
fn the_builder_mounts_nothing_outside_the_kaniko_directory() {
    let pod = pod(&["Containerfile"]);

    for mount in builder_of(&pod).volume_mounts.iter().flatten() {
        assert!(
            mount.mount_path.starts_with("/kaniko/"),
            "{}",
            mount.mount_path
        );
    }
}

#[test]
fn the_containers_get_the_environment_and_arguments_with_variable_references() {
    let pod = pod(&["Containerfile"]);
    let env = |container: &Container, name: &str| -> Option<String> {
        container
            .env
            .iter()
            .flatten()
            .find(|var| var.name == name)
            .and_then(|var| var.value.clone())
    };

    let builder = builder_of(&pod);
    assert_eq!(
        env(builder, "DF_CONTEXT_DIR").as_deref(),
        Some("/kaniko/buildcontext")
    );
    assert_eq!(
        env(builder, "DF_CONTAINERFILE").as_deref(),
        Some("/kaniko/buildcontext/Containerfile")
    );
    assert_eq!(
        env(builder, "DF_OUTPUT").as_deref(),
        Some("/kaniko/output/image.tar")
    );
    assert_eq!(
        env(builder, "DF_IMAGE_REF").as_deref(),
        Some("registry.example.org/df/df:ab12-4")
    );
    assert_eq!(env(builder, "DOCKER_CONFIG"), None);
    let pusher = pusher_of(&pod);
    assert_eq!(env(pusher, "DOCKER_CONFIG").as_deref(), Some("/docker"));
    let builder_args = builder.args.as_ref().unwrap();
    assert!(
        builder_args
            .iter()
            .any(|a| a == "--destination=$(DF_IMAGE_REF)")
    );
    assert!(
        pusher
            .args
            .as_ref()
            .unwrap()
            .iter()
            .any(|a| a == "$(DF_OUTPUT)")
    );
}

#[test]
fn configured_arguments_replace_the_defaults() {
    let mut config = config();
    config.builder.args = vec!["build".into(), "$(DF_CONTEXT_DIR)".into()];

    let pod = render_pod(&spec(&["Containerfile"]), &config, "homelab").unwrap();

    assert_eq!(
        builder_of(&pod).args,
        Some(vec!["build".into(), "$(DF_CONTEXT_DIR)".into()])
    );
}

#[test]
fn the_deadline_is_the_active_deadline_of_the_pod() {
    assert_eq!(
        pod(&["Containerfile"])
            .spec
            .unwrap()
            .active_deadline_seconds,
        Some(900)
    );
}

#[test]
fn nested_context_paths_map_keys_to_paths_and_the_config_map_holds_the_bytes() {
    let build = spec(&["Containerfile", "scripts/setup.sh"]);
    let owner = OwnerReference {
        name: "build-df-4".into(),
        uid: "uid-1".into(),
        ..Default::default()
    };

    let pod = render_pod(&build, &config(), "homelab").unwrap();
    let config_map = render_context(&build, "homelab", "df-builds", owner).unwrap();

    let volume = pod
        .spec
        .as_ref()
        .unwrap()
        .volumes
        .iter()
        .flatten()
        .find_map(|v| v.config_map.as_ref())
        .unwrap();
    assert_eq!(volume.name, "build-df-4");
    assert_eq!(volume.default_mode, Some(0o644));
    let items: Vec<(&str, &str)> = volume
        .items
        .iter()
        .flatten()
        .map(|i| (i.key.as_str(), i.path.as_str()))
        .collect();
    assert_eq!(items, [("f0", "Containerfile"), ("f1", "scripts/setup.sh")]);
    let data = config_map.binary_data.unwrap();
    assert_eq!(data["f1"].0, b"scripts/setup.sh");
    assert_eq!(
        config_map.metadata.owner_references.unwrap()[0].uid,
        "uid-1"
    );
    assert_eq!(config_map.metadata.name.as_deref(), Some("build-df-4"));
}

#[test]
fn paths_outside_the_context_are_refused() {
    for path in ["../etc/passwd", "/abs", "a//b", "./a", ""] {
        assert_eq!(
            render_pod(&spec(&[path]), &config(), "homelab").unwrap_err(),
            BuildRenderError::InvalidPath(path.into()),
            "{path}"
        );
    }
}

#[test]
fn pod_and_config_map_carry_the_build_and_instance_labels() {
    let build = spec(&["Containerfile"]);
    let pod = render_pod(&build, &config(), "homelab").unwrap();

    let labels = pod.metadata.labels.as_ref().unwrap();
    assert_eq!(labels["dark-factory.io/instance"], "homelab");
    assert_eq!(labels["dark-factory.io/project"], "DF");
    assert_eq!(build_id_of(&pod.metadata), Some(build.build_id));
    assert_eq!(pod.metadata.namespace.as_deref(), Some("df-builds"));
}

#[test]
fn the_pod_has_no_placement_without_configuration() {
    let spec = pod(&["Containerfile"]).spec.unwrap();

    assert_eq!(spec.node_selector, None);
    assert_eq!(spec.tolerations, None);
}

#[test]
fn node_selector_and_tolerations_place_the_pod() {
    let mut config = config();
    config
        .node_selector
        .insert("kubernetes.io/arch".into(), "amd64".into());
    config.tolerations = vec![df_core::config::SandboxToleration {
        key: Some("example.org/builds".into()),
        operator: df_core::config::TolerationOperator::Exists,
        value: None,
        effect: Some(df_core::config::TaintEffect::NoSchedule),
        toleration_seconds: None,
    }];

    let spec = render_pod(&spec(&["Containerfile"]), &config, "homelab")
        .unwrap()
        .spec
        .unwrap();

    assert_eq!(spec.node_selector.unwrap()["kubernetes.io/arch"], "amd64");
    let tolerations = spec.tolerations.unwrap();
    assert_eq!(tolerations[0].key.as_deref(), Some("example.org/builds"));
    assert_eq!(tolerations[0].operator.as_deref(), Some("Exists"));
    assert_eq!(tolerations[0].effect.as_deref(), Some("NoSchedule"));
}

#[test]
fn resources_apply_to_both_containers() {
    let mut config = config();
    config
        .resources
        .limits
        .insert("memory".into(), "2Gi".into());

    let pod = render_pod(&spec(&["Containerfile"]), &config, "homelab").unwrap();

    for container in [builder_of(&pod), pusher_of(&pod)] {
        let limits = container
            .resources
            .as_ref()
            .unwrap()
            .limits
            .as_ref()
            .unwrap();
        assert_eq!(limits["memory"].0, "2Gi");
    }
}
