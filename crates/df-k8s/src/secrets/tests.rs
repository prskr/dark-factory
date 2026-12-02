use super::*;
use tower_test::mock;

type Handle = mock::Handle<http::Request<kube::client::Body>, http::Response<String>>;

fn r(s: &str) -> SecretRef {
    SecretRef::parse(s).unwrap()
}

fn store_in(namespace: &str) -> (K8sSecretStore, Handle) {
    let (mock_service, handle) = mock::pair();
    let store = K8sSecretStore::new(Client::new(mock_service, "default"), namespace, "df");
    (store, handle)
}

fn json_response(status: u16, body: String) -> http::Response<String> {
    http::Response::builder()
        .status(status)
        .header("Content-Type", "application/json")
        .body(body)
        .unwrap()
}

fn secret_with(entries: &[(&str, &str)]) -> Secret {
    let mut secret = Secret {
        data: Some(
            entries
                .iter()
                .map(|(k, v)| ((*k).to_string(), ByteString(v.as_bytes().to_vec())))
                .collect(),
        ),
        ..Default::default()
    };
    secret.metadata.resource_version = Some("42".into());
    secret
}

fn secret_response(key: &str, value: &str) -> http::Response<String> {
    json_response(
        200,
        serde_json::to_string(&secret_with(&[(key, value)])).unwrap(),
    )
}

fn created_response(key: &str, value: &str) -> http::Response<String> {
    let mut response = secret_response(key, value);
    *response.status_mut() = http::StatusCode::CREATED;
    response
}

fn status_body(code: u16, reason: &str) -> String {
    serde_json::json!({
        "kind": "Status", "apiVersion": "v1", "status": "Failure",
        "message": reason, "reason": reason, "code": code
    })
    .to_string()
}

fn not_found() -> http::Response<String> {
    json_response(404, status_body(404, "NotFound"))
}

fn webhook_ref() -> SecretRef {
    r("k8s://wh/secret")
}

fn spawn_create_if_absent(
    value: &'static str,
) -> (
    Handle,
    tokio::task::JoinHandle<Result<SecretString, SecretError>>,
) {
    let (store, handle) = store_in("ns");
    let task = tokio::spawn(async move {
        store
            .create_if_absent(&webhook_ref(), &SecretString::from(value))
            .await
    });
    (handle, task)
}

#[tokio::test]
async fn reference_in_the_instance_namespace_reads_the_key_and_rotation_is_seen() {
    let (store, mut handle) = store_in("dark-factory");
    let cred_ref = r("k8s://claude-secret/token");

    for value in ["initial-value", "rotated-value"] {
        let task = {
            let store = store.clone();
            let cred_ref = cred_ref.clone();
            tokio::spawn(async move { store.get(&cred_ref).await })
        };
        let (req, send) = handle.next_request().await.expect("received request");
        assert_eq!(
            req.uri().path(),
            "/api/v1/namespaces/dark-factory/secrets/claude-secret"
        );
        send.send_response(secret_response("token", value));
        let got = task.await.unwrap().expect("get succeeded");
        assert_eq!(got.expose_secret(), value);
        // Debug logging never shows the value.
        assert!(format!("{got:?}").contains("[REDACTED]"));
    }

    let missing = r("k8s://claude-secret/non-existent-key");
    let task = {
        let store = store.clone();
        let missing = missing.clone();
        tokio::spawn(async move { store.get(&missing).await })
    };
    let (_req, send) = handle.next_request().await.expect("received request");
    send.send_response(secret_response("token", "x"));
    assert_eq!(
        task.await.unwrap().unwrap_err(),
        SecretError::NotFound(missing)
    );
}

#[tokio::test]
async fn reading_a_secret_times_out_when_the_api_does_not_answer() {
    tokio::time::pause();
    let (mock_service, _handle) =
        mock::pair::<http::Request<kube::client::Body>, http::Response<String>>();
    let store = K8sSecretStore::new(Client::new(mock_service, "default"), "ns", "df");

    let err = store.get(&r("k8s://s/k")).await.unwrap_err();
    assert!(
        matches!(&err, SecretError::Backend(m) if m.contains("timeout")),
        "{err}"
    );
}

#[tokio::test]
async fn references_the_store_does_not_serve_fail_naming_the_reference_without_an_api_call() {
    let (store, mut handle) = store_in("ns");
    let long_key = format!("k8s://claude/{}", "k".repeat(254));
    for text in [
        long_key.as_str(),             // key over 253 characters
        "k8s://other-ns/claude/token", // third segment
        "bao://kv/forge#token",        // other scheme
        "k8s://Claude/token",          // upper-case Secret name
        "k8s://claude",                // no key
        "k8s://claude/token#field",    // field
    ] {
        let reference = r(text);
        let err = store.get(&reference).await.unwrap_err();
        assert!(
            matches!(&err, SecretError::InvalidReference { reference: got, .. } if *got == reference),
            "{text}: {err}"
        );
        assert!(err.to_string().contains(text), "{err}");
        for result in [
            store
                .create_if_absent(&reference, &SecretString::from("v"))
                .await
                .map(drop),
            store.replace(&reference, &SecretString::from("v")).await,
            store.delete(&reference).await,
        ] {
            assert!(matches!(result, Err(SecretError::InvalidReference { .. })));
        }
    }
    drop(store);
    assert!(handle.next_request().await.is_none(), "no API request");
}

#[tokio::test]
async fn check_applies_the_kubernetes_rules_without_an_api_call() {
    let (store, mut handle) = store_in("ns");
    store.check(&r("k8s://claude/token")).unwrap();
    for text in ["k8s://Claude/token", "k8s://a/b/c", "bao://kv/forge#token"] {
        let reference = r(text);
        let err = store.check(&reference).unwrap_err();
        assert!(
            matches!(&err, SecretError::InvalidReference { reference: got, .. } if *got == reference),
            "{text}: {err}"
        );
    }
    drop(store);
    assert!(handle.next_request().await.is_none(), "no API request");
}

#[tokio::test]
async fn create_if_absent_creates_a_missing_secret_with_the_given_value_and_labels() {
    let (mut handle, task) = spawn_create_if_absent("key-material");
    let (req, send) = handle.next_request().await.unwrap();
    assert_eq!(req.method(), http::Method::GET);
    send.send_response(not_found());

    let (req, send) = handle.next_request().await.unwrap();
    assert_eq!(req.method(), http::Method::POST);
    assert_eq!(req.uri().path(), "/api/v1/namespaces/ns/secrets");
    let body = req.into_body().collect_bytes().await.unwrap();
    let created: Secret = serde_json::from_slice(&body).unwrap();
    assert_eq!(created.metadata.name.as_deref(), Some("wh"));
    assert_eq!(
        created.metadata.labels,
        Some(BTreeMap::from([
            ("app.kubernetes.io/name".into(), "dark-factory".into()),
            ("app.kubernetes.io/managed-by".into(), "dark-factory".into()),
            ("app.kubernetes.io/instance".into(), "df".into()),
        ])),
        "exactly the three instance labels"
    );
    assert!(created.metadata.owner_references.is_none());
    assert_eq!(
        created.string_data.unwrap(),
        BTreeMap::from([("secret".to_string(), "key-material".to_string())])
    );
    send.send_response(created_response("secret", "key-material"));

    assert_eq!(task.await.unwrap().unwrap().expose_secret(), "key-material");
}

#[tokio::test]
async fn create_if_absent_returns_the_value_the_api_stored() {
    let (mut handle, task) = spawn_create_if_absent("mine");
    let (_req, send) = handle.next_request().await.unwrap();
    send.send_response(not_found());
    let (_req, send) = handle.next_request().await.unwrap();
    send.send_response(created_response("secret", "stored-by-the-api"));

    assert_eq!(
        task.await.unwrap().unwrap().expose_secret(),
        "stored-by-the-api"
    );
}

#[tokio::test]
async fn create_if_absent_returns_an_existing_value_without_writing() {
    let (mut handle, task) = spawn_create_if_absent("new");
    let (_req, send) = handle.next_request().await.unwrap();
    send.send_response(secret_response("secret", "old"));

    assert_eq!(task.await.unwrap().unwrap().expose_secret(), "old");
    assert!(handle.next_request().await.is_none(), "no further request");
}

#[tokio::test]
async fn create_if_absent_reads_again_when_create_conflicts() {
    let (mut handle, task) = spawn_create_if_absent("loser");
    let (_req, send) = handle.next_request().await.unwrap();
    send.send_response(not_found());
    let (req, send) = handle.next_request().await.unwrap();
    assert_eq!(req.method(), http::Method::POST);
    send.send_response(json_response(409, status_body(409, "AlreadyExists")));
    let (req, send) = handle.next_request().await.unwrap();
    assert_eq!(req.method(), http::Method::GET);
    send.send_response(secret_response("secret", "winner"));

    assert_eq!(task.await.unwrap().unwrap().expose_secret(), "winner");
}

#[tokio::test]
async fn create_if_absent_does_not_write_when_secret_lacks_the_key() {
    let (mut handle, task) = spawn_create_if_absent("new");
    let (_req, send) = handle.next_request().await.unwrap();
    send.send_response(secret_response("other", "x"));

    let err = task.await.unwrap().unwrap_err();
    assert_eq!(err, SecretError::NotFound(webhook_ref()));
    assert!(handle.next_request().await.is_none(), "no write");
}

#[tokio::test]
async fn create_if_absent_reports_forbidden_create_as_backend_error() {
    let (mut handle, task) = spawn_create_if_absent("new");
    let (_req, send) = handle.next_request().await.unwrap();
    send.send_response(not_found());
    let (_req, send) = handle.next_request().await.unwrap();
    send.send_response(json_response(403, status_body(403, "Forbidden")));

    let err = task.await.unwrap().unwrap_err();
    assert!(
        matches!(&err, SecretError::Backend(m) if m.contains("Forbidden")),
        "{err}"
    );
}

#[tokio::test]
async fn replace_writes_the_new_value_and_keeps_other_keys_and_the_resource_version() {
    let (store, mut handle) = store_in("ns");
    let task = tokio::spawn(async move {
        store
            .replace(&webhook_ref(), &SecretString::from("new"))
            .await
    });
    let (_req, send) = handle.next_request().await.unwrap();
    send.send_response(json_response(
        200,
        serde_json::to_string(&secret_with(&[("secret", "old"), ("other", "kept")])).unwrap(),
    ));

    let (req, send) = handle.next_request().await.unwrap();
    assert_eq!(req.method(), http::Method::PUT);
    assert_eq!(req.uri().path(), "/api/v1/namespaces/ns/secrets/wh");
    let body = req.into_body().collect_bytes().await.unwrap();
    let written: Secret = serde_json::from_slice(&body).unwrap();
    assert_eq!(written.metadata.resource_version.as_deref(), Some("42"));
    let data = written.data.unwrap();
    assert_eq!(data.get("secret").unwrap().0, b"new");
    assert_eq!(data.get("other").unwrap().0, b"kept");
    send.send_response(secret_response("secret", "new"));
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn replace_of_a_missing_secret_is_not_found_and_a_conflict_is_a_backend_error() {
    let (store, mut handle) = store_in("ns");
    let task = tokio::spawn(async move {
        let missing = store
            .replace(&webhook_ref(), &SecretString::from("n"))
            .await;
        let conflict = store
            .replace(&webhook_ref(), &SecretString::from("n"))
            .await;
        (missing, conflict)
    });
    let (_req, send) = handle.next_request().await.unwrap();
    send.send_response(not_found());
    let (_req, send) = handle.next_request().await.unwrap();
    send.send_response(secret_response("secret", "old"));
    let (_req, send) = handle.next_request().await.unwrap();
    send.send_response(json_response(409, status_body(409, "Conflict")));

    let (missing, conflict) = task.await.unwrap();
    assert!(matches!(missing, Err(SecretError::NotFound(_))));
    assert!(matches!(conflict, Err(SecretError::Backend(m)) if m.contains("Conflict")));
}

#[tokio::test]
async fn replace_of_a_missing_key_is_not_found_and_writes_nothing() {
    let (store, mut handle) = store_in("ns");
    let task = tokio::spawn(async move {
        store
            .replace(&r("k8s://grants/a"), &SecretString::from("n"))
            .await
    });
    let (_req, send) = handle.next_request().await.unwrap();
    send.send_response(secret_response("b", "kept"));

    assert_eq!(
        task.await.unwrap().unwrap_err(),
        SecretError::NotFound(r("k8s://grants/a"))
    );
    assert!(handle.next_request().await.is_none(), "no write");
}

fn spawn_delete(
    reference: &'static str,
) -> (Handle, tokio::task::JoinHandle<Result<(), SecretError>>) {
    let (store, handle) = store_in("ns");
    let task = tokio::spawn(async move { store.delete(&r(reference)).await });
    (handle, task)
}

#[tokio::test]
async fn delete_keeps_the_other_keys_of_the_secret() {
    let (mut handle, task) = spawn_delete("k8s://grants/a");
    let (_req, send) = handle.next_request().await.unwrap();
    send.send_response(json_response(
        200,
        serde_json::to_string(&secret_with(&[("a", "1"), ("b", "2")])).unwrap(),
    ));

    let (req, send) = handle.next_request().await.unwrap();
    assert_eq!(req.method(), http::Method::PUT);
    assert_eq!(req.uri().path(), "/api/v1/namespaces/ns/secrets/grants");
    let body = req.into_body().collect_bytes().await.unwrap();
    let written: Secret = serde_json::from_slice(&body).unwrap();
    assert_eq!(written.metadata.resource_version.as_deref(), Some("42"));
    let data = written.data.unwrap();
    assert_eq!(data.keys().collect::<Vec<_>>(), ["b"]);
    send.send_response(secret_response("b", "2"));
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn delete_of_the_last_key_deletes_the_secret_with_a_resource_version_precondition() {
    let (mut handle, task) = spawn_delete("k8s://grants/b");
    let (_req, send) = handle.next_request().await.unwrap();
    send.send_response(secret_response("b", "2"));

    let (req, send) = handle.next_request().await.unwrap();
    assert_eq!(req.method(), http::Method::DELETE);
    assert_eq!(req.uri().path(), "/api/v1/namespaces/ns/secrets/grants");
    let body = req.into_body().collect_bytes().await.unwrap();
    let options: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(options["preconditions"]["resourceVersion"], "42");
    send.send_response(json_response(200, status_body(200, "Deleted")));
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn delete_of_a_missing_secret_or_key_succeeds_without_a_write() {
    let (mut handle, task) = spawn_delete("k8s://grants/a");
    let (_req, send) = handle.next_request().await.unwrap();
    send.send_response(not_found());
    task.await.unwrap().unwrap();
    assert!(handle.next_request().await.is_none(), "no write");

    let (mut handle, task) = spawn_delete("k8s://grants/a");
    let (_req, send) = handle.next_request().await.unwrap();
    send.send_response(secret_response("b", "2"));
    task.await.unwrap().unwrap();
    assert!(handle.next_request().await.is_none(), "no write");
}

#[tokio::test]
async fn delete_with_a_conflicting_write_is_a_backend_error() {
    let (mut handle, task) = spawn_delete("k8s://grants/a");
    let (_req, send) = handle.next_request().await.unwrap();
    send.send_response(json_response(
        200,
        serde_json::to_string(&secret_with(&[("a", "1"), ("b", "2")])).unwrap(),
    ));
    let (_req, send) = handle.next_request().await.unwrap();
    send.send_response(json_response(409, status_body(409, "Conflict")));

    let err = task.await.unwrap().unwrap_err();
    assert!(
        matches!(&err, SecretError::Backend(m) if m.contains("Conflict")),
        "{err}"
    );
}
