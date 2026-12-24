use super::*;
use crate::testing::{
    MINIMAL_CONFIG_WITHOUT_CHART_VALUES_YAML, MINIMAL_CONFIG_YAML, SANDBOX_CHART_VALUES_YAML,
};
use df_sandbox_contract::LandlockMode;
use secrecy::ExposeSecret;
use std::io::Write;
use tempfile::NamedTempFile;

const VALID_FIXTURE: &str = r"
instanceName: homelab-dev
database:
  host: pg.dark-factory.svc
  port: 5432
  database: dark_factory
  user: dark_factory_app
  passwordFile: /run/secrets/db-password
  schema: dark_factory
  maxConnections: 16
  migrate:
    appRole: dark_factory_app
    manageAppRole: true
    appPasswordFile: /run/secrets/app-password
server:
  httpPort: 8080
  agentPort: 9443
  internalGrpcPort: 9444
gateway:
  proxyPort: 3128
  internalGrpcPort: 9444
  healthPort: 8080
runs:
  chatKeepAliveSeconds: 1800
sandbox:
  namespace: dark-factory-sandboxes
  instanceNamespace: dark-factory
  runtimeImage: ghcr.io/example/runtime:1
  issuerName: dark-factory-ca-issuer
  readOnlyDataSizeLimit: 10Gi
  gitNetworkTimeoutSeconds: 1800
  sharedDirSizeLimit: 1Gi
  sidecarDefaultResources: {}
";

#[test]
fn auth_is_optional_and_roles_claim_defaults_to_roles() {
    assert!(
        InstanceConfig::from_yaml_str(VALID_FIXTURE)
            .unwrap()
            .auth
            .is_none()
    );
    let yaml = format!(
        "{VALID_FIXTURE}publicUrl: https://factory.example.org\nauth:\n  issuerUrl: https://kc.example.org/realms/df\n  clientId: dark-factory\n  clientSecretFile: /run/secrets/oidc/secret\n"
    );
    let auth = InstanceConfig::from_yaml_str(&yaml).unwrap().auth.unwrap();
    assert_eq!(auth.roles_claim, "roles");
    assert_eq!(auth.client_id, "dark-factory");
    assert!(auth.extra_scopes.is_empty());
}

#[test]
fn auth_extra_scopes_are_a_list() {
    let yaml = format!(
        "{VALID_FIXTURE}publicUrl: http://127.0.0.1:8080\nauth:\n  issuerUrl: http://127.0.0.1:5556/dex\n  clientId: dark-factory\n  clientSecretFile: /s\n  extraScopes: [groups, offline_access]\n"
    );
    let auth = InstanceConfig::from_yaml_str(&yaml).unwrap().auth.unwrap();
    assert_eq!(auth.extra_scopes, ["groups", "offline_access"]);
}

const AUTH_SECTION: &str = "auth:\n  issuerUrl: https://kc.example.org/realms/df\n  clientId: dark-factory\n  clientSecretFile: /s\n";

#[test]
fn top_level_public_url_parses() {
    let yaml = format!("{VALID_FIXTURE}publicUrl: https://factory.example.org\n");
    let cfg = InstanceConfig::from_yaml_str(&yaml).unwrap();
    assert_eq!(
        cfg.public_url.as_ref().map(url::Url::as_str),
        Some("https://factory.example.org/")
    );
    assert!(
        InstanceConfig::from_yaml_str(VALID_FIXTURE)
            .unwrap()
            .public_url
            .is_none()
    );
}

#[test]
fn a_public_url_that_is_not_a_url_is_rejected_naming_the_setting() {
    let yaml = format!("{VALID_FIXTURE}publicUrl: not a url\n");
    let err = InstanceConfig::from_yaml_str(&yaml)
        .unwrap_err()
        .to_string();
    assert!(err.contains("publicUrl"), "{err}");
}

#[test]
fn public_url_inside_auth_is_rejected_as_unknown_field() {
    let yaml = format!(
        "{VALID_FIXTURE}publicUrl: https://f.example.org\n{AUTH_SECTION}  publicUrl: https://f.example.org\n"
    );
    let err = InstanceConfig::from_yaml_str(&yaml)
        .unwrap_err()
        .to_string();
    assert!(err.contains("publicUrl"), "{err}");
}

#[test]
fn auth_without_public_url_fails_naming_public_url() {
    let yaml = format!("{VALID_FIXTURE}{AUTH_SECTION}");
    let err = InstanceConfig::from_yaml_str(&yaml)
        .unwrap_err()
        .to_string();
    assert!(err.contains("publicUrl"), "{err}");
}

#[test]
fn plain_http_public_url_on_a_remote_host_sets_the_warning_flag() {
    let flag = |url: &str| {
        let yaml = format!("{VALID_FIXTURE}publicUrl: {url}\n");
        InstanceConfig::from_yaml_str(&yaml)
            .unwrap()
            .public_url_is_plain_http_remote()
    };
    assert!(flag("http://factory.internal"));
    assert!(!flag("https://factory.internal"));
    for local in [
        "http://127.0.0.1:8080",
        "http://localhost:8080",
        "http://[::1]:8080",
    ] {
        assert!(!flag(local), "{local}");
    }
    assert!(
        !InstanceConfig::from_yaml_str(VALID_FIXTURE)
            .unwrap()
            .public_url_is_plain_http_remote()
    );
}

#[test]
fn plugins_are_a_map_with_free_form_settings() {
    let yaml = format!(
        "{VALID_FIXTURE}plugins:\n  forgejo:\n    path: /p.wasm\n    callTimeoutSeconds: 5\n    settings:\n      wip-prefixes: 'WIP:'\n  other:\n    path: /o.wasm\n"
    );
    let cfg = InstanceConfig::from_yaml_str(&yaml).unwrap();
    let forgejo = &cfg.plugins["forgejo"];
    assert_eq!(forgejo.path, PathBuf::from("/p.wasm"));
    assert_eq!((forgejo.call_timeout_seconds, forgejo.memory_mib), (5, 64));
    assert_eq!(forgejo.settings["wip-prefixes"], "WIP:");
    assert!(cfg.plugins["other"].settings.is_empty());
    assert!(
        InstanceConfig::from_yaml_str(VALID_FIXTURE)
            .unwrap()
            .plugins
            .is_empty()
    );
}

#[test]
fn plugin_call_timeout_above_300_seconds_is_rejected_naming_key_and_maximum() {
    let yaml = format!(
        "{VALID_FIXTURE}plugins:\n  forgejo:\n    path: /p.wasm\n    callTimeoutSeconds: 600\n"
    );
    let err = InstanceConfig::from_yaml_str(&yaml)
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("plugins.forgejo.callTimeoutSeconds") && err.contains("300"),
        "{err}"
    );
    let at_maximum = yaml.replace("600", "300");
    assert!(InstanceConfig::from_yaml_str(&at_maximum).is_ok());
}

#[test]
fn plugin_call_timeout_of_zero_is_rejected_naming_the_key() {
    let yaml = format!(
        "{VALID_FIXTURE}plugins:\n  forgejo:\n    path: /p.wasm\n    callTimeoutSeconds: 0\n"
    );
    let err = InstanceConfig::from_yaml_str(&yaml)
        .unwrap_err()
        .to_string();
    assert!(err.contains("plugins.forgejo.callTimeoutSeconds"), "{err}");
}

fn plugin(yaml_body: &str) -> Result<PluginConfig, ConfigError> {
    let yaml = format!("{VALID_FIXTURE}plugins:\n  github:\n    path: /g.wasm\n{yaml_body}");
    Ok(InstanceConfig::from_yaml_str(&yaml)?.plugins["github"].clone())
}

#[test]
fn plugin_webhook_secret_reference_is_optional_and_generate_defaults_to_false() {
    assert_eq!(plugin("").unwrap().webhook_secret, None);
    let plain = plugin("    webhookSecret:\n      ref: k8s://wh/secret\n").unwrap();
    assert_eq!(
        plain.webhook_secret,
        Some(WebhookSecretConfig {
            reference: SecretRef::parse("k8s://wh/secret").unwrap(),
            generate: false,
        })
    );
    let generated =
        plugin("    webhookSecret:\n      ref: k8s://wh/secret\n      generate: true\n").unwrap();
    assert!(generated.webhook_secret.unwrap().generate);
}

#[test]
fn plugin_webhook_secret_old_form_is_rejected_naming_the_unknown_field() {
    let err = plugin("    webhookSecret:\n      name: wh\n      key: secret\n")
        .unwrap_err()
        .to_string();
    assert!(err.contains("name"), "{err}");
}

#[test]
fn plugin_webhook_secret_invalid_reference_is_rejected_naming_the_setting() {
    let err = plugin("    webhookSecret:\n      ref: \"k8s://wh secret/secret\"\n")
        .unwrap_err()
        .to_string();
    assert!(err.contains("webhookSecret"), "{err}");
}

#[test]
fn plugin_webhook_secret_file_is_rejected_as_unknown_field() {
    let err = plugin("    webhookSecretFile: /var/run/webhooks/github\n")
        .unwrap_err()
        .to_string();
    assert!(err.contains("webhookSecretFile"), "{err}");
}

#[test]
fn plugin_hosts_accept_a_plain_string() {
    let cfg = plugin("    hosts:\n      - ghe.example.org\n").unwrap();
    assert_eq!(cfg.hosts, [HostRoute::Host("ghe.example.org".into())]);
}

#[test]
fn plugin_hosts_accept_host_with_api_url() {
    let cfg = plugin(
        "    hosts:\n      - host: github.com\n        apiUrl: https://api.github.com\n      - ghe.example.org\n",
    )
    .unwrap();
    assert_eq!(
        cfg.hosts,
        [
            HostRoute::WithApiUrl(HostWithApiUrl {
                host: "github.com".into(),
                api_url: "https://api.github.com".into(),
            }),
            HostRoute::Host("ghe.example.org".into()),
        ]
    );
}

#[test]
fn plugin_host_with_api_url_rejects_unknown_keys() {
    for entry in [
        "      - host: a\n        api: b\n",
        "      - host: a\n        apiUrl: https://b\n        api: c\n",
    ] {
        assert!(plugin(&format!("    hosts:\n{entry}")).is_err(), "{entry}");
    }
}

#[test]
fn plugin_auth_scheme_accepts_bearer() {
    let cfg = plugin("    authScheme: bearer\n").unwrap();
    assert_eq!(cfg.auth_scheme, AuthScheme::Bearer.into());
}

#[test]
fn plugin_unknown_auth_scheme_is_kept_for_the_routing_table_to_reject() {
    let cfg = plugin("    authScheme: basic\n").unwrap();
    assert_eq!(cfg.auth_scheme, AuthSchemeSetting::Unknown("basic".into()));
}

#[test]
fn plugin_without_hosts_and_auth_scheme_is_default_with_token() {
    let cfg = plugin("").unwrap();
    assert!(cfg.hosts.is_empty());
    assert_eq!(cfg.auth_scheme, AuthScheme::Token.into());
    assert_eq!(cfg, PluginConfig::new("/g.wasm"));
}

#[test]
fn cluster_targets_default_to_no_namespaces() {
    let cfg: ClusterTargetsConfig = serde_saphyr::from_str("namespaces: [a, b]").unwrap();
    assert!(!cfg.any_namespace);
    assert_eq!(cfg.namespaces, ["a", "b"]);
    assert_eq!(ClusterTargetsConfig::default().namespaces.len(), 0);
}

#[test]
fn sandbox_section_defaults_leave_runtime_class_and_storage_class_unset() {
    let section: SandboxSectionConfig = serde_saphyr::from_str("namespace: sb").unwrap();
    let p = &section.provisioning;
    assert_eq!(p.namespace, "sb");
    assert_eq!(p.storage_class, None);
    assert_eq!(p.runtime_class_name, None);
    assert_eq!(p.pvc_size, "20Gi");
    assert_eq!(p.issuer_kind, "ClusterIssuer");
    assert_eq!(section.endpoints, SandboxEndpointsConfig::default());
    assert_eq!(
        section.provisioning,
        SandboxProvisioningConfig {
            namespace: "sb".into(),
            ..Default::default()
        }
    );
}

#[test]
fn harness_images_come_from_the_parsed_instance_config() {
    let yaml = format!(
        "{MINIMAL_CONFIG_YAML}harness:\n  claudeCode:\n    image: registry.example/harness:1\n  opencode:\n    image: registry.example/opencode:2\n  mistralVibe:\n    image: registry.example/mistral-vibe:3\n"
    );
    let cfg = InstanceConfig::from_yaml_str(&yaml).unwrap();
    assert_eq!(
        cfg.harness.images(),
        BTreeMap::from([
            (
                CLAUDE_CODE_HARNESS.to_string(),
                "registry.example/harness:1".to_string()
            ),
            (
                OPENCODE_HARNESS.to_string(),
                "registry.example/opencode:2".to_string()
            ),
            (
                MISTRAL_VIBE_HARNESS.to_string(),
                "registry.example/mistral-vibe:3".to_string()
            )
        ])
    );
}

#[test]
fn opencode_defaults_and_overrides_come_from_the_instance_config() {
    let cfg = InstanceConfig::from_yaml_str(MINIMAL_CONFIG_YAML).unwrap();
    assert_eq!(
        cfg.harness.opencode.adapter_command,
        ["/opt/harness/opencode/bin/opencode", "acp"]
    );
    assert_eq!(
        cfg.harness.opencode.image,
        "ghcr.io/prskr/dark-factory/opencode-harness:2.5.1"
    );
    assert!(cfg.harness.opencode.env.is_empty());
    assert_eq!(cfg.harness.images().len(), 3);

    let yaml = format!(
        "{MINIMAL_CONFIG_YAML}harness:\n  opencode:\n    image: registry.example/oc:1\n    adapterCommand: [/bin/oc]\n    env:\n      A: b\n"
    );
    let cfg = InstanceConfig::from_yaml_str(&yaml).unwrap();
    assert_eq!(
        cfg.harness.images()[OPENCODE_HARNESS],
        "registry.example/oc:1"
    );
    assert_eq!(
        cfg.harness.adapter_command(OPENCODE_HARNESS),
        Some(&["/bin/oc".to_string()][..])
    );
    assert_eq!(cfg.harness.env(OPENCODE_HARNESS).unwrap()["A"], "b");
    assert!(cfg.harness.adapter_command("nope").is_none());
}

#[test]
fn opencode_rejects_unknown_keys() {
    let err = InstanceConfig::from_yaml_str(&format!(
        "{MINIMAL_CONFIG_YAML}harness:\n  opencode:\n    settingsJson: x\n"
    ))
    .unwrap_err();
    assert!(err.to_string().contains("unknown field"), "{err}");
}

#[test]
fn mistral_vibe_defaults_and_overrides_come_from_the_instance_config() {
    let cfg = InstanceConfig::from_yaml_str(MINIMAL_CONFIG_YAML).unwrap();
    assert_eq!(
        cfg.harness.mistral_vibe.adapter_command,
        ["/opt/harness/mistral-vibe/bin/vibe-acp"]
    );
    assert_eq!(
        cfg.harness.mistral_vibe.image,
        "ghcr.io/prskr/dark-factory/mistral-vibe-harness:3.2.9"
    );
    assert!(cfg.harness.mistral_vibe.env.is_empty());

    let yaml = format!(
        "{MINIMAL_CONFIG_YAML}harness:\n  mistralVibe:\n    image: registry.example/mv:1\n    adapterCommand: [/bin/mv]\n    env:\n      A: b\n"
    );
    let cfg = InstanceConfig::from_yaml_str(&yaml).unwrap();
    assert_eq!(
        cfg.harness.images()[MISTRAL_VIBE_HARNESS],
        "registry.example/mv:1"
    );
    assert_eq!(
        cfg.harness.adapter_command(MISTRAL_VIBE_HARNESS),
        Some(&["/bin/mv".to_string()][..])
    );
    assert_eq!(cfg.harness.env(MISTRAL_VIBE_HARNESS).unwrap()["A"], "b");
}

#[test]
fn mistral_vibe_rejects_unknown_keys() {
    let err = InstanceConfig::from_yaml_str(&format!(
        "{MINIMAL_CONFIG_YAML}harness:\n  mistralVibe:\n    settingsJson: x\n"
    ))
    .unwrap_err();
    assert!(err.to_string().contains("unknown field"), "{err}");
}

#[test]
fn blank_harness_image_counts_as_not_configured() {
    let yaml = format!(
        "{MINIMAL_CONFIG_YAML}harness:\n  claudeCode:\n    image: \"  \"\n  opencode:\n    image: \"\"\n  mistralVibe:\n    image: \"\"\n"
    );
    let cfg = InstanceConfig::from_yaml_str(&yaml).unwrap();
    assert!(cfg.harness.images().is_empty());
}

#[test]
fn removed_runtime_delivery_key_is_ignored() {
    let section: SandboxSectionConfig =
        serde_saphyr::from_str("namespace: sb\nruntimeDelivery: initContainer").unwrap();
    assert_eq!(section.provisioning.namespace, "sb");
}

#[test]
fn sandbox_log_level_defaults_to_info_and_reads_explicit_value() {
    let section: SandboxSectionConfig = serde_saphyr::from_str("namespace: sb").unwrap();
    assert_eq!(section.provisioning.log_level, "info");
    let section: SandboxSectionConfig =
        serde_saphyr::from_str("logLevel: info,factory_agent=debug").unwrap();
    assert_eq!(section.provisioning.log_level, "info,factory_agent=debug");
}

#[test]
fn sandbox_landlock_defaults_to_enforce_and_reads_disabled() {
    let section: SandboxSectionConfig = serde_saphyr::from_str("namespace: sb").unwrap();
    assert_eq!(section.provisioning.landlock, LandlockMode::Enforce);
    let section: SandboxSectionConfig = serde_saphyr::from_str("landlock: disabled").unwrap();
    assert_eq!(section.provisioning.landlock, LandlockMode::Disabled);
}

#[test]
fn sandbox_landlock_rejects_other_values() {
    let result: Result<SandboxSectionConfig, _> = serde_saphyr::from_str("landlock: off");
    assert!(result.is_err());
}

#[test]
fn sandbox_section_empty_strings_mean_unset() {
    let section: SandboxSectionConfig =
        serde_saphyr::from_str("storageClass: \"\"\nruntimeClassName: \"  \"").unwrap();
    assert_eq!(section.provisioning.storage_class, None);
    assert_eq!(section.provisioning.runtime_class_name, None);

    let section: SandboxSectionConfig =
        serde_saphyr::from_str("storageClass: fast\nruntimeClassName: kata").unwrap();
    assert_eq!(section.provisioning.storage_class.as_deref(), Some("fast"));
    assert_eq!(
        section.provisioning.runtime_class_name.as_deref(),
        Some("kata")
    );
}

#[test]
fn sandbox_section_reads_provisioning_and_endpoint_keys_from_one_table() {
    let section: SandboxSectionConfig = serde_saphyr::from_str(
        "namespace: sb\ncontrolPlaneIp: 10.0.0.1\ngatewayServiceName: gw\ncontrolPlaneTlsServerName: cp.local",
    )
    .unwrap();
    assert_eq!(section.provisioning.namespace, "sb");
    assert_eq!(
        section.endpoints.control_plane_ip,
        Some("10.0.0.1".parse().unwrap())
    );
    assert_eq!(
        section.endpoints.gateway_service_name.as_deref(),
        Some("gw")
    );
    assert_eq!(
        section.endpoints.control_plane_tls_server_name.as_deref(),
        Some("cp.local")
    );
}

#[test]
fn loads_valid_instance_config_fixture_and_reads_secret_file() {
    let mut pw_file = NamedTempFile::new().unwrap();
    writeln!(pw_file, "s3cr3t-pass").unwrap();

    let yaml = VALID_FIXTURE.replace("/run/secrets/db-password", pw_file.path().to_str().unwrap());
    let mut cfg_file = NamedTempFile::new().unwrap();
    write!(cfg_file, "{yaml}").unwrap();

    let cfg = InstanceConfig::from_file(cfg_file.path()).expect("should load valid config");
    assert_eq!(cfg.instance_name, "homelab-dev");
    assert_eq!(cfg.database.host, "pg.dark-factory.svc");
    assert_eq!(cfg.database.port, 5432);
    assert_eq!(cfg.database.database, "dark_factory");
    assert_eq!(cfg.database.user, "dark_factory_app");
    assert_eq!(cfg.database.schema, "dark_factory");
    assert_eq!(cfg.database.max_connections, 16);
    assert!(cfg.database.migrate.manage_app_role);
    assert_eq!(cfg.server.http_port, 8080);
    assert_eq!(cfg.server.agent_port, 9443);
    assert_eq!(cfg.server.internal_grpc_port, 9444);
    assert_eq!(cfg.gateway.proxy_port, 3128);

    let secret = cfg.database.read_password().unwrap();
    assert_eq!(secret.expose_secret(), "s3cr3t-pass");
}

#[test]
fn gateway_section_has_defaults_derived_from_the_instance_name() {
    let gateway = InstanceConfig::from_yaml_str(MINIMAL_CONFIG_YAML)
        .unwrap()
        .gateway;
    assert_eq!(gateway.buffer_size, 10_000);
    assert_eq!(gateway.buffer_max_age_seconds, 3600);
    assert!(gateway.blocked_cidrs.is_empty() && gateway.headless_service.is_none());
    assert_eq!(gateway.control_plane_name("df"), "df-control-plane");
    assert_eq!(gateway.identity_name("df"), "df-gateway");

    let yaml = format!(
        "{MINIMAL_CONFIG_YAML}gateway:\n  controlPlaneHost: cp.svc\n  identity: gw\n  headlessService: gw-headless.ns.svc\n  bufferSize: 50\n  bufferMaxAgeSeconds: 120\n  blockedCidrs: [\"10.42.0.0/16\"]\n"
    );
    let gateway = InstanceConfig::from_yaml_str(&yaml).unwrap().gateway;
    assert_eq!(gateway.control_plane_name("df"), "cp.svc");
    assert_eq!(gateway.identity_name("df"), "gw");
    assert_eq!(gateway.buffer_size, 50);
    assert_eq!(gateway.buffer_max_age_seconds, 120);
    assert_eq!(gateway.blocked_cidrs, ["10.42.0.0/16"]);
}

#[test]
fn gateway_hold_seconds_defaults_to_60_and_is_limited_to_300() {
    let minimal = MINIMAL_CONFIG_YAML;
    let gateway = InstanceConfig::from_yaml_str(minimal).unwrap().gateway;
    assert_eq!(gateway.hold_seconds, 60);
    assert_eq!(gateway.hold(), Duration::from_secs(60));

    for (value, ok) in [(0, true), (300, true), (301, false)] {
        let yaml = format!("{minimal}gateway:\n  holdSeconds: {value}\n");
        let result = InstanceConfig::from_yaml_str(&yaml);
        assert_eq!(result.is_ok(), ok, "holdSeconds {value}");
        if let Err(e) = result {
            assert!(e.to_string().contains("gateway.holdSeconds"), "{e}");
        }
    }
}

#[test]
fn health_ports_default_to_8081_and_can_be_set() {
    let cfg = InstanceConfig::from_yaml_str(MINIMAL_CONFIG_YAML).unwrap();
    assert_eq!(cfg.server.health_port, 8081);
    assert_eq!(cfg.gateway.health_port, 8081);
    assert_eq!(ServerConfig::default().health_port, 8081);
    assert_eq!(GatewayConfig::default().health_port, 8081);

    let yaml =
        format!("{MINIMAL_CONFIG_YAML}server:\n  healthPort: 9000\ngateway:\n  healthPort: 9001\n");
    let cfg = InstanceConfig::from_yaml_str(&yaml).unwrap();
    assert_eq!(cfg.server.health_port, 9000);
    assert_eq!(cfg.gateway.health_port, 9001);
}

#[test]
fn network_section_defaults_to_https_only_and_rejects_unknown_keys() {
    assert!(
        !InstanceConfig::from_yaml_str(MINIMAL_CONFIG_YAML)
            .unwrap()
            .network
            .allow_plain_http
    );
    let on = format!("{MINIMAL_CONFIG_YAML}network:\n  allowPlainHttp: true\n");
    assert!(
        InstanceConfig::from_yaml_str(&on)
            .unwrap()
            .network
            .allow_plain_http
    );
    let unknown = format!("{MINIMAL_CONFIG_YAML}network:\n  plainHttp: true\n");
    assert!(InstanceConfig::from_yaml_str(&unknown).is_err());
}

#[test]
fn git_proxy_defaults_to_port_8443_on_the_gateway_name() {
    let gateway = InstanceConfig::from_yaml_str(MINIMAL_CONFIG_YAML)
        .unwrap()
        .gateway;
    assert_eq!(gateway.git_port, 8443);
    assert_eq!(gateway.git_host_name("df"), "df-gateway");

    let yaml =
        format!("{MINIMAL_CONFIG_YAML}gateway:\n  gitPort: 9443\n  gitHost: df-gateway.df.svc\n");
    let gateway = InstanceConfig::from_yaml_str(&yaml).unwrap().gateway;
    assert_eq!(gateway.git_port, 9443);
    assert_eq!(gateway.git_host_name("df"), "df-gateway.df.svc");
}

#[test]
fn web_section_defaults_to_hidden_blocks_off_and_rejects_unknown_keys() {
    let cfg = InstanceConfig::from_yaml_str(MINIMAL_CONFIG_YAML).unwrap();
    assert!(!cfg.web.show_hidden_blocks);

    let on = format!("{MINIMAL_CONFIG_YAML}web:\n  showHiddenBlocks: true\n");
    assert!(
        InstanceConfig::from_yaml_str(&on)
            .unwrap()
            .web
            .show_hidden_blocks
    );

    let unknown = format!("{MINIMAL_CONFIG_YAML}web:\n  showHidden: true\n");
    assert!(InstanceConfig::from_yaml_str(&unknown).is_err());
}

#[test]
fn code_themes_default_and_can_be_set_individually() {
    let themes = InstanceConfig::from_yaml_str(MINIMAL_CONFIG_YAML)
        .unwrap()
        .web
        .code_theme;
    assert_eq!(themes.light, "InspiredGitHub");
    assert_eq!(themes.dark, "base16-ocean.dark");

    let yaml = format!("{MINIMAL_CONFIG_YAML}web:\n  codeTheme:\n    dark: Solarized (dark)\n");
    let themes = InstanceConfig::from_yaml_str(&yaml).unwrap().web.code_theme;
    assert_eq!(themes.light, "InspiredGitHub");
    assert_eq!(themes.dark, "Solarized (dark)");

    let unknown = format!("{MINIMAL_CONFIG_YAML}web:\n  codeTheme:\n    mid: x\n");
    assert!(InstanceConfig::from_yaml_str(&unknown).is_err());
}

#[test]
fn the_instance_commit_identity_setting_is_removed() {
    let yaml = format!(
        "{MINIMAL_CONFIG_YAML}agent:\n  commitIdentity:\n    name: Bot\n    email: bot@example.org\n"
    );
    assert!(InstanceConfig::from_yaml_str(&yaml).is_err());
}

#[test]
fn run_orchestration_sections_have_defaults_and_can_be_overridden() {
    let cfg = InstanceConfig::from_yaml_str(MINIMAL_CONFIG_YAML).unwrap();
    assert!(cfg.agent.tls.is_none());
    assert_eq!(cfg.agent.git_username, "dark-factory");
    assert_eq!(cfg.runs.max_wall_clock_seconds, 7200);
    assert_eq!(cfg.runs.connect_timeout_seconds, 600);
    assert_eq!(cfg.runs.cancel_grace_seconds, 300);
    assert_eq!(cfg.runs.keep_alive_seconds, 600);
    assert_eq!(cfg.runs.max_concurrent, 4);
    assert_eq!(cfg.runs.max_auto_resumes, 3);
    assert_eq!(
        cfg.harness.claude_code.adapter_command,
        [
            "/opt/harness/claude-code/bin/node",
            "/opt/harness/claude-code/node_modules/@agentclientprotocol/claude-agent-acp/dist/index.js"
        ]
    );
    assert_eq!(
        cfg.harness.claude_code.image,
        "ghcr.io/prskr/dark-factory/claude-harness:0.118.1"
    );

    let custom = format!(
        r#"{MINIMAL_CONFIG_WITHOUT_CHART_VALUES_YAML}{SANDBOX_CHART_VALUES_YAML}agent:
  tls:
    certFile: /tls/tls.crt
    keyFile: /tls/tls.key
    clientCaFile: /tls/ca.crt
runs:
  chatKeepAliveSeconds: 1800
  maxWallClockSeconds: 60
  keepAliveSeconds: 30
  maxConcurrent: 1
  maxAutoResumes: 0
harness:
  claudeCode:
    image: registry.example/harness:1
    env:
      DISABLE_AUTOUPDATER: "1"
"#
    );
    let cfg = InstanceConfig::from_yaml_str(&custom).unwrap();
    let tls = cfg.agent.tls.unwrap();
    assert_eq!(tls.client_ca_file, PathBuf::from("/tls/ca.crt"));
    assert_eq!(cfg.runs.max_wall_clock_seconds, 60);
    assert_eq!(cfg.runs.keep_alive_seconds, 30);
    assert_eq!(cfg.runs.max_concurrent, 1);
    assert_eq!(cfg.runs.max_auto_resumes, 0);
    assert_eq!(cfg.runs.connect_timeout_seconds, 600);
    assert_eq!(cfg.harness.claude_code.env["DISABLE_AUTOUPDATER"], "1");
    assert_eq!(cfg.harness.claude_code.image, "registry.example/harness:1");
}

#[test]
fn volume_retention_defaults_to_seven_and_thirty_days_and_can_be_overridden() {
    let cfg = InstanceConfig::from_yaml_str(MINIMAL_CONFIG_YAML).unwrap();
    assert_eq!(cfg.volumes.retain_after_close_seconds, 7 * 24 * 3600);
    assert_eq!(cfg.volumes.idle_ttl_seconds, 30 * 24 * 3600);

    let custom = format!(
        "{MINIMAL_CONFIG_YAML}volumes:\n  retainAfterCloseSeconds: 60\n  idleTtlSeconds: 120\n"
    );
    let cfg = InstanceConfig::from_yaml_str(&custom).unwrap();
    assert_eq!(cfg.volumes.retain_after_close_seconds, 60);
    assert_eq!(cfg.volumes.idle_ttl_seconds, 120);

    let typo = format!("{MINIMAL_CONFIG_YAML}volumes:\n  idleTtl: 120\n");
    assert!(InstanceConfig::from_yaml_str(&typo).is_err());
}

#[test]
fn the_chat_concurrency_limit_defaults_to_two_and_zero_is_rejected() {
    let cfg = InstanceConfig::from_yaml_str(MINIMAL_CONFIG_YAML).unwrap();
    assert_eq!(cfg.runs.max_concurrent_chats, 2);
    let cfg = InstanceConfig::from_yaml_str(&with_runs("  maxConcurrentChats: 5\n")).unwrap();
    assert_eq!(cfg.runs.max_concurrent_chats, 5);
    let err = InstanceConfig::from_yaml_str(&with_runs("  maxConcurrentChats: 0\n")).unwrap_err();
    assert!(err.to_string().contains("runs.maxConcurrentChats"), "{err}");
}

/// The minimal configuration with a `runs` section of `body` (more keys of the section) and the
/// chat keep-alive the chart renders.
fn with_runs(body: &str) -> String {
    format!(
        "{MINIMAL_CONFIG_WITHOUT_CHART_VALUES_YAML}{SANDBOX_CHART_VALUES_YAML}runs:\n  chatKeepAliveSeconds: 1800\n{body}"
    )
}

#[test]
fn a_concurrency_limit_of_zero_is_rejected() {
    let yaml = with_runs("  maxConcurrent: 0\n");
    let err = InstanceConfig::from_yaml_str(&yaml).unwrap_err();
    assert!(err.to_string().contains("runs.maxConcurrent"), "{err}");
}

#[test]
fn typos_in_agent_and_harness_sections_are_rejected() {
    for section in [
        "agent:\n  gitUserName: bot\n",
        "harness:\n  claude_code:\n    env: {}\n",
    ] {
        let err =
            InstanceConfig::from_yaml_str(&format!("{MINIMAL_CONFIG_YAML}{section}")).unwrap_err();
        assert!(
            err.to_string().contains("unknown field"),
            "{section}: {err}"
        );
    }
}

#[test]
fn missing_required_field_yields_error_naming_field() {
    let missing_password_file = r"
database:
  host: pg.dark-factory.svc
  database: dark_factory
  user: dark_factory_app
";
    let err = InstanceConfig::from_yaml_str(missing_password_file).unwrap_err();
    let msg = err.to_string();
    assert!(
        msg.contains("passwordFile"),
        "expected error to name missing field `passwordFile`, got: {msg}"
    );
}

#[test]
fn artifacts_section_defaults_when_missing() {
    let cfg = InstanceConfig::from_yaml_str(MINIMAL_CONFIG_YAML).unwrap();
    assert_eq!(cfg.artifacts.max_text_bytes, 1_048_576);
    assert_eq!(cfg.artifacts.max_image_bytes, 3_932_160);
    assert_eq!(cfg.artifacts.max_per_task, 50);
}

#[test]
fn artifacts_options_can_be_overridden() {
    let yaml = format!("{MINIMAL_CONFIG_YAML}artifacts:\n  maxTextBytes: 2048\n  maxPerTask: 3\n");
    let cfg = InstanceConfig::from_yaml_str(&yaml).unwrap();
    assert_eq!(cfg.artifacts.max_text_bytes, 2048);
    assert_eq!(cfg.artifacts.max_image_bytes, 3_932_160);
    assert_eq!(cfg.artifacts.max_per_task, 3);
}

#[test]
fn invalid_artifact_limits_are_rejected_naming_the_option() {
    for (body, option) in [
        ("maxPerTask: 0", "artifacts.maxPerTask"),
        ("maxTextBytes: 0", "artifacts.maxTextBytes"),
        ("maxImageBytes: 8388609", "artifacts.maxImageBytes"),
    ] {
        let yaml = format!("{MINIMAL_CONFIG_YAML}artifacts:\n  {body}\n");
        let err = InstanceConfig::from_yaml_str(&yaml)
            .unwrap_err()
            .to_string();
        assert!(err.contains(option), "{err}");
    }
}

#[test]
fn task_tree_limits_default_to_depth_5_and_10_open_subtasks() {
    let cfg = InstanceConfig::from_yaml_str(MINIMAL_CONFIG_YAML).unwrap();
    assert_eq!(cfg.tasks.max_depth, 5);
    assert_eq!(cfg.tasks.max_open_subtasks, 10);
    assert_eq!(cfg.tasks, TasksConfig::default());
}

#[test]
fn task_tree_limits_can_be_overridden() {
    let yaml = format!("{MINIMAL_CONFIG_YAML}tasks:\n  maxDepth: 2\n  maxOpenSubtasks: 3\n");
    let cfg = InstanceConfig::from_yaml_str(&yaml).unwrap();
    assert_eq!((cfg.tasks.max_depth, cfg.tasks.max_open_subtasks), (2, 3));
}

#[test]
fn a_task_tree_limit_of_zero_is_rejected_naming_the_option() {
    for (body, option) in [
        ("maxDepth: 0", "tasks.maxDepth"),
        ("maxOpenSubtasks: 0", "tasks.maxOpenSubtasks"),
    ] {
        let yaml = format!("{MINIMAL_CONFIG_YAML}tasks:\n  {body}\n");
        let err = InstanceConfig::from_yaml_str(&yaml)
            .unwrap_err()
            .to_string();
        assert!(err.contains(option), "{err}");
    }
}

#[test]
fn task_retention_is_off_by_default() {
    let cfg = InstanceConfig::from_yaml_str(MINIMAL_CONFIG_YAML).unwrap();
    assert_eq!(cfg.task_retention.delete_after_days, 0);
    assert_eq!(cfg.task_retention, TaskRetentionConfig::default());
}

#[test]
fn task_retention_period_can_be_configured() {
    let yaml = format!("{MINIMAL_CONFIG_YAML}taskRetention:\n  deleteAfterDays: 30\n");
    let cfg = InstanceConfig::from_yaml_str(&yaml).unwrap();
    assert_eq!(cfg.task_retention.delete_after_days, 30);
}

#[test]
fn scheduling_defaults_are_the_waits_of_the_control_plane() {
    let cfg = InstanceConfig::from_yaml_str(MINIMAL_CONFIG_YAML).unwrap();

    assert_eq!(cfg.scheduling.tick(), Duration::from_secs(5));
    assert_eq!(
        cfg.scheduling.resume_backoff(),
        SignedDuration::from_mins(2)
    );
    assert_eq!(cfg.scheduling.forge_retry_base(), Duration::from_secs(30));
    assert_eq!(cfg.scheduling, SchedulingConfig::default());
}

#[test]
fn scheduling_values_can_be_overridden() {
    let yaml = format!(
        "{MINIMAL_CONFIG_YAML}scheduling:\n  tickMillis: 500\n  resumeBackoffSeconds: 5\n  forgeRetryBaseSeconds: 2\n"
    );

    let cfg = InstanceConfig::from_yaml_str(&yaml).unwrap();

    assert_eq!(cfg.scheduling.tick(), Duration::from_millis(500));
    assert_eq!(
        cfg.scheduling.resume_backoff(),
        SignedDuration::from_secs(5)
    );
    assert_eq!(cfg.scheduling.forge_retry_base(), Duration::from_secs(2));
}

#[test]
fn invalid_scheduling_values_are_rejected_naming_the_setting() {
    for (body, option) in [
        ("tickMillis: 0", "scheduling.tickMillis"),
        ("tickMillis: 60001", "scheduling.tickMillis"),
        ("resumeBackoffSeconds: 0", "scheduling.resumeBackoffSeconds"),
        (
            "resumeBackoffSeconds: 3601",
            "scheduling.resumeBackoffSeconds",
        ),
        (
            "forgeRetryBaseSeconds: 0",
            "scheduling.forgeRetryBaseSeconds",
        ),
        (
            "forgeRetryBaseSeconds: 601",
            "scheduling.forgeRetryBaseSeconds",
        ),
    ] {
        let yaml = format!("{MINIMAL_CONFIG_YAML}scheduling:\n  {body}\n");
        let err = InstanceConfig::from_yaml_str(&yaml)
            .unwrap_err()
            .to_string();
        assert!(err.contains(option), "{body}: {err}");
    }
}

#[test]
fn an_unvalidated_huge_resume_backoff_is_clamped_instead_of_panicking() {
    let scheduling = SchedulingConfig {
        resume_backoff_seconds: u64::MAX,
        ..SchedulingConfig::default()
    };

    assert_eq!(
        scheduling.resume_backoff(),
        SignedDuration::from_secs(i64::try_from(MAX_RESUME_BACKOFF_SECONDS).unwrap())
    );
}

#[test]
fn unknown_scheduling_keys_are_rejected() {
    let yaml = format!("{MINIMAL_CONFIG_YAML}scheduling:\n  tickSeconds: 1\n");

    assert!(InstanceConfig::from_yaml_str(&yaml).is_err());
}

#[test]
fn sandbox_image_pull_secrets_keep_their_order_and_default_to_empty() {
    let cfg = InstanceConfig::from_yaml_str(MINIMAL_CONFIG_YAML).unwrap();
    assert!(cfg.sandbox.provisioning.image_pull_secrets.is_empty());

    let yaml = sandbox_yaml("  imagePullSecrets: [corp-mirror, ghcr-team]\n");
    let cfg = InstanceConfig::from_yaml_str(&yaml).unwrap();
    assert_eq!(
        cfg.sandbox.provisioning.image_pull_secrets,
        ["corp-mirror", "ghcr-team"]
    );
}

#[test]
fn invalid_image_pull_secret_names_are_rejected_naming_option_and_entry() {
    let too_long = "a".repeat(254);
    for entry in ["Corp_Mirror", "", "-corp", "corp-", &too_long] {
        let yaml = sandbox_yaml(&format!("  imagePullSecrets: [\"{entry}\"]\n"));
        let err = InstanceConfig::from_yaml_str(&yaml)
            .unwrap_err()
            .to_string();
        assert!(err.contains("sandbox.imagePullSecrets"), "{entry}: {err}");
        // The error quotes the entry, so an empty one shows as `""`.
        assert!(err.contains(&format!("{entry:?}")), "{entry}: {err}");
    }
}

#[test]
fn valid_image_pull_secret_names_are_accepted() {
    let longest = "a".repeat(253);
    let yaml = sandbox_yaml(&format!("  imagePullSecrets: [a.b-c, {longest}]\n"));
    assert!(InstanceConfig::from_yaml_str(&yaml).is_ok());
}

/// The minimal configuration with `body` (indented keys) added to its `sandbox` section.
fn sandbox_yaml(body: &str) -> String {
    format!("{MINIMAL_CONFIG_YAML}{body}")
}

fn sandbox_error(body: &str) -> String {
    InstanceConfig::from_yaml_str(&sandbox_yaml(body))
        .unwrap_err()
        .to_string()
}

#[test]
fn a_config_without_the_runtime_image_or_the_issuer_name_fails_naming_the_key() {
    let database = "database:\n  host: pg\n  database: d\n  user: u\n  passwordFile: /p\nruns:\n  chatKeepAliveSeconds: 1800\n";
    for (section, missing) in [
        ("", "sandbox.runtimeImage"),
        (
            "sandbox:\n  issuerName: i\n  readOnlyDataSizeLimit: 10Gi\n  gitNetworkTimeoutSeconds: 1800\n",
            "sandbox.runtimeImage",
        ),
        (
            "sandbox:\n  runtimeImage: r\n  readOnlyDataSizeLimit: 10Gi\n  gitNetworkTimeoutSeconds: 1800\n",
            "sandbox.issuerName",
        ),
        (
            "sandbox:\n  runtimeImage: ''\n  issuerName: i\n  readOnlyDataSizeLimit: 10Gi\n  gitNetworkTimeoutSeconds: 1800\n",
            "sandbox.runtimeImage",
        ),
    ] {
        let err = InstanceConfig::from_yaml_str(&format!("{database}{section}"))
            .unwrap_err()
            .to_string();
        assert!(err.contains(missing), "{section:?}: {err}");
    }
}

#[test]
fn secret_store_plugin_limits_and_the_data_key_keep_their_defaults_when_unset() {
    let yaml = format!(
        "{MINIMAL_CONFIG_YAML}secretStore:\n  plugins:\n    openbao:\n      path: /p.wasm\n      scheme: bao\n      settings: {{base-url: 'https://bao.example.org'}}\n"
    );
    let cfg = InstanceConfig::from_yaml_str(&yaml).unwrap();
    let plugin = &cfg.secret_store.plugins["openbao"];
    assert_eq!((plugin.call_timeout_seconds, plugin.memory_mib), (30, 64));
    assert_eq!(cfg.data_key.id.get(), 1);
    assert_eq!(
        cfg.data_key.algorithm,
        crate::sealed::Algorithm::XChaCha20Poly1305
    );
}

#[test]
fn sandbox_scheduling_and_resources_default_to_nothing() {
    let p = InstanceConfig::from_yaml_str(MINIMAL_CONFIG_YAML)
        .unwrap()
        .sandbox
        .provisioning;
    assert!(p.node_selector.is_empty());
    assert!(p.tolerations.is_empty());
    assert_eq!(p.affinity, None);
    assert!(p.resources.requests.is_empty());
    assert!(p.resources.limits.is_empty());
}

#[test]
fn empty_sandbox_affinity_counts_as_unset() {
    let cfg = InstanceConfig::from_yaml_str(&sandbox_yaml("  affinity: {}\n")).unwrap();
    assert_eq!(cfg.sandbox.provisioning.affinity, None);
}

#[test]
fn sandbox_resources_with_only_limits_have_empty_requests() {
    let cfg = InstanceConfig::from_yaml_str(&sandbox_yaml(
        "  resources:\n    limits:\n      memory: 8Gi\n",
    ))
    .unwrap();
    let r = cfg.sandbox.provisioning.resources;
    assert!(r.requests.is_empty());
    assert_eq!(r.limits, BTreeMap::from([("memory".into(), "8Gi".into())]));
}

#[test]
fn sandbox_scheduling_values_are_read() {
    let cfg = InstanceConfig::from_yaml_str(&sandbox_yaml(
        "  nodeSelector:\n    dark-factory.io/pool: sandbox\n    empty: \"\"\n  \
         tolerations:\n    - key: dark-factory.io/sandbox\n      operator: Exists\n      effect: NoSchedule\n    \
         - key: gpu\n      value: \"true\"\n      effect: NoExecute\n      tolerationSeconds: 60\n  \
         affinity:\n    podAntiAffinity: {}\n",
    ))
    .unwrap();
    let p = cfg.sandbox.provisioning;
    assert_eq!(p.node_selector["dark-factory.io/pool"], "sandbox");
    assert_eq!(p.tolerations.len(), 2);
    assert_eq!(p.tolerations[0].operator, TolerationOperator::Exists);
    assert_eq!(p.tolerations[1].operator, TolerationOperator::Equal);
    assert_eq!(p.tolerations[1].toleration_seconds, Some(60));
    assert!(p.affinity.is_some());
}

#[test]
fn unknown_fields_in_tolerations_and_resources_are_rejected() {
    for body in [
        "  tolerations:\n    - key: a\n      effects: NoSchedule\n",
        "  resources:\n    limit:\n      cpu: \"1\"\n",
    ] {
        assert!(
            InstanceConfig::from_yaml_str(&sandbox_yaml(body)).is_err(),
            "{body}"
        );
    }
}

#[test]
fn invalid_node_selector_entries_are_rejected_naming_option_and_key() {
    for (body, key) in [
        ("  nodeSelector:\n    pool: sandbox nodes\n", "pool"),
        ("  nodeSelector:\n    \"-bad\": x\n", "-bad"),
        ("  nodeSelector:\n    \"a/b/c\": x\n", "a/b/c"),
        ("  nodeSelector:\n    \"\": x\n", ""),
        ("  nodeSelector:\n    pool: -x\n", "pool"),
    ] {
        let err = sandbox_error(body);
        assert!(err.contains("sandbox.nodeSelector"), "{body}: {err}");
        assert!(err.contains(&format!("{key:?}")), "{body}: {err}");
    }
    let long_value = "a".repeat(64);
    let err = sandbox_error(&format!("  nodeSelector:\n    pool: {long_value}\n"));
    assert!(err.contains("sandbox.nodeSelector"), "{err}");
}

#[test]
fn valid_node_selector_entries_are_accepted() {
    let value = "a".repeat(63);
    let yaml = sandbox_yaml(&format!(
        "  nodeSelector:\n    node-role.kubernetes.io/sandbox: \"\"\n    a_b.c-d: {value}\n    kubernetes.io/arch: arm64\n"
    ));
    assert!(InstanceConfig::from_yaml_str(&yaml).is_ok());
}

#[test]
fn invalid_tolerations_are_rejected_naming_the_option() {
    for body in [
        "  tolerations:\n    - key: a\n      operator: Exists\n      value: \"true\"\n",
        "  tolerations:\n    - operator: Equal\n      value: x\n",
        "  tolerations:\n    - key: a\n      tolerationSeconds: 60\n      effect: NoSchedule\n",
        "  tolerations:\n    - key: a\n      tolerationSeconds: 60\n",
        "  tolerations:\n    - key: \"bad key\"\n      operator: Exists\n",
    ] {
        let err = sandbox_error(body);
        assert!(err.contains("sandbox.tolerations"), "{body}: {err}");
    }
}

#[test]
fn toleration_operator_and_effect_names_match_their_serde_names() {
    for operator in [TolerationOperator::Equal, TolerationOperator::Exists] {
        assert_eq!(
            serde_json::to_value(operator).unwrap(),
            operator.as_str(),
            "{operator:?}"
        );
    }
    for effect in [
        TaintEffect::NoSchedule,
        TaintEffect::PreferNoSchedule,
        TaintEffect::NoExecute,
    ] {
        assert_eq!(
            serde_json::to_value(effect).unwrap(),
            effect.as_str(),
            "{effect:?}"
        );
    }
}

#[test]
fn unknown_toleration_effect_and_operator_are_rejected() {
    for body in [
        "  tolerations:\n    - key: a\n      effect: NoRun\n",
        "  tolerations:\n    - key: a\n      operator: In\n",
    ] {
        assert!(
            InstanceConfig::from_yaml_str(&sandbox_yaml(body)).is_err(),
            "{body}"
        );
    }
}

#[test]
fn valid_tolerations_are_accepted() {
    let yaml = sandbox_yaml(
        "  tolerations:\n    - operator: Exists\n    \
         - key: dark-factory.io/sandbox\n      operator: Exists\n      effect: NoSchedule\n    \
         - key: a\n      value: b\n      effect: NoExecute\n      tolerationSeconds: 60\n",
    );
    assert!(InstanceConfig::from_yaml_str(&yaml).is_ok());
}

// The chart owns the read-only data size limit and the chat keep-alive: the crate has no default
// for either, so a config without them is rejected.
#[test]
fn a_config_without_a_chart_owned_sandbox_key_is_rejected_naming_it() {
    for key in [
        "readOnlyDataSizeLimit",
        "gitNetworkTimeoutSeconds",
        "sharedDirSizeLimit",
        "sidecarDefaultResources",
    ] {
        let keys = SANDBOX_CHART_VALUES_YAML
            .split_inclusive('\n')
            .filter(|line| !line.contains(key))
            .collect::<String>();
        let yaml = format!(
            "{MINIMAL_CONFIG_WITHOUT_CHART_VALUES_YAML}{keys}runs:\n  chatKeepAliveSeconds: 1800\n"
        );
        let err = InstanceConfig::from_yaml_str(&yaml).unwrap_err();
        assert!(err.to_string().contains(&format!("sandbox.{key}")), "{err}");
    }
}

#[test]
fn a_git_network_timeout_of_zero_is_rejected_naming_the_option() {
    let yaml = MINIMAL_CONFIG_YAML.replace(
        "gitNetworkTimeoutSeconds: 1800",
        "gitNetworkTimeoutSeconds: 0",
    );
    let err = InstanceConfig::from_yaml_str(&yaml).unwrap_err();
    assert!(
        err.to_string().contains("sandbox.gitNetworkTimeoutSeconds"),
        "{err}"
    );
}

#[test]
fn a_config_without_the_chat_keep_alive_is_rejected_naming_the_option() {
    let without_runs =
        format!("{MINIMAL_CONFIG_WITHOUT_CHART_VALUES_YAML}{SANDBOX_CHART_VALUES_YAML}");
    let empty_runs = format!("{without_runs}runs:\n  maxConcurrent: 3\n");
    for (yaml, named) in [
        (without_runs, "`runs`"),
        (empty_runs, "`chatKeepAliveSeconds`"),
    ] {
        let err = InstanceConfig::from_yaml_str(&yaml).unwrap_err();
        assert!(err.to_string().contains(named), "{err}");
    }
}

#[test]
fn the_data_size_options_and_the_chat_keep_alive_are_read_from_yaml() {
    let cfg = InstanceConfig::from_yaml_str(MINIMAL_CONFIG_YAML).unwrap();
    assert_eq!(cfg.sandbox.provisioning.pvc_size, "20Gi");
    assert_eq!(cfg.sandbox.provisioning.read_only_data_size_limit, "10Gi");
    assert_eq!(cfg.runs.chat_keep_alive_seconds, 1800);
    assert_eq!(cfg.runs.keep_alive_seconds, 600);
    let yaml = format!(
        "{MINIMAL_CONFIG_WITHOUT_CHART_VALUES_YAML}  gitNetworkTimeoutSeconds: 1800\n  readOnlyDataSizeLimit: 500Mi\n  sharedDirSizeLimit: 1Gi\n  sidecarDefaultResources: {{}}\n  pvcSize: 1.5G\nruns:\n  chatKeepAliveSeconds: 0\n"
    );
    let cfg = InstanceConfig::from_yaml_str(&yaml).unwrap();
    assert_eq!(cfg.runs.chat_keep_alive_seconds, 0);
    assert_eq!(cfg.sandbox.provisioning.read_only_data_size_limit, "500Mi");
    assert_eq!(cfg.sandbox.provisioning.pvc_size, "1.5G");
}

#[test]
fn an_invalid_data_size_is_rejected_at_startup_naming_the_option() {
    for (option, value) in [
        ("readOnlyDataSizeLimit", "lots"),
        ("readOnlyDataSizeLimit", "\"0\""),
        ("readOnlyDataSizeLimit", "10GB"),
        ("pvcSize", "-1Gi"),
        ("pvcSize", "\"\""),
    ] {
        // The minimal configuration sets the limit itself: take it out where the case sets it.
        let base = MINIMAL_CONFIG_YAML.replace("  readOnlyDataSizeLimit: 10Gi\n", "");
        let limit = if option == "readOnlyDataSizeLimit" {
            ""
        } else {
            "  readOnlyDataSizeLimit: 10Gi\n"
        };
        let err = InstanceConfig::from_yaml_str(&format!("{base}{limit}  {option}: {value}\n"))
            .unwrap_err()
            .to_string();
        assert!(err.contains(&format!("`sandbox.{option}`")), "{err}");
    }
}

#[test]
fn an_invalid_shared_directory_limit_or_sidecar_default_is_rejected_naming_the_key() {
    for (line, replacement, named) in [
        (
            "sharedDirSizeLimit: 1Gi",
            "sharedDirSizeLimit: lots",
            "`sandbox.sharedDirSizeLimit`",
        ),
        (
            "sharedDirSizeLimit: 1Gi",
            "sharedDirSizeLimit: \"0\"",
            "`sandbox.sharedDirSizeLimit`",
        ),
        (
            "sidecarDefaultResources: {}",
            "sidecarDefaultResources: {limits: {memory: 1GB}}",
            "`sandbox.sidecarDefaultResources.limits`",
        ),
        (
            "sidecarDefaultResources: {}",
            "sidecarDefaultResources: {requests: {\"bad name\": \"1\"}}",
            "`sandbox.sidecarDefaultResources.requests`",
        ),
    ] {
        let yaml = MINIMAL_CONFIG_YAML.replace(line, replacement);
        assert_ne!(yaml, MINIMAL_CONFIG_YAML);
        let err = InstanceConfig::from_yaml_str(&yaml)
            .unwrap_err()
            .to_string();
        assert!(err.contains(named), "{replacement}: {err}");
    }
}

#[test]
fn the_shared_directory_limit_and_the_sidecar_defaults_are_read_from_yaml() {
    let yaml = MINIMAL_CONFIG_YAML.replace(
        "sidecarDefaultResources: {}",
        "sidecarDefaultResources: {requests: {cpu: 100m}, limits: {memory: 1Gi}}",
    );
    let provisioning = InstanceConfig::from_yaml_str(&yaml)
        .unwrap()
        .sandbox
        .provisioning;
    assert_eq!(provisioning.shared_dir_size_limit, "1Gi");
    let defaults = provisioning.sidecar_default_resources.unwrap();
    assert_eq!(defaults.requests["cpu"], "100m");
    assert_eq!(defaults.limits["memory"], "1Gi");
}

#[test]
fn invalid_resource_quantities_and_names_are_rejected_naming_map_and_entry() {
    for (map, name, quantity) in [
        ("limits", "memory", "4 GB"),
        ("limits", "memory", "-1"),
        ("requests", "cpu", "abc"),
        ("requests", "cpu", ""),
        ("limits", "memory", "1Gi2"),
        ("limits", "bad name", "1"),
        ("limits", "", "1"),
    ] {
        let err = sandbox_error(&format!(
            "  resources:\n    {map}:\n      \"{name}\": \"{quantity}\"\n"
        ));
        assert!(err.contains(&format!("sandbox.resources.{map}")), "{err}");
        assert!(err.contains(&format!("{name:?}")), "{err}");
    }
}

#[test]
fn valid_resource_quantities_are_accepted() {
    let yaml = sandbox_yaml(
        "  resources:\n    requests:\n      cpu: 250m\n      memory: 512Mi\n    limits:\n      \
         cpu: \"1.5\"\n      memory: 4Gi\n      ephemeral-storage: \"1e3\"\n      example.com/gpu: \"2\"\n      hugepages-2Mi: 100M\n",
    );
    assert!(InstanceConfig::from_yaml_str(&yaml).is_ok());
}

#[test]
fn sandbox_affinity_that_is_not_an_object_is_rejected() {
    for body in ["  affinity: []\n", "  affinity: yes-please\n"] {
        let err = sandbox_error(body);
        assert!(err.contains("sandbox.affinity"), "{body}: {err}");
    }
}

#[test]
fn data_key_defaults_to_id_1_and_xchacha20poly1305() {
    let cfg = InstanceConfig::from_yaml_str(VALID_FIXTURE).unwrap();
    assert_eq!(cfg.data_key.id.get(), 1);
    assert_eq!(
        cfg.data_key.algorithm,
        crate::sealed::Algorithm::XChaCha20Poly1305
    );
    assert!(cfg.data_key.discard_unreadable.is_empty());
}

#[test]
fn data_key_section_is_read() {
    let yaml = format!(
        "{VALID_FIXTURE}dataKey:\n  id: 2\n  algorithm: aes-256-gcm\n  discardUnreadable: [1]\n"
    );
    let cfg = InstanceConfig::from_yaml_str(&yaml).unwrap();
    assert_eq!(cfg.data_key.id.get(), 2);
    assert_eq!(cfg.data_key.algorithm, crate::sealed::Algorithm::Aes256Gcm);
    assert_eq!(cfg.data_key.discard_unreadable[0].get(), 1);
}

#[test]
fn unknown_data_key_algorithm_fails_naming_data_key() {
    let yaml = format!("{VALID_FIXTURE}dataKey:\n  algorithm: aes-128-cbc\n");
    let err = InstanceConfig::from_yaml_str(&yaml)
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("aes-128-cbc") || err.contains("algorithm"),
        "{err}"
    );
    assert!(err.contains("dataKey"), "{err}");
}

#[test]
fn data_key_id_0_fails_naming_data_key() {
    for body in ["  id: 0\n", "  discardUnreadable: [0]\n"] {
        let yaml = format!("{VALID_FIXTURE}dataKey:\n{body}");
        let err = InstanceConfig::from_yaml_str(&yaml)
            .unwrap_err()
            .to_string();
        assert!(err.contains("dataKey"), "{body}: {err}");
    }
}

const RECEIVER: &str =
    "webhookReceiver:\n  address: https://receiver.example.org:9443\n  id: df-prod\n";

const SECRET: &str = "    webhookSecret:\n      ref: k8s://wh/secret\n";

/// A config with an opted-in `github`, then the plugin lines `plugin_body` and `rest`.
fn opted_in(plugin_body: &str, rest: &str) -> Result<InstanceConfig, ConfigError> {
    InstanceConfig::from_yaml_str(&format!(
        "{VALID_FIXTURE}plugins:\n  github:\n    path: /g.wasm\n    webhookReceiver: true\n{plugin_body}{rest}"
    ))
}

#[test]
fn webhook_receiver_is_absent_and_plugins_are_not_opted_in_by_default() {
    let cfg = InstanceConfig::from_yaml_str(VALID_FIXTURE).unwrap();
    assert_eq!(cfg.webhook_receiver, None);
    assert!(!plugin("").unwrap().webhook_receiver);
}

#[test]
fn webhook_receiver_section_is_read_with_its_defaults() {
    let receiver = opted_in(SECRET, RECEIVER)
        .unwrap()
        .webhook_receiver
        .unwrap();
    assert_eq!(
        receiver.address.as_str(),
        "https://receiver.example.org:9443/"
    );
    assert_eq!(receiver.id, "df-prod");
    assert_eq!(receiver.public_url, None);
    assert_eq!(receiver.retention, SignedDuration::from_hours(168));
    assert_eq!(receiver.signing_key, None);
    assert_eq!(receiver.tls_ca(), None);
}

#[test]
fn webhook_receiver_section_takes_public_url_retention_signing_key_and_ca() {
    let section = format!(
        "{RECEIVER}  publicUrl: https://hooks.example.org\n  retention: 336h\n  signingKey:\n    ref: bao://kv/df/receiver-key\n  tls:\n    ca: /etc/df/ca.pem\n"
    );
    let receiver = opted_in(SECRET, &section)
        .unwrap()
        .webhook_receiver
        .unwrap();
    assert_eq!(
        receiver.public_url.as_ref().map(url::Url::as_str),
        Some("https://hooks.example.org/")
    );
    assert_eq!(receiver.retention, SignedDuration::from_hours(336));
    assert_eq!(
        receiver
            .signing_key
            .as_ref()
            .map(|key| key.reference.as_str()),
        Some("bao://kv/df/receiver-key")
    );
    assert_eq!(receiver.tls_ca(), Some(Path::new("/etc/df/ca.pem")));
}

#[test]
fn an_invalid_webhook_receiver_setting_is_rejected_naming_it() {
    let cases = [
        (
            "webhookReceiver:\n  address: http://r:9443\n  id: df\n".to_string(),
            "webhookReceiver.address",
        ),
        (
            "webhookReceiver:\n  address: https://r:9443\n  id: ''\n".to_string(),
            "webhookReceiver.id",
        ),
        (
            format!("{RECEIVER}  retention: 0s\n"),
            "webhookReceiver.retention",
        ),
    ];
    for (section, setting) in cases {
        let err = opted_in(SECRET, &section).unwrap_err().to_string();
        assert!(err.contains(setting), "{section}: {err}");
    }
}

#[test]
fn opt_in_without_a_secret_or_a_receiver_address_fails_naming_the_plugin_setting() {
    for (case, result) in [
        ("no secret", opted_in("", RECEIVER)),
        ("no receiver", opted_in(SECRET, "")),
    ] {
        let err = result.unwrap_err().to_string();
        assert!(
            err.contains("plugins.github.webhookReceiver"),
            "{case}: {err}"
        );
    }
}
