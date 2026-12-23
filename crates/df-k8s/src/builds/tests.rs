//! Tests of the Kubernetes build provider against a mock API server.

use std::collections::BTreeMap;

use df_core::config::ImageBuildConfig;
use k8s_openapi::ByteString;
use k8s_openapi::api::core::v1::Secret;
use kube::Client;
use tower_test::mock;

use super::*;

/// A provider on a mock API server, without the pod reflector and the event watcher.
fn provider(client: Client) -> K8sBuildProvider {
    let (pod_store, _) = reflector::store();
    let (events_tx, _) = broadcast::channel(1);
    K8sBuildProvider {
        client,
        config: ImageBuildConfig {
            namespace: "df-builds".to_owned(),
            push_secret: "df-push".to_owned(),
            ..ImageBuildConfig::default()
        },
        instance: "df".to_owned(),
        pod_store,
        events_tx,
    }
}

fn json_response(status: u16, body: String) -> http::Response<String> {
    http::Response::builder()
        .status(status)
        .header("Content-Type", "application/json")
        .body(body)
        .unwrap()
}

fn secret_response(entries: &[(&str, &[u8])]) -> http::Response<String> {
    let secret = Secret {
        data: Some(
            entries
                .iter()
                .map(|(key, value)| ((*key).to_owned(), ByteString(value.to_vec())))
                .collect::<BTreeMap<_, _>>(),
        ),
        ..Default::default()
    };
    json_response(200, serde_json::to_string(&secret).unwrap())
}

fn not_found() -> http::Response<String> {
    json_response(
        404,
        serde_json::json!({
            "kind": "Status", "apiVersion": "v1", "status": "Failure",
            "message": "secrets \"df-push\" not found", "reason": "NotFound", "code": 404
        })
        .to_string(),
    )
}

/// Runs `push_credentials` against the mock and answers the one request it makes.
async fn read_push_credentials(
    provider: &K8sBuildProvider,
    handle: &mut mock::Handle<http::Request<kube::client::Body>, http::Response<String>>,
    response: http::Response<String>,
) -> Result<Option<Vec<u8>>, ProviderError> {
    let read = tokio::spawn({
        let provider = provider.clone();
        async move { provider.push_credentials().await }
    });
    let (req, send) = handle.next_request().await.expect("received request");
    assert_eq!(
        req.uri().path(),
        "/api/v1/namespaces/df-builds/secrets/df-push"
    );
    send.send_response(response);
    read.await.unwrap()
}

#[tokio::test]
async fn push_credentials_reads_the_dockerconfigjson_key_of_the_push_secret() {
    let (mock_service, mut handle) = mock::pair();
    let provider = provider(Client::new(mock_service, "default"));
    let config_json = br#"{"auths":{"registry.example.org":{"auth":"dXNlcjpwYXNz"}}}"#;

    let read = read_push_credentials(
        &provider,
        &mut handle,
        secret_response(&[(".dockerconfigjson", config_json)]),
    )
    .await
    .unwrap();

    assert_eq!(read, Some(config_json.to_vec()));
}

#[tokio::test]
async fn push_credentials_is_none_when_the_push_secret_does_not_exist() {
    let (mock_service, mut handle) = mock::pair();
    let provider = provider(Client::new(mock_service, "default"));

    let read = read_push_credentials(&provider, &mut handle, not_found())
        .await
        .unwrap();

    assert_eq!(read, None);
}

#[tokio::test]
async fn push_credentials_is_none_when_the_secret_has_no_dockerconfigjson_key() {
    let (mock_service, mut handle) = mock::pair();
    let provider = provider(Client::new(mock_service, "default"));

    let read = read_push_credentials(
        &provider,
        &mut handle,
        secret_response(&[("other-key", b"value")]),
    )
    .await
    .unwrap();

    assert_eq!(read, None);
}
