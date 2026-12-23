//! Reading the log of a sidecar from the run's pod.

use df_core::seams::SidecarState;
use futures::TryStreamExt as _;
use serde_json::{Value, json};
use uuid::Uuid;

use super::*;

/// A pod list with one pod of the run whose init container `postgres` has `state`.
fn pod_list(state: &Value) -> Value {
    json!({"apiVersion": "v1", "kind": "PodList", "metadata": {}, "items": [{
        "metadata": {"name": "run-df-1-1"},
        "spec": {"containers": [{"name": "agent"}], "initContainers": [{"name": "postgres"}]},
        "status": {"initContainerStatuses": [{
            "name": "postgres", "image": "i", "imageID": "", "ready": false,
            "restartCount": 2, "state": state,
        }]},
    }]})
}

/// Reads the log of `sidecar`; the API answers the pod list and then, if asked, the log.
async fn read(
    sidecar: &'static str,
    state: Value,
    log: (u16, &'static str),
) -> (Result<SidecarLog, ProviderError>, Option<String>) {
    let run_id = RunId::from_uuid(Uuid::from_u128(7));
    let (provider, mut handle) = mock_provider(test_config());
    let call = tokio::spawn(async move { provider.sidecar_logs(run_id, sidecar).await });
    let (_, send) = handle.next_request().await.expect("pod list");
    send_json(send, 200, &pod_list(&state));
    let mut query = None;
    if let Some((req, send)) = handle.next_request().await {
        assert!(req.uri().path().ends_with("/pods/run-df-1-1/log"));
        query = req.uri().query().map(str::to_string);
        send.send_response(
            http::Response::builder()
                .status(log.0)
                .body(log.1.to_string())
                .unwrap(),
        );
    }
    (call.await.unwrap(), query)
}

#[tokio::test]
async fn the_log_comes_with_the_state_and_restart_count_of_the_sidecar() {
    let waiting = json!({"waiting": {"reason": "CrashLoopBackOff"}});
    let (log, query) = read("postgres", waiting, (200, "one\ntwo\n")).await;
    let log = log.unwrap();
    assert_eq!(log.state, SidecarState::Waiting("CrashLoopBackOff".into()));
    assert_eq!(log.restart_count, 2);
    let lines: Vec<String> = log.lines.try_collect().await.unwrap();
    assert_eq!(lines, ["one\n", "two\n"]);
    let query = query.unwrap();
    for parameter in ["container=postgres", "tailLines=500", "limitBytes=262144"] {
        assert!(query.contains(parameter), "{query}");
    }
    assert!(!query.contains("follow=true"), "{query}");
}

#[tokio::test]
async fn a_sidecar_that_never_ran_has_an_empty_log() {
    let waiting = json!({"waiting": {"reason": "PodInitializing"}});
    let (log, _) = read("postgres", waiting, (400, "waiting to start")).await;
    let lines: Vec<String> = log.unwrap().lines.try_collect().await.unwrap();
    assert!(lines.is_empty(), "{lines:?}");
}

#[tokio::test]
async fn a_container_that_is_no_sidecar_of_the_pod_is_not_found() {
    let (log, query) = read("agent", json!({"running": {}}), (200, "")).await;
    assert!(matches!(log, Err(ProviderError::NotFound(_))));
    assert_eq!(query, None, "no log is read");
}
