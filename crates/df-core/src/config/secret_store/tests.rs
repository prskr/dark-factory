use crate::config::InstanceConfig;

const BASE: &str = r"
database:
  host: pg
  port: 5432
  database: d
  user: u
  passwordFile: /p
  schema: s
  maxConnections: 4
  migrate: {appRole: u, manageAppRole: false}
runs: {chatKeepAliveSeconds: 1800}
sandbox: {namespace: sb, instanceNamespace: df, runtimeImage: r, issuerName: i, readOnlyDataSizeLimit: 10Gi, gitNetworkTimeoutSeconds: 1800, sharedDirSizeLimit: 1Gi, sidecarDefaultResources: {}}
";

const OPENBAO: &str = "    openbao:
      path: /secret-stores/openbao/plugin.wasm
      scheme: bao
      settings: {base-url: 'https://bao.example.org'}
";

fn parse(section: &str) -> Result<InstanceConfig, String> {
    InstanceConfig::from_yaml_str(&format!("{BASE}{section}")).map_err(|e| e.to_string())
}

fn error(section: &str) -> String {
    parse(section).unwrap_err()
}

fn plugins(body: &str) -> String {
    format!("secretStore:\n  plugins:\n{body}")
}

#[test]
fn defaults_have_a_30_second_cache_no_prefix_and_no_plugins() {
    let config = parse("").unwrap().secret_store;
    assert_eq!(config.cache_ttl_seconds, 30);
    assert!(config.generated_prefix.is_none() && config.plugins.is_empty());
    let plugin = &parse(&plugins(OPENBAO)).unwrap().secret_store.plugins["openbao"];
    assert_eq!((plugin.call_timeout_seconds, plugin.memory_mib), (30, 64));
}

#[test]
fn unknown_keys_are_rejected() {
    assert!(parse("secretStore:\n  cacheTtl: 5\n").is_err());
    let section = plugins(&format!("{OPENBAO}      nope: 1\n"));
    assert!(parse(&section).is_err());
}

#[test]
fn the_scheme_of_the_built_in_store_is_rejected_naming_the_key() {
    let err = error(&plugins(&OPENBAO.replace("bao\n", "k8s\n")));
    assert!(err.contains("secretStore.plugins.openbao.scheme"), "{err}");
}

#[test]
fn a_scheme_used_twice_names_both_plugins_and_the_scheme() {
    let second = OPENBAO.replace("openbao", "other");
    let err = error(&plugins(&format!("{OPENBAO}{second}")));
    assert!(
        err.contains("openbao") && err.contains("other") && err.contains("`bao`"),
        "{err}"
    );
}

#[test]
fn a_prefix_needs_a_plugin_of_its_scheme_and_no_field() {
    for prefix in ["azkv://vault/df", "k8s://df/key", "bao://secret/df#value"] {
        let err = error(&format!(
            "secretStore:\n  generatedPrefix: {prefix}\n  plugins:\n{OPENBAO}"
        ));
        assert!(
            err.contains("secretStore.generatedPrefix"),
            "{prefix}: {err}"
        );
    }
    let ok = parse(&format!(
        "secretStore:\n  generatedPrefix: bao://secret/dark-factory\n  plugins:\n{OPENBAO}"
    ))
    .unwrap();
    assert_eq!(
        ok.secret_store.generated_prefix.unwrap().as_str(),
        "bao://secret/dark-factory"
    );
}

#[test]
fn a_prefix_over_512_bytes_is_rejected_naming_the_key_and_one_of_512_is_accepted() {
    let prefix = |len: usize| format!("bao://{}", "a".repeat(len - "bao://".len()));
    let section = |len: usize| {
        format!(
            "secretStore:\n  generatedPrefix: {}\n  plugins:\n{OPENBAO}",
            prefix(len)
        )
    };
    let err = error(&section(513));
    assert!(
        err.contains("secretStore.generatedPrefix") && err.contains("512"),
        "{err}"
    );
    parse(&section(512)).unwrap();
}

#[test]
fn a_missing_base_url_names_the_setting() {
    let err = error(&plugins(&OPENBAO.replace(
        "settings: {base-url: 'https://bao.example.org'}",
        "settings: {role: x}",
    )));
    assert!(
        err.contains("secretStore.plugins.openbao.settings.base-url"),
        "{err}"
    );
}

#[test]
fn a_plain_http_base_url_needs_a_cluster_internal_host_or_the_flag() {
    let with = |url: &str| plugins(&OPENBAO.replace("https://bao.example.org", url));
    let flagged = |url: &str| format!("network: {{allowPlainHttp: true}}\n{}", with(url));

    let err = error(&with("http://bao.dev:8200"));
    assert!(err.contains("settings.base-url"), "{err}");
    parse(&flagged("http://bao.dev:8200")).unwrap();

    for url in [
        "http://openbao.openbao.svc.cluster.local:8200",
        "http://openbao.openbao.svc:8200",
    ] {
        parse(&with(url)).unwrap();
    }
    for url in ["http://svc.example.org", "http://a.svc"] {
        assert!(error(&with(url)).contains("settings.base-url"), "{url}");
    }
    for url in [
        "https://user@bao.example.org",
        "https://bao.example.org/?x=1",
        "ftp://bao.example.org",
    ] {
        assert!(error(&with(url)).contains("settings.base-url"), "{url}");
    }
}

#[test]
fn limits_outside_their_range_are_rejected_naming_the_key() {
    let err = error("secretStore:\n  cacheTtlSeconds: 301\n");
    assert!(err.contains("secretStore.cacheTtlSeconds"), "{err}");
    parse("secretStore:\n  cacheTtlSeconds: 0\n").unwrap();
    for timeout in ["0", "301"] {
        let err = error(&plugins(&format!(
            "{OPENBAO}      callTimeoutSeconds: {timeout}\n"
        )));
        assert!(
            err.contains("secretStore.plugins.openbao.callTimeoutSeconds"),
            "{err}"
        );
    }
}
