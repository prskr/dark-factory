//! The files `ConfigMap` of a run in the API calls of the provider (design D17).

use df_core::sidecar::{SidecarFile, SidecarFileEntry, SidecarSpec};

use super::lifecycle::{answer_quota_lists, existing_pod_json, policy_json};
use super::*;

fn spec_with_a_file() -> RunSandboxSpec {
    let mut spec = df1_run_spec(None);
    spec.sidecars = vec![SidecarSpec {
        files: vec![SidecarFileEntry {
            path: "dev/dex.yaml".to_string(),
            mount: "/etc/dex/config.yaml".to_string(),
            executable: false,
        }],
        ..SidecarSpec::new("dex", "img/dex")
    }];
    spec.sidecar_files = vec![SidecarFile {
        sidecar: "dex".to_string(),
        entry: 0,
        path: String::new(),
        bytes: b"issuer: x".to_vec(),
    }];
    spec
}

/// Provisions against a mock API that answers with `answers`; returns the result and each
/// request as `METHOD path` with its body.
async fn provision(
    answers: Vec<(u16, serde_json::Value)>,
) -> (Result<(), ProviderError>, Vec<(String, serde_json::Value)>) {
    let (provider, mut handle) = mock_provider(test_config());
    let spec = spec_with_a_file();
    let call = tokio::spawn(async move { provider.provision(&spec).await });
    answer_quota_lists(&mut handle, &[]).await;
    let mut requests = Vec::new();
    for (status, body) in answers {
        let (req, send) = handle.next_request().await.expect("API request");
        let line = format!("{} {}", req.method(), req.uri().path());
        let bytes = req.into_body().collect_bytes().await.unwrap();
        requests.push((line, serde_json::from_slice(&bytes).unwrap_or_default()));
        send_json(send, status, &body);
    }
    (call.await.unwrap(), requests)
}

#[tokio::test]
async fn the_config_map_is_created_after_the_pod_and_owned_by_it() {
    let (result, requests) = provision(vec![
        (201, policy_json()),
        (201, existing_pod_json()),
        (200, policy_json()),
        (
            201,
            serde_json::json!({"metadata": {"name": "run-df-1-1-files"}}),
        ),
    ])
    .await;
    result.unwrap();
    assert!(requests[1].0.ends_with("/pods"), "{requests:?}");
    let (line, map) = &requests[3];
    assert!(
        line.starts_with("POST ") && line.ends_with("/configmaps"),
        "{line}"
    );
    assert_eq!(map["metadata"]["name"], "run-df-1-1-files");
    assert_eq!(map["metadata"]["ownerReferences"][0]["uid"], "existing-uid");
}

#[tokio::test]
async fn a_second_attempt_keeps_the_pod_and_creates_the_config_map() {
    let exists = |what: &str| (409, status_body(409, what));
    let (result, requests) = provision(vec![
        exists("AlreadyExists"),
        exists("AlreadyExists"),
        (200, existing_pod_json()),
        (200, policy_json()),
        (201, serde_json::json!({})),
    ])
    .await;
    result.unwrap();
    assert!(requests[4].0.ends_with("/configmaps"), "{requests:?}");
}

#[tokio::test]
async fn an_existing_config_map_is_kept() {
    let (result, _) = provision(vec![
        (201, policy_json()),
        (201, existing_pod_json()),
        (200, policy_json()),
        (409, status_body(409, "AlreadyExists")),
    ])
    .await;
    result.unwrap();
}

/// `sandbox_exists` for a pending pod of the run that mounts the files `ConfigMap`, whose
/// lookup is answered with `status`.
async fn exists_with_config_map_answered(status: u16) -> bool {
    let (provider, mut handle) = mock_provider(test_config());
    let run_id = RunId::new();
    let call = tokio::spawn(async move { provider.sandbox_exists(run_id).await });
    let (_, send) = handle.next_request().await.expect("pod list");
    let pod = serde_json::json!({
        "metadata": { "name": "run-df-1-1" },
        "spec": {
            "containers": [],
            "volumes": [{"name": "files-0-0", "configMap": {"name": "run-df-1-1-files"}}],
        },
        "status": { "phase": "Pending" },
    });
    let list = serde_json::json!({"apiVersion": "v1", "metadata": {}, "items": [pod]});
    send_json(send, 200, &list);
    let (req, send) = handle.next_request().await.expect("ConfigMap lookup");
    assert!(
        req.uri().path().ends_with("/configmaps/run-df-1-1-files"),
        "{}",
        req.uri()
    );
    let body = if status == 200 {
        serde_json::json!({})
    } else {
        status_body(status, "NotFound")
    };
    send_json(send, status, &body);
    call.await.unwrap().unwrap()
}

#[tokio::test]
async fn a_pending_pod_without_its_config_map_is_not_a_complete_sandbox() {
    assert!(!exists_with_config_map_answered(404).await);
    assert!(exists_with_config_map_answered(200).await);
}
