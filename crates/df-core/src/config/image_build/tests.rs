use crate::config::InstanceConfig;

const MINIMAL_DB: &str = r"
database:
  host: pg
  port: 5432
  database: dark_factory
  user: dark_factory_app
  passwordFile: /run/secrets/db-password
  schema: dark_factory
  maxConnections: 4
  migrate:
    appRole: dark_factory_app
    manageAppRole: true
    appPasswordFile: /run/secrets/app-password
runs:
  chatKeepAliveSeconds: 1800
sandbox:
  runtimeImage: ghcr.io/example/runtime:1
  issuerName: dark-factory-ca-issuer
  readOnlyDataSizeLimit: 10Gi
  gitNetworkTimeoutSeconds: 1800
  sharedDirSizeLimit: 1Gi
  sidecarDefaultResources: {}
";

const COMPLETE: &str = r"
imageBuild:
  namespace: df-builds
  registryPrefix: registry.example.org/df
  pushSecret: df-push
  builder: {image: gcr.io/kaniko-project/executor:v1}
  pusher: {image: gcr.io/go-containerregistry/crane:v0.20}
";

fn parse(extra: &str) -> Result<InstanceConfig, crate::config::ConfigError> {
    InstanceConfig::from_yaml_str(&format!("{MINIMAL_DB}{extra}"))
}

#[test]
fn image_build_is_disabled_without_its_section() {
    let cfg = parse("").unwrap();

    assert!(!cfg.image_build.enabled());
    assert_eq!(cfg.image_build.deadline_seconds, 1800);
    assert_eq!(cfg.image_build.max_concurrent, None);
    assert_eq!(cfg.image_build.retention_seconds, 604_800);
    assert_eq!(cfg.sandbox.provisioning.default_image, None);
}

#[test]
fn retention_seconds_defaults_to_seven_days_and_is_overridable() {
    let cfg = parse(COMPLETE).unwrap();
    assert_eq!(cfg.image_build.retention_seconds, 604_800);

    let cfg = parse("imageBuild:\n  retentionSeconds: 86400\n").unwrap();
    assert_eq!(cfg.image_build.retention_seconds, 86_400);
}

#[test]
fn complete_image_build_section_is_enabled_with_default_arguments() {
    let cfg = parse(COMPLETE).unwrap();

    assert!(cfg.image_build.enabled());
    assert!(cfg.image_build.missing_keys().is_empty());
    assert_eq!(cfg.image_build.namespace, "df-builds");
    assert!(
        cfg.image_build
            .builder_args()
            .iter()
            .any(|a| a == "--no-push")
    );
    assert!(cfg.image_build.pusher_args().iter().any(|a| a == "push"));
}

#[test]
fn incomplete_image_build_section_names_every_missing_key() {
    let cfg = parse(
        "imageBuild:\n  namespace: df-builds\n  registryPrefix: registry.example.org/df\n  builder: {image: b}\n",
    )
    .unwrap();

    assert!(!cfg.image_build.enabled());
    assert_eq!(
        cfg.image_build.missing_keys(),
        ["imageBuild.pushSecret", "imageBuild.pusher.image"]
    );
}

#[test]
fn blank_image_build_values_count_as_missing() {
    let cfg = parse("imageBuild:\n  namespace: \"  \"\n  pushSecret: df-push\n").unwrap();

    assert!(
        cfg.image_build
            .missing_keys()
            .contains(&"imageBuild.namespace")
    );
}

#[test]
fn image_build_limits_and_default_image_are_read() {
    let cfg = parse(
        "  defaultImage: ghcr.io/example/base:1\nimageBuild:\n  deadlineSeconds: 60\n  maxConcurrent: 2\n",
    )
    .unwrap();

    assert_eq!(cfg.image_build.deadline_seconds, 60);
    assert_eq!(cfg.image_build.max_concurrent, Some(2));
    assert_eq!(
        cfg.sandbox.provisioning.default_image.as_deref(),
        Some("ghcr.io/example/base:1")
    );
}

#[test]
fn blank_default_image_counts_as_unset() {
    let cfg = parse("  defaultImage: \"\"\n").unwrap();

    assert_eq!(cfg.sandbox.provisioning.default_image, None);
}

#[test]
fn invalid_image_build_settings_are_rejected_naming_the_key() {
    for (body, key) in [
        ("deadlineSeconds: 0", "imageBuild.deadlineSeconds"),
        ("maxConcurrent: 0", "imageBuild.maxConcurrent"),
        ("retentionSeconds: 60", "imageBuild.retentionSeconds"),
        (
            "registryPrefix: \"registry.example.org/DF\"",
            "imageBuild.registryPrefix",
        ),
        ("pushSecret: Bad_Name", "imageBuild.pushSecret"),
        ("namespace: Bad_Name", "imageBuild.namespace"),
        ("resources: {limits: {cpu: lots}}", "imageBuild.resources"),
        ("nodeSelector: {\"bad key!\": x}", "imageBuild.nodeSelector"),
        (
            "tolerations: [{operator: Equal, value: x}]",
            "imageBuild.tolerations",
        ),
    ] {
        let err = parse(&format!("imageBuild:\n  {body}\n"))
            .unwrap_err()
            .to_string();
        assert!(err.contains(key), "{body}: {err}");
    }
}

#[test]
fn build_pod_placement_is_read() {
    let cfg = parse(
        "imageBuild:\n  nodeSelector: {kubernetes.io/arch: amd64}\n  tolerations:\n    - key: example.org/builds\n      operator: Exists\n      effect: NoSchedule\n",
    )
    .unwrap();

    assert_eq!(cfg.image_build.node_selector["kubernetes.io/arch"], "amd64");
    assert_eq!(cfg.image_build.tolerations.len(), 1);
}
