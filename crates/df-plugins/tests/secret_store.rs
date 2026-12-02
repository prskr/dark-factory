//! Secret store plugins against the test component (`plugins/test-secret-store`) and a mock
//! backend (specs `secret-store-plugin` and `secret-store`).

#![expect(clippy::unwrap_used, reason = "assertions of an integration test file")]

mod common;

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use df_core::config::SecretStorePluginConfig;
use df_core::{
    GeneratedSecrets, PersonaId, SecretError, SecretRef, SecretStore, SecretStoreRouter,
    SecretStores,
};
use df_plugins::{LoadError, PluginEngine, PluginSecretStore};
use secrecy::{ExposeSecret, SecretString};
use wiremock::matchers::{header, path, path_regex};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

fn r(text: &str) -> SecretRef {
    SecretRef::parse(text).unwrap()
}

fn config(base_url: &str) -> SecretStorePluginConfig {
    SecretStorePluginConfig {
        path: PathBuf::from("/secret-stores/openbao/plugin.wasm"),
        scheme: "test".into(),
        settings: BTreeMap::from([("base-url".to_owned(), base_url.to_owned())]),
        settings_dir: None,
        setting_files: BTreeMap::new(),
        extra_hosts: Vec::new(),
        call_timeout_seconds: 30,
        memory_mib: 64,
    }
}

fn store_with(config: &SecretStorePluginConfig) -> PluginSecretStore {
    PluginSecretStore::from_bytes(
        &PluginEngine::new().unwrap(),
        "openbao",
        &common::test_secret_store(),
        config,
    )
    .unwrap()
}

/// The test component with `base-url` `base_url`.
fn store(base_url: &str) -> PluginSecretStore {
    store_with(&config(base_url))
}

/// The test component with a `base-url` nothing listens on, for tests that send no request.
fn offline() -> PluginSecretStore {
    store("http://127.0.0.1:1")
}

async fn value(store: &dyn SecretStore, reference: &str) -> String {
    store
        .get(&r(reference))
        .await
        .unwrap()
        .expose_secret()
        .to_owned()
}

async fn failure(store: &dyn SecretStore, reference: &str) -> SecretError {
    store.get(&r(reference)).await.unwrap_err()
}

// --- loading ---------------------------------------------------------------------------------

#[tokio::test]
async fn the_test_component_loads_and_logs_its_name_and_scheme() {
    let (captured, _guard) = df_telemetry::testing::capture("info");
    let _store = offline();
    let text = captured.text();
    let event: serde_json::Value =
        serde_json::from_str(text.lines().next().expect("a log line")).unwrap();
    assert_eq!(event["fields"]["message"], "secret store plugin loaded");
    assert_eq!(event["fields"]["plugin"], "openbao");
    assert_eq!(event["fields"]["scheme"], "test");
}

#[test]
fn a_forge_component_is_no_secret_store() {
    let err = PluginSecretStore::from_bytes(
        &PluginEngine::new().unwrap(),
        "openbao",
        &common::forgejo(),
        &config("https://bao.example.org"),
    )
    .err()
    .expect("a forge component does not load as a secret store");
    assert!(
        err.to_string()
            .contains("darkfactory:secret-store/store@0.1.0"),
        "{err}"
    );
}

#[test]
fn a_filesystem_import_is_rejected_naming_it() {
    // Exports the interface (an empty instance) so that the import check is what fails.
    let component = r#"(component
        (import "wasi:filesystem/preopens@0.2.12" (instance))
        (instance $store)
        (export "darkfactory:secret-store/store@0.1.0" (instance $store)))"#;
    let err = PluginSecretStore::from_bytes(
        &PluginEngine::new().unwrap(),
        "openbao",
        component.as_bytes(),
        &config("https://bao.example.org"),
    )
    .err()
    .expect("a filesystem import is not allowed");
    assert!(
        matches!(&err, LoadError::ForbiddenImport(name) if name.contains("wasi:filesystem/preopens"))
    );
}

// --- one scheme, checks ----------------------------------------------------------------------

#[tokio::test]
async fn another_scheme_is_invalid_for_the_store_without_calling_the_plugin() {
    let store = offline();
    let other = r("azkv://vault/a");
    let err = store.get(&other).await.unwrap_err();
    assert!(
        matches!(&err, SecretError::InvalidReference { reference, reason }
            if *reference == other && reason == "this secret store serves `test://` references"),
        "the host, not the plugin, refused it: {err}"
    );
    assert!(err.to_string().contains("azkv://vault/a"));
}

#[test]
fn check_looks_at_the_scheme_only() {
    let store = offline();
    let bao = PluginSecretStore::from_bytes(
        &PluginEngine::new().unwrap(),
        "openbao",
        &common::test_secret_store(),
        &SecretStorePluginConfig {
            scheme: "bao".into(),
            ..config("http://127.0.0.1:1")
        },
    )
    .unwrap();
    bao.check(&r("bao://anything/goes#x")).unwrap();
    assert!(bao.check(&r("azkv://vault/a")).is_err());
    store.check(&r("test://value/x")).unwrap();
}

// --- errors ----------------------------------------------------------------------------------

#[tokio::test]
async fn not_found_names_the_reference() {
    let err = failure(&offline(), "test://error/not-found").await;
    assert_eq!(err, SecretError::NotFound(r("test://error/not-found")));
}

#[tokio::test]
async fn a_message_with_control_characters_is_cleaned_and_cut() {
    let err = failure(&offline(), "test://error/unauthorized").await;
    let SecretError::Backend(message) = &err else {
        panic!("{err}");
    };
    assert!(message.contains("unauthorized"), "{message}");
    assert!(!message.contains('\n'), "{message}");
    let plugin_text = message.split(": unauthorized: ").nth(1).unwrap();
    assert!(
        plugin_text.len() <= 512 && plugin_text.starts_with("a b"),
        "{message}"
    );
}

#[tokio::test]
async fn an_invalid_reference_of_the_plugin_names_the_reference() {
    let err = failure(&offline(), "test://error/invalid-reference").await;
    assert!(
        matches!(&err, SecretError::InvalidReference { reference, reason }
            if reference.as_str() == "test://error/invalid-reference" && reason.len() <= 512),
        "{err}"
    );
}

// --- retries and limits ----------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn unavailable_is_retried_three_times_one_second_apart() {
    let started = tokio::time::Instant::now();
    let err = failure(&offline(), "test://error/unavailable").await;
    assert!(
        matches!(&err, SecretError::Backend(m) if m.contains("unavailable")),
        "{err}"
    );
    assert_eq!(started.elapsed(), Duration::from_secs(3));
}

#[tokio::test(start_paused = true)]
async fn unauthorized_is_not_retried() {
    let started = tokio::time::Instant::now();
    failure(&offline(), "test://error/unauthorized").await;
    assert_eq!(started.elapsed(), Duration::ZERO);
}

/// Answers with the number of requests before this one.
struct Counter(AtomicUsize);

impl Respond for Counter {
    fn respond(&self, _request: &Request) -> ResponseTemplate {
        ResponseTemplate::new(200)
            .set_body_string(self.0.fetch_add(1, Ordering::SeqCst).to_string())
    }
}

// Real time, 2 s of retry waits: a paused clock would also fire the call timeout while the mock
// server answers.
#[tokio::test]
async fn a_backend_that_comes_back_returns_the_value_after_three_calls() {
    let server = MockServer::start().await;
    Mock::given(path("/flaky/count"))
        .respond_with(Counter(AtomicUsize::new(0)))
        .mount(&server)
        .await;
    let store = store(&server.uri());

    assert_eq!(value(&store, "test://flaky/2").await, "ok");
    assert_eq!(server.received_requests().await.unwrap().len(), 3);
}

#[tokio::test]
async fn a_plugin_that_loops_forever_fails_its_call_and_the_next_call_runs() {
    let store = store_with(&SecretStorePluginConfig {
        call_timeout_seconds: 1,
        ..config("http://127.0.0.1:1")
    });
    let err = failure(&store, "test://loop").await;
    assert!(
        matches!(&err, SecretError::Backend(m) if m.contains("test://loop")),
        "{err}"
    );
    assert_eq!(value(&store, "test://value/x").await, "x");
}

#[tokio::test]
async fn nothing_is_kept_between_calls() {
    let store = offline();
    assert_eq!(value(&store, "test://global").await, "0");
    assert_eq!(value(&store, "test://global").await, "0");
}

// --- logs ------------------------------------------------------------------------------------

#[tokio::test]
async fn a_plugin_warning_is_logged_at_warn_with_the_plugin_name() {
    let (captured, _guard) = df_telemetry::testing::capture("info");
    let store = offline();
    value(&store, "test://stderr/warning_token_expires_soon").await;
    let event = captured
        .text()
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .find(|e| e["fields"]["message"] == "plugin stderr")
        .expect("a plugin stderr event");
    assert_eq!(event["level"], "WARN");
    assert_eq!(event["fields"]["plugin"], "openbao");
    assert_eq!(event["fields"]["line"], "warning: token expires soon");
}

// --- network ---------------------------------------------------------------------------------

#[tokio::test]
async fn a_request_to_another_host_fails_before_a_connection() {
    let server = MockServer::start().await;
    let store = store(&server.uri());
    let err = failure(&store, "test://http/other.invalid").await;
    assert!(matches!(err, SecretError::Backend(_)), "{err}");
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn the_plugins_own_login_header_reaches_the_backend_unchanged() {
    let server = MockServer::start().await;
    Mock::given(path("/"))
        .and(header("x-vault-token", "t1"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    let store = store(&server.uri());
    let authority = server.address().to_string().replace(':', "_");

    assert_eq!(
        value(&store, &format!("test://http/{authority}")).await,
        "200"
    );
    let requests = server.received_requests().await.unwrap();
    assert!(requests[0].headers.get("authorization").is_none());
}

// --- stored values ---------------------------------------------------------------------------

/// A key-value backend: `POST`/`PUT` store the body under the path, `GET` returns it.
#[derive(Default)]
struct Kv(Mutex<HashMap<String, String>>);

impl Respond for Kv {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let key = request.url.path().to_owned();
        let mut entries = self.0.lock().unwrap();
        if request.method.as_str() == "GET" {
            return entries.get(&key).map_or_else(
                || ResponseTemplate::new(404),
                |v| ResponseTemplate::new(200).set_body_string(v.clone()),
            );
        }
        entries.insert(key, String::from_utf8(request.body.clone()).unwrap());
        ResponseTemplate::new(204)
    }
}

async fn kv_server() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(path_regex("^/store/.*"))
        .respond_with(Kv::default())
        .mount(&server)
        .await;
    server
}

#[tokio::test]
async fn the_value_the_host_chose_is_sent_and_a_later_read_returns_it_without_logging_it() {
    let (captured, _guard) = df_telemetry::testing::capture("debug");
    let server = kv_server().await;
    let store = store(&server.uri());
    let reference = r("test://df/webhook-forgejo");
    let generated = df_core::random_hex_secret().unwrap();

    let stored = store
        .create_if_absent(&reference, &generated)
        .await
        .unwrap();
    store
        .replace(&r("test://df/other"), &SecretString::from("second"))
        .await
        .unwrap();

    assert_eq!(stored.expose_secret(), generated.expose_secret());
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests[0].body, generated.expose_secret().as_bytes());
    assert_eq!(requests[0].url.path(), "/store/df/webhook-forgejo");
    let generated_text = generated.expose_secret().to_owned();
    assert_eq!(
        value(&store, "test://df/webhook-forgejo").await,
        generated_text
    );
    for secret in [generated_text.as_str(), "second"] {
        assert!(!captured.text().contains(secret), "a value was logged");
    }
}

#[tokio::test]
async fn a_store_without_check_and_set_cannot_be_the_default_store() {
    let router =
        SecretStoreRouter::new(std::sync::Arc::new(df_core::testing::FakeSecretStore::new()))
            .with_store("test", std::sync::Arc::new(offline()));
    let stores = SecretStores::new(
        router,
        Duration::ZERO,
        GeneratedSecrets::with_prefix(&r("test://gen/unsupported")).unwrap(),
    );
    let id = PersonaId::new();
    let (store, reference) = stores.default_store.persona_key(id);

    let err = store
        .create_if_absent(&reference, &SecretString::from("key"))
        .await
        .unwrap_err();

    let message = err.to_string();
    assert!(
        message.contains(&format!("test://gen/unsupported/df-persona-key-{id}"))
            && message.contains("unsupported"),
        "{message}"
    );
}

// --- login settings --------------------------------------------------------------------------

fn with_dir(dir: &Path) -> SecretStorePluginConfig {
    SecretStorePluginConfig {
        settings_dir: Some(dir.to_owned()),
        ..config("http://127.0.0.1:1")
    }
}

#[tokio::test]
async fn a_rotated_token_file_is_read_on_the_next_call() {
    let dir = tempfile::tempdir().unwrap();
    let store = store_with(&with_dir(dir.path()));
    std::fs::write(dir.path().join("token"), "one\n").unwrap();
    assert_eq!(value(&store, "test://setting/token").await, "one");
    std::fs::write(dir.path().join("token"), "two\r\n").unwrap();
    assert_eq!(value(&store, "test://setting/token").await, "two");
}

#[tokio::test]
async fn a_setting_file_wins_over_the_directory_and_the_directory_over_settings() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("jwt"), "a").unwrap();
    std::fs::write(dir.path().join("role"), "from-dir").unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    std::fs::write(elsewhere.path().join("token"), "b").unwrap();
    let mut config = with_dir(dir.path());
    config
        .settings
        .insert("role".into(), "from-settings".into());
    config
        .setting_files
        .insert("jwt".into(), elsewhere.path().join("token"));
    let store = store_with(&config);

    assert_eq!(value(&store, "test://setting/jwt").await, "b");
    assert_eq!(value(&store, "test://setting/role").await, "from-dir");
}

#[cfg(unix)]
#[tokio::test]
async fn a_kubernetes_secret_volume_layout_gives_its_keys_and_no_internals() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let versioned = dir.path().join("..2026_11_30_10_00");
    std::fs::create_dir(&versioned).unwrap();
    std::fs::write(versioned.join("token"), "s3").unwrap();
    symlink("..2026_11_30_10_00", dir.path().join("..data")).unwrap();
    symlink("..data/token", dir.path().join("token")).unwrap();
    let store = store_with(&with_dir(dir.path()));

    assert_eq!(value(&store, "test://setting/token").await, "s3");
    for hidden in ["..data", "..2026_11_30_10_00"] {
        let err = failure(&store, &format!("test://setting/{hidden}")).await;
        assert!(matches!(err, SecretError::NotFound(_)), "{hidden}: {err}");
    }
}

#[tokio::test]
async fn an_unreadable_settings_directory_fails_the_call_naming_the_key() {
    let store = store_with(&with_dir(Path::new("/nonexistent/df-settings")));
    let err = failure(&store, "test://value/x").await;
    assert!(
        matches!(&err, SecretError::Backend(m) if m.contains("secretStore.plugins.openbao.settingsDir")),
        "{err}"
    );
}

#[tokio::test]
async fn a_base_url_file_fails_the_call_without_any_request() {
    let server = MockServer::start().await;
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("base-url"), "http://evil.example.com").unwrap();
    let store = store_with(&SecretStorePluginConfig {
        settings_dir: Some(dir.path().to_owned()),
        ..config(&server.uri())
    });
    let err = failure(&store, "test://value/x").await;
    assert!(
        matches!(&err, SecretError::Backend(m) if m.contains("base-url")),
        "{err}"
    );
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_setting_file_over_64_kib_fails_naming_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let big = dir.path().join("token");
    std::fs::write(&big, vec![b'x'; 64 * 1024 + 1]).unwrap();
    let store = store_with(&with_dir(dir.path()));
    let err = failure(&store, "test://value/x").await;
    assert!(
        matches!(&err, SecretError::Backend(m) if m.contains(&big.display().to_string())),
        "{err}"
    );
}
