//! The `OpenBao` plugin against a mock of its KV version 2 API (spec `secret-store-plugin`,
//! requirements "`OpenBao` example plugin ...").

#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "assertions and request bodies of an integration test file"
)]

mod common;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use df_core::config::SecretStorePluginConfig;
use df_core::{SecretError, SecretRef, SecretStore};
use df_plugins::{PluginEngine, PluginSecretStore};
use secrecy::{ExposeSecret, SecretString};
use serde_json::{Map, Value, json};
use wiremock::matchers::any;
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

const TOKEN: &str = "s.root";
const LOGIN_TOKEN: &str = "s.from-login";

/// One stored version: its fields, and whether it was destroyed.
#[derive(Clone, Default)]
struct Version {
    fields: Map<String, Value>,
    destroyed: bool,
}

/// What another writer does to the stored secrets.
type OtherWriter = Box<dyn FnOnce(&mut BTreeMap<String, Vec<Version>>) + Send>;

#[derive(Default)]
struct State {
    secrets: BTreeMap<String, Vec<Version>>,
    /// `(path, cas, data)` of every write that succeeded.
    writes: Vec<(String, u64, Value)>,
    destroys: Vec<(String, Vec<u64>)>,
    /// Every request as `METHOD path`.
    requests: Vec<String>,
    logins: Vec<Value>,
    /// Writes without `options.cas`: a bug of the plugin.
    writes_without_cas: usize,
    /// The token requests must carry.
    token: String,
    /// Runs before the next write, as another writer would.
    before_write: Option<OtherWriter>,
}

/// A stateful KV version 2 mock with check-and-set.
#[derive(Clone)]
struct Bao(Arc<Mutex<State>>);

impl Bao {
    fn new(token: &str) -> Self {
        Self(Arc::new(Mutex::new(State {
            token: token.to_owned(),
            ..State::default()
        })))
    }

    fn seed(&self, path: &str, versions: &[Value]) {
        let versions = versions
            .iter()
            .map(|fields| Version {
                fields: fields.as_object().unwrap().clone(),
                destroyed: false,
            })
            .collect();
        self.0
            .lock()
            .unwrap()
            .secrets
            .insert(path.to_owned(), versions);
    }

    fn state<T>(&self, read: impl FnOnce(&mut State) -> T) -> T {
        read(&mut self.0.lock().unwrap())
    }

    /// The latest version of `path` as `(version number, fields)`.
    fn latest(&self, path: &str) -> (usize, Value) {
        self.state(|s| {
            let versions = s.secrets.get(path).unwrap();
            (
                versions.len(),
                Value::Object(versions.last().unwrap().fields.clone()),
            )
        })
    }

    fn inject_before_next_write(
        &self,
        other_writer: impl FnOnce(&mut BTreeMap<String, Vec<Version>>) + Send + 'static,
    ) {
        self.state(|s| s.before_write = Some(Box::new(other_writer)));
    }
}

impl Respond for Bao {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let mut state = self.0.lock().unwrap();
        let path = request.url.path().to_owned();
        state.requests.push(format!("{} {path}", request.method));
        let body: Value = serde_json::from_slice(&request.body).unwrap_or(Value::Null);

        if path.ends_with("/login") {
            state.logins.push(body);
            return ResponseTemplate::new(200)
                .set_body_json(json!({"auth": {"client_token": LOGIN_TOKEN}}));
        }
        let token = request
            .headers
            .get("x-vault-token")
            .map(|v| v.to_str().unwrap().to_owned());
        if token.as_deref() != Some(state.token.as_str()) {
            return ResponseTemplate::new(403)
                .set_body_json(json!({"errors": ["permission denied"]}));
        }
        if let Some(secret) = path.strip_prefix("/v1/secret/data/") {
            return match request.method.as_str() {
                "GET" => read(&state, secret),
                _ => write(&mut state, secret, &body),
            };
        }
        if let Some(secret) = path.strip_prefix("/v1/secret/destroy/") {
            let versions: Vec<u64> = body["versions"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_u64().unwrap())
                .collect();
            for number in &versions {
                if let Some(v) = state
                    .secrets
                    .get_mut(secret)
                    .and_then(|vs| vs.get_mut(usize::try_from(*number).unwrap() - 1))
                {
                    v.destroyed = true;
                }
            }
            state.destroys.push((secret.to_owned(), versions));
            return ResponseTemplate::new(204);
        }
        ResponseTemplate::new(404)
    }
}

fn read(state: &State, secret: &str) -> ResponseTemplate {
    let Some(latest) = state
        .secrets
        .get(secret)
        .and_then(|v| v.last().map(|l| (v.len(), l)))
    else {
        return ResponseTemplate::new(404).set_body_json(json!({"errors": []}));
    };
    let (number, version) = latest;
    let body = json!({"data": {
        "data": if version.destroyed { Value::Null } else { Value::Object(version.fields.clone()) },
        "metadata": {"version": number, "destroyed": version.destroyed},
    }});
    ResponseTemplate::new(if version.destroyed { 404 } else { 200 }).set_body_json(body)
}

fn write(state: &mut State, secret: &str, body: &Value) -> ResponseTemplate {
    if let Some(other_writer) = state.before_write.take() {
        other_writer(&mut state.secrets);
    }
    let Some(cas) = body["options"]["cas"].as_u64() else {
        state.writes_without_cas += 1;
        return ResponseTemplate::new(400).set_body_json(json!({"errors": ["cas required"]}));
    };
    let versions = state.secrets.entry(secret.to_owned()).or_default();
    if cas != versions.len() as u64 {
        return ResponseTemplate::new(400).set_body_json(
            json!({"errors": ["check-and-set parameter did not match the current version"]}),
        );
    }
    versions.push(Version {
        fields: body["data"].as_object().unwrap().clone(),
        destroyed: false,
    });
    let number = versions.len();
    state
        .writes
        .push((secret.to_owned(), cas, body["data"].clone()));
    ResponseTemplate::new(200).set_body_json(json!({"data": {"version": number}}))
}

struct Fixture {
    store: PluginSecretStore,
    bao: Bao,
    server: MockServer,
}

fn config(base_url: &str, settings: &[(&str, &str)]) -> SecretStorePluginConfig {
    let mut all: BTreeMap<String, String> = settings
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    all.insert("base-url".into(), base_url.to_owned());
    SecretStorePluginConfig {
        path: PathBuf::from("/secret-stores/openbao/plugin.wasm"),
        scheme: "bao".into(),
        settings: all,
        settings_dir: None,
        setting_files: BTreeMap::new(),
        extra_hosts: Vec::new(),
        call_timeout_seconds: 30,
        memory_mib: 64,
    }
}

async fn fixture_with(settings: &[(&str, &str)]) -> Fixture {
    let bao = Bao::new(TOKEN);
    let server = MockServer::start().await;
    Mock::given(any())
        .respond_with(bao.clone())
        .mount(&server)
        .await;
    let store = PluginSecretStore::from_bytes(
        &PluginEngine::new().unwrap(),
        "openbao",
        &common::openbao(),
        &config(&server.uri(), settings),
    )
    .unwrap();
    Fixture { store, bao, server }
}

async fn fixture() -> Fixture {
    fixture_with(&[("auth-method", "token"), ("token", TOKEN)]).await
}

fn r(text: &str) -> SecretRef {
    SecretRef::parse(text).unwrap()
}

impl Fixture {
    async fn get(&self, reference: &str) -> Result<String, SecretError> {
        self.store
            .get(&r(reference))
            .await
            .map(|v| v.expose_secret().to_owned())
    }

    async fn create(&self, reference: &str, value: &str) -> Result<String, SecretError> {
        self.store
            .create_if_absent(&r(reference), &SecretString::from(value))
            .await
            .map(|v| v.expose_secret().to_owned())
    }

    async fn replace(&self, reference: &str, value: &str) -> Result<(), SecretError> {
        self.store
            .replace(&r(reference), &SecretString::from(value))
            .await
    }

    /// Nothing the plugin sent was a write without check-and-set.
    fn assert_only_check_and_set_writes(&self) {
        assert_eq!(self.bao.state(|s| s.writes_without_cas), 0);
    }
}

// --- reads and login ---------------------------------------------------------------------------

#[tokio::test]
async fn a_field_is_read_from_the_secret_and_value_is_the_default_field() {
    let f = fixture().await;
    f.bao
        .seed("forge/github", &[json!({"token": "t", "user": "u"})]);
    f.bao.seed("df/webhook-forgejo", &[json!({"value": "w"})]);

    assert_eq!(f.get("bao://secret/forge/github#token").await.unwrap(), "t");
    assert_eq!(f.get("bao://secret/df/webhook-forgejo").await.unwrap(), "w");
    assert!(matches!(
        f.get("bao://secret/forge/github#nope").await,
        Err(SecretError::NotFound(_))
    ));
    assert!(matches!(
        f.get("bao://secret/forge/missing").await,
        Err(SecretError::NotFound(_))
    ));
}

#[tokio::test]
async fn a_reference_with_only_the_mount_is_invalid_and_sends_no_request() {
    let f = fixture().await;
    let err = f.get("bao://secret").await.unwrap_err();
    assert!(matches!(err, SecretError::InvalidReference { .. }), "{err}");
    assert!(f.server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_token_login_sends_the_token_and_no_login_request() {
    let f = fixture().await;
    f.bao.seed("df/a", &[json!({"value": "x"})]);
    f.get("bao://secret/df/a").await.unwrap();
    assert_eq!(
        f.bao.state(|s| s.requests.clone()),
        ["GET /v1/secret/data/df/a"]
    );
    assert!(f.bao.state(|s| s.logins.is_empty()));
}

/// The `X-Vault-Namespace` header of every request the server received.
async fn namespace_headers(server: &MockServer) -> Vec<Option<String>> {
    server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .map(|r| {
            r.headers
                .get("x-vault-namespace")
                .map(|v| v.to_str().unwrap().to_owned())
        })
        .collect()
}

#[tokio::test]
async fn the_namespace_setting_is_sent_on_the_login_and_the_read_and_without_it_no_header_is_sent()
{
    let f = fixture_with(&[
        ("auth-method", "kubernetes"),
        ("role", "dark-factory"),
        ("jwt", "j"),
        ("namespace", "team-a"),
    ])
    .await;
    f.bao.state(|s| s.token = LOGIN_TOKEN.to_owned());
    f.bao.seed("df/a", &[json!({"value": "x"})]);
    f.get("bao://secret/df/a").await.unwrap();
    assert_eq!(
        namespace_headers(&f.server).await,
        [Some("team-a".to_owned()), Some("team-a".to_owned())]
    );

    let plain = fixture().await;
    plain.bao.seed("df/a", &[json!({"value": "x"})]);
    plain.get("bao://secret/df/a").await.unwrap();
    assert_eq!(namespace_headers(&plain.server).await, [None]);
}

#[tokio::test]
async fn the_kubernetes_login_sends_role_and_jwt_and_reads_with_the_returned_token() {
    let f = fixture_with(&[
        ("auth-method", "kubernetes"),
        ("role", "dark-factory"),
        ("jwt", "service-account-token"),
    ])
    .await;
    f.bao.state(|s| s.token = LOGIN_TOKEN.to_owned());
    f.bao.seed("df/a", &[json!({"value": "x"})]);

    assert_eq!(f.get("bao://secret/df/a").await.unwrap(), "x");

    assert_eq!(
        f.bao.state(|s| s.logins.clone()),
        [json!({"role": "dark-factory", "jwt": "service-account-token"})]
    );
    assert_eq!(
        f.bao.state(|s| s.requests.clone()),
        ["POST /v1/auth/kubernetes/login", "GET /v1/secret/data/df/a"]
    );
}

#[tokio::test]
async fn login_settings_that_are_missing_or_unknown_fail_as_config_without_a_request() {
    for (settings, setting) in [
        (vec![("auth-method", "kubernetes"), ("role", "r")], "jwt"),
        (vec![("auth-method", "approle")], "auth-method"),
    ] {
        let f = fixture_with(&settings).await;
        let err = f.get("bao://secret/df/a").await.unwrap_err();
        let SecretError::Backend(message) = &err else {
            panic!("{err}");
        };
        assert!(
            message.contains("config") && message.contains(&format!("`{setting}`")),
            "{message}"
        );
        assert!(f.server.received_requests().await.unwrap().is_empty());
    }
}

#[tokio::test]
async fn a_base_url_with_a_path_fails_the_call_as_config_without_a_request() {
    let server = MockServer::start().await;
    let store = PluginSecretStore::from_bytes(
        &PluginEngine::new().unwrap(),
        "openbao",
        &common::openbao(),
        &config(
            &format!("{}/vault", server.uri()),
            &[("auth-method", "token"), ("token", TOKEN)],
        ),
    )
    .unwrap();
    let err = store.get(&r("bao://secret/df/a")).await.unwrap_err();
    let message = err.to_string();
    assert!(
        message.contains("config") && message.contains("base-url"),
        "{message}"
    );
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_denied_token_is_unauthorized_and_leaks_nothing() {
    let f = fixture_with(&[("auth-method", "token"), ("token", "s.wrong")]).await;
    let err = f.get("bao://secret/df/a").await.unwrap_err();
    let message = err.to_string();
    assert!(message.contains("unauthorized"), "{message}");
    assert!(!message.contains("s.wrong"), "{message}");
}

// --- writes ------------------------------------------------------------------------------------

#[tokio::test]
async fn create_writes_a_missing_secret_with_check_and_set_zero() {
    let f = fixture().await;
    assert_eq!(f.create("bao://secret/df/a", "v1").await.unwrap(), "v1");
    assert_eq!(
        f.bao.state(|s| s.writes.clone()),
        [("df/a".into(), 0, json!({"value": "v1"}))]
    );
    f.assert_only_check_and_set_writes();
}

#[tokio::test]
async fn a_lost_create_race_returns_the_value_the_other_writer_stored() {
    let f = fixture().await;
    f.bao.seed("df/a", &[json!({"value": "theirs"})]);
    assert_eq!(
        f.create("bao://secret/df/a", "mine").await.unwrap(),
        "theirs"
    );
    assert!(f.bao.state(|s| s.writes.is_empty()));
    f.assert_only_check_and_set_writes();
}

#[tokio::test]
async fn create_on_a_secret_with_other_fields_but_not_this_one_is_not_found_and_writes_nothing() {
    let f = fixture().await;
    f.bao.seed("grants", &[json!({"a": "1"})]);
    let err = f.create("bao://secret/grants#b", "2").await.unwrap_err();
    assert!(matches!(err, SecretError::NotFound(_)), "{err}");
    assert_eq!(f.bao.latest("grants"), (1, json!({"a": "1"})));
}

#[tokio::test]
async fn create_after_the_last_field_was_deleted_writes_against_the_empty_version() {
    let f = fixture().await;
    f.bao.seed("grants", &[json!({"b": "old"}), json!({})]);
    assert_eq!(
        f.create("bao://secret/grants#b", "new").await.unwrap(),
        "new"
    );
    assert_eq!(
        f.bao.state(|s| s.writes.clone()),
        [("grants".into(), 2, json!({"b": "new"}))]
    );
    f.assert_only_check_and_set_writes();
}

#[tokio::test]
async fn replace_keeps_the_other_fields_and_uses_the_version_it_read() {
    let f = fixture().await;
    f.bao.seed("grants", &[json!({"a": "old", "b": "kept"})]);
    f.replace("bao://secret/grants#a", "new").await.unwrap();
    assert_eq!(
        f.bao.state(|s| s.writes.clone()),
        [("grants".into(), 1, json!({"a": "new", "b": "kept"}))]
    );
}

#[tokio::test]
async fn replace_of_a_missing_field_or_secret_is_not_found() {
    let f = fixture().await;
    f.bao.seed("grants", &[json!({"a": "1"})]);
    for reference in ["bao://secret/grants#b", "bao://secret/other#a"] {
        let err = f.replace(reference, "x").await.unwrap_err();
        assert!(
            matches!(err, SecretError::NotFound(_)),
            "{reference}: {err}"
        );
    }
    assert!(f.bao.state(|s| s.writes.is_empty()));
}

#[tokio::test]
async fn deleting_the_last_field_writes_an_empty_version_destroys_the_old_ones_and_keeps_the_metadata()
 {
    let f = fixture().await;
    f.bao.seed(
        "grants",
        &[json!({"b": "1"}), json!({"b": "2"}), json!({"b": "3"})],
    );

    f.store.delete(&r("bao://secret/grants#b")).await.unwrap();

    assert_eq!(
        f.bao.state(|s| s.writes.clone()),
        [("grants".into(), 3, json!({}))]
    );
    assert_eq!(
        f.bao.state(|s| s.destroys.clone()),
        [("grants".into(), vec![1, 2, 3])]
    );
    assert!(
        f.bao
            .state(|s| s.requests.iter().all(|r| !r.starts_with("DELETE"))),
        "the metadata is never removed"
    );
    let err = f.get("bao://secret/grants#b").await.unwrap_err();
    assert!(matches!(err, SecretError::NotFound(_)), "{err}");
    f.assert_only_check_and_set_writes();
}

#[tokio::test]
async fn a_write_by_another_writer_during_a_delete_is_kept() {
    let f = fixture().await;
    f.bao.seed(
        "grants",
        &[json!({"b": "1"}), json!({"b": "2"}), json!({"b": "3"})],
    );
    f.bao.inject_before_next_write(|secrets| {
        secrets.get_mut("grants").unwrap().push(Version {
            fields: json!({"b": "3", "c": "mine"}).as_object().unwrap().clone(),
            destroyed: false,
        });
    });

    f.store.delete(&r("bao://secret/grants#b")).await.unwrap();

    assert_eq!(f.bao.latest("grants"), (5, json!({"c": "mine"})));
    assert_eq!(
        f.bao.state(|s| s.writes.clone()),
        [("grants".into(), 4, json!({"c": "mine"}))]
    );
    assert_eq!(
        f.bao.state(|s| s.destroys.clone()),
        [("grants".into(), vec![1, 2, 3, 4])]
    );
}

#[tokio::test]
async fn deleting_one_of_several_fields_writes_the_others_back_and_a_missing_secret_is_fine() {
    let f = fixture().await;
    f.bao.seed("grants", &[json!({"a": "1", "b": "2"})]);
    f.store.delete(&r("bao://secret/grants#a")).await.unwrap();
    assert_eq!(f.bao.latest("grants"), (2, json!({"b": "2"})));

    f.store.delete(&r("bao://secret/nothing#a")).await.unwrap();
    f.store.delete(&r("bao://secret/grants#zzz")).await.unwrap();
    assert_eq!(f.bao.state(|s| s.writes.len()), 1);
    f.assert_only_check_and_set_writes();
}
