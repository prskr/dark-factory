//! "Token not persisted" in the parts this crate owns: a mint logs neither the token, the JWT nor
//! the key, and only reads the secret store (`specs/credential-tokens`).

use std::collections::BTreeMap;

use df_core::config::{HostRoute, HostWithApiUrl};
use df_core::testing::FakeSecretStore;
use df_core::{ApiUrl, PluginConfig, SecretRef};
use jiff::{SignedDuration, Timestamp};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::jwt::tests::pkcs1_pem;
use super::*;

const TOKEN: &str = "ghs_marker_installation_token";

#[tokio::test]
async fn mint_logs_no_token_jwt_or_key_and_only_reads_the_secret_store() {
    let (captured, _guard) = df_telemetry::testing::capture("trace");
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/app"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"slug": "acme"})))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/app/installations/678/access_tokens"))
        .respond_with(ResponseTemplate::new(201).set_body_json(serde_json::json!({
            "token": TOKEN,
            "expires_at": (Timestamp::now() + SignedDuration::from_mins(60)).to_string(),
        })))
        .mount(&server)
        .await;
    let mut config = PluginConfig::new("/p.wasm");
    config.hosts = vec![HostRoute::WithApiUrl(HostWithApiUrl {
        host: "git.example.org".into(),
        api_url: server.uri(),
    })];
    let routes = RoutingTable::from_plugins_allowing_plain_http(&BTreeMap::from([(
        "github".to_owned(),
        config,
    )]))
    .unwrap();
    let key = pkcs1_pem();
    let secret_ref = SecretRef::parse("k8s://gh-app/private-key").unwrap();
    let secrets = FakeSecretStore::new();
    secrets.insert(&secret_ref, key.clone());
    let tokens = HostCredentialTokens::new(Arc::new(secrets.clone()), routes).unwrap();
    let credential = CredentialRef {
        id: CredentialRefId::new(),
        name: "gh-app".into(),
        kind: CredentialKind::GitHubApp {
            secret_ref: secret_ref.clone(),
            app_id: 12345,
            installation_id: 678,
            api_url: ApiUrl::parse(&server.uri()).unwrap(),
        },
    };

    let token = tokens.token(&credential).await.unwrap();

    assert_eq!(token.value.expose_secret(), TOKEN);
    let requests = server.received_requests().await.unwrap();
    let jwt = requests[0]
        .headers
        .get("authorization")
        .unwrap()
        .to_str()
        .unwrap()
        .trim_start_matches("Bearer ")
        .to_owned();
    let log = captured.text();
    assert!(!log.is_empty());
    let key_body = key.lines().nth(1).unwrap();
    for secret in [TOKEN, jwt.as_str(), key_body] {
        assert!(!log.contains(secret), "a secret reached the log");
    }
    assert_eq!(secrets.calls(), [secret_ref]);
    assert!(secrets.created().is_empty());
}
