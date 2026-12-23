//! Builds the secret stores of the instance: the Kubernetes store under `k8s`, each configured
//! plugin under its scheme, the read cache in front of them (ADR-0067).

use std::sync::Arc;
use std::time::Duration;

use anyhow::Context as _;
use df_core::{GeneratedSecrets, InstanceConfig, SecretStore, SecretStoreRouter, SecretStores};
use df_plugins::{PluginEngine, PluginSecretStore};

/// The stores of `cfg.secretStore`. `kubernetes` serves `k8s`; a plugin that does not load stops
/// startup, naming `secretStore.plugins.<name>`.
pub(crate) fn build(
    cfg: &InstanceConfig,
    engine: &PluginEngine,
    kubernetes: Arc<dyn SecretStore>,
) -> anyhow::Result<SecretStores> {
    let config = &cfg.secret_store;
    let mut router = SecretStoreRouter::new(kubernetes);
    for (name, plugin) in &config.plugins {
        let store = PluginSecretStore::load(engine, name, plugin).with_context(|| {
            format!(
                "cannot load `secretStore.plugins.{name}` from `{}`",
                plugin.path.display()
            )
        })?;
        router = router.with_store(&plugin.scheme, Arc::new(store));
    }
    let generated = GeneratedSecrets::from_config(config.generated_prefix.as_ref())
        .context("`secretStore.generatedPrefix` cannot hold generated secrets")?;
    Ok(SecretStores::new(
        router,
        Duration::from_secs(config.cache_ttl_seconds.into()),
        generated,
    ))
}

#[cfg(test)]
mod tests {
    use df_core::SecretRef;
    use df_core::testing::FakeSecretStore;
    use secrecy::ExposeSecret;
    use wiremock::matchers::path;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;

    const BASE: &str = "database: {host: pg, port: 5432, database: d, user: u, passwordFile: /p, schema: s, maxConnections: 4, migrate: {appRole: u, manageAppRole: false}}
runs: {chatKeepAliveSeconds: 1800}
sandbox: {namespace: sb, instanceNamespace: df, runtimeImage: r, issuerName: i, readOnlyDataSizeLimit: 10Gi, gitNetworkTimeoutSeconds: 1800, sharedDirSizeLimit: 1Gi, sidecarDefaultResources: {}}
";

    fn r(text: &str) -> SecretRef {
        SecretRef::parse(text).unwrap()
    }

    /// A configuration with the plugin `openbao` for scheme `bao`; `network.allowPlainHttp`, so
    /// that the mock backend may speak plain HTTP.
    fn config(component: &std::path::Path, base_url: &str) -> InstanceConfig {
        InstanceConfig::from_yaml_str(&format!(
            "{BASE}network: {{allowPlainHttp: true}}
secretStore:
  plugins:
    openbao:
      path: {}
      scheme: bao
      settings: {{base-url: '{base_url}'}}
",
            component.display()
        ))
        .unwrap()
    }

    fn engine() -> PluginEngine {
        PluginEngine::new().unwrap()
    }

    #[tokio::test]
    async fn without_a_section_only_the_kubernetes_store_answers() {
        let cfg = InstanceConfig::from_yaml_str(BASE).unwrap();
        let stores = build(&cfg, &engine(), Arc::new(FakeSecretStore::new())).unwrap();

        assert_eq!(stores.schemes(), ["k8s"]);
        stores.check(&r("k8s://claude/token")).unwrap();
        assert!(stores.check(&r("bao://a/b")).is_err());
    }

    #[tokio::test]
    async fn kubernetes_references_stay_with_the_kubernetes_store_next_to_a_plugin() {
        let server = MockServer::start().await;
        let k8s = FakeSecretStore::new();
        k8s.insert(&r("k8s://claude/token"), "from-kubernetes");
        let cfg = config(&crate::tests::test_secret_store_component(), &server.uri());
        let stores = build(&cfg, &engine(), Arc::new(k8s.clone())).unwrap();

        let kubernetes = stores.direct.get(&r("k8s://claude/token")).await.unwrap();
        assert_eq!(kubernetes.expose_secret(), "from-kubernetes");
        assert!(server.received_requests().await.unwrap().is_empty());

        let plugin = stores.direct.get(&r("bao://value/x")).await.unwrap();
        assert_eq!(plugin.expose_secret(), "x");
        assert_eq!(
            k8s.calls().len(),
            1,
            "the plugin's reference did not reach it"
        );
    }

    #[tokio::test]
    async fn plain_http_to_the_base_url_works_when_the_configuration_allows_it() {
        let server = MockServer::start().await;
        Mock::given(path("/"))
            .respond_with(ResponseTemplate::new(200))
            .mount(&server)
            .await;
        let cfg = config(&crate::tests::test_secret_store_component(), &server.uri());
        let stores = build(&cfg, &engine(), Arc::new(FakeSecretStore::new())).unwrap();
        let authority = server.address().to_string().replace(':', "_");

        let status = stores
            .direct
            .get(&r(&format!("bao://http/{authority}")))
            .await
            .unwrap();

        assert_eq!(status.expose_secret(), "200");
    }

    #[test]
    fn a_missing_component_file_stops_startup_naming_the_plugin() {
        let cfg = config(
            std::path::Path::new("/nonexistent/openbao.wasm"),
            "https://bao.example.org",
        );
        let error = build(&cfg, &engine(), Arc::new(FakeSecretStore::new()))
            .err()
            .expect("startup stops");
        let message = format!("{error:#}");
        assert!(
            message.contains("secretStore.plugins.openbao")
                && message.contains("/nonexistent/openbao.wasm"),
            "{message}"
        );
    }

    #[test]
    fn a_forge_component_as_secret_store_stops_startup_naming_the_missing_export() {
        let cfg = config(
            &crate::tests::forgejo_component(),
            "https://bao.example.org",
        );
        let error = build(&cfg, &engine(), Arc::new(FakeSecretStore::new()))
            .err()
            .expect("startup stops");
        let message = format!("{error:#}");
        assert!(
            message.contains("secretStore.plugins.openbao")
                && message.contains("darkfactory:secret-store/store@0.1.0"),
            "{message}"
        );
    }
}
