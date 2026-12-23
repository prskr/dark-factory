//! Start failures of sidecars, one test per spec scenario. The pod statuses and kubelet events
//! are written by hand: nothing was recorded on a cluster (spike 1.1 is open).

use std::time::Duration;

use futures::channel::mpsc;
use serde_json::{Value, json};
use tokio::time::{Instant, sleep};
use uuid::Uuid;

use super::*;

/// A `Pending` pod of run 1 with the sidecars `names` (each with image `img/<name>` unless
/// given) and `statuses` of its init containers. The agent container waits for them.
fn sidecar_pod(run_id: RunId, sidecars: &[(&str, &str)], statuses: Value) -> Pod {
    let containers: Vec<Value> = sidecars
        .iter()
        .map(|(name, image)| json!({"name": name, "image": image, "restartPolicy": "Always"}))
        .collect();
    serde_json::from_value(json!({
        "metadata": {
            "name": "run-df-1-1", "namespace": "sandboxes", "uid": "uid-1",
            "labels": {"dark-factory.io/run-id": run_id.to_string()},
        },
        "spec": {"containers": [{"name": "agent"}], "initContainers": containers},
        "status": {
            "phase": "Pending",
            "initContainerStatuses": statuses,
            "containerStatuses": [{
                "name": "agent", "image": "agent", "imageID": "", "ready": false,
                "restartCount": 0, "state": {"waiting": {"reason": "PodInitializing"}},
            }],
        },
    }))
    .unwrap()
}

fn status(name: &str, restarts: u32, state: Value, last_state: Value) -> Value {
    json!({
        "name": name, "image": "i", "imageID": "", "ready": false,
        "restartCount": restarts, "state": state, "lastState": last_state,
    })
}

fn waiting(name: &str, reason: &str, message: &str) -> Value {
    status(
        name,
        0,
        json!({"waiting": {"reason": reason, "message": message}}),
        json!({}),
    )
}

/// `name` terminated once with `exit_code` and waits for its restart.
fn terminated(name: &str, exit_code: i32) -> Value {
    status(
        name,
        1,
        json!({"waiting": {"reason": "CrashLoopBackOff"}}),
        json!({"terminated": {"reason": "Error", "exitCode": exit_code}}),
    )
}

fn kube_event(reason: &str, message: &str, container: &str) -> Event {
    serde_json::from_value(json!({
        "metadata": {},
        "reason": reason,
        "message": message,
        "involvedObject": {
            "kind": "Pod", "name": "run-df-1-1", "uid": "uid-1",
            "fieldPath": format!("spec.initContainers{{{container}}}"),
        },
    }))
    .unwrap()
}

fn probe_event(container: &str) -> Event {
    let message = format!("Container {container} failed startup probe, will be restarted");
    kube_event("Killing", &message, container)
}

fn gone(run_id: RunId, reason: &str) -> SandboxEvent {
    SandboxEvent::Gone {
        run_id,
        reason: reason.to_string(),
    }
}

/// `forward_events` over channels that stay open, so its timers can fire.
struct Loop {
    pods: mpsc::UnboundedSender<Result<watcher::Event<Pod>, watcher::Error>>,
    events: mpsc::UnboundedSender<Result<Event, watcher::Error>>,
    /// Every emitted event with the time since the start.
    emitted: tokio::sync::mpsc::UnboundedReceiver<(Duration, SandboxEvent)>,
}

impl Loop {
    /// Starts the loop with `stored` in the pod store.
    fn start(stored: Pod) -> Self {
        let (pods, pod_stream) = mpsc::unbounded();
        let (events, event_stream) = mpsc::unbounded();
        let (tx, emitted) = tokio::sync::mpsc::unbounded_channel();
        let (store, mut writer) = reflector::store();
        writer.apply_watcher_event(&watcher::Event::Apply(stored));
        let started = Instant::now();
        tokio::spawn(async move {
            let _keep = writer;
            forward_events(pod_stream, event_stream, &store, "sandboxes", |event| {
                tx.send((started.elapsed(), event)).ok();
            })
            .await;
        });
        Self {
            pods,
            events,
            emitted,
        }
    }

    fn apply(&self, pod: &Pod) {
        let event = watcher::Event::Apply(pod.clone());
        self.pods.unbounded_send(Ok(event)).unwrap();
    }

    fn event(&self, event: Event) {
        self.events.unbounded_send(Ok(event)).unwrap();
    }

    /// Everything emitted within the next minute.
    async fn collect(&mut self) -> Vec<(Duration, SandboxEvent)> {
        sleep(Duration::from_secs(60)).await;
        std::iter::from_fn(|| self.emitted.try_recv().ok()).collect()
    }
}

#[test]
fn a_sidecar_that_cannot_be_created_is_gone() {
    let run_id = RunId::from_uuid(Uuid::from_u128(1));
    for reason in ["CreateContainerConfigError", "CreateContainerError"] {
        let pod = sidecar_pod(
            run_id,
            &[("postgres", "img/pg")],
            json!([waiting("postgres", reason, "secret not found")]),
        );
        let expected = format!("sidecar postgres failed to start: {reason}: secret not found");
        assert_eq!(map_pod_event(&pod), Some(gone(run_id, &expected)));
    }
}

#[test]
fn a_sidecar_image_that_cannot_be_pulled_is_gone_and_named() {
    let run_id = RunId::from_uuid(Uuid::from_u128(1));
    for reason in ["ErrImagePull", "ImagePullBackOff", "InvalidImageName"] {
        let pod = sidecar_pod(
            run_id,
            &[("postgres", "img/pg")],
            json!([waiting("postgres", reason, "no such image")]),
        );
        let expected = "sidecar postgres: image pull failed: img/pg";
        assert_eq!(
            map_pod_event(&pod),
            Some(gone(run_id, expected)),
            "{reason}"
        );
    }
}

#[test]
fn a_sidecar_restart_while_the_agent_runs_is_not_gone() {
    let run_id = RunId::from_uuid(Uuid::from_u128(1));
    let mut pod = sidecar_pod(
        run_id,
        &[("playwright", "img/pw")],
        json!([terminated("playwright", 1)]),
    );
    let pod_status = pod.status.as_mut().unwrap();
    pod_status.phase = Some("Running".to_string());
    pod_status.pod_ip = None;
    pod_status.container_statuses = serde_json::from_value(json!([status(
        "agent",
        0,
        json!({"running": {}}),
        json!({})
    )]))
    .unwrap();
    assert_eq!(map_pod_event(&pod), None);
    assert_eq!(
        map_probe_event(&probe_event("playwright"), Some(&pod)),
        None
    );
}

#[tokio::test(start_paused = true)]
async fn the_probe_event_ends_the_run_at_once() {
    let run_id = RunId::from_uuid(Uuid::from_u128(1));
    let sidecars = [("playwright", "img/pw")];
    let running = json!([status("playwright", 0, json!({"running": {}}), json!({}))]);
    let mut events = Loop::start(sidecar_pod(run_id, &sidecars, running));
    events.event(probe_event("playwright"));
    sleep(Duration::from_secs(30)).await;
    events.apply(&sidecar_pod(
        run_id,
        &sidecars,
        json!([terminated("playwright", 137)]),
    ));
    let expected = gone(
        run_id,
        "sidecar playwright failed to start: start probe failed",
    );
    assert_eq!(events.collect().await, [(Duration::ZERO, expected)]);
}

#[tokio::test(start_paused = true)]
async fn a_termination_that_arrives_first_waits_for_the_probe_event() {
    let run_id = RunId::from_uuid(Uuid::from_u128(1));
    let pod = sidecar_pod(
        run_id,
        &[("playwright", "img/pw")],
        json!([terminated("playwright", 137)]),
    );
    let mut events = Loop::start(pod.clone());
    events.apply(&pod);
    sleep(Duration::from_secs(2)).await;
    events.event(probe_event("playwright"));
    let expected = gone(
        run_id,
        "sidecar playwright failed to start: start probe failed",
    );
    assert_eq!(events.collect().await, [(Duration::from_secs(2), expected)]);
}

#[tokio::test(start_paused = true)]
async fn without_a_probe_event_the_termination_is_reported_after_five_seconds() {
    let run_id = RunId::from_uuid(Uuid::from_u128(1));
    for exit_code in [137, 143] {
        let pod = sidecar_pod(
            run_id,
            &[("playwright", "img/pw")],
            json!([terminated("playwright", exit_code)]),
        );
        let mut events = Loop::start(pod.clone());
        events.apply(&pod);
        sleep(Duration::from_secs(3)).await;
        // A later status update does not restart the wait.
        events.apply(&pod);
        let reason = format!("sidecar playwright failed to start: Error (exit code {exit_code})");
        assert_eq!(
            events.collect().await,
            [(Duration::from_secs(5), gone(run_id, &reason))]
        );
    }
}

#[test]
fn any_other_termination_is_reported_at_once() {
    let run_id = RunId::from_uuid(Uuid::from_u128(1));
    let pod = sidecar_pod(
        run_id,
        &[("postgres", "img/pg")],
        json!([terminated("postgres", 1)]),
    );
    let expected = "sidecar postgres failed to start: Error (exit code 1)";
    assert_eq!(map_pod_event(&pod), Some(gone(run_id, expected)));
}

#[tokio::test(start_paused = true)]
async fn a_pull_failure_event_names_the_sidecar_before_the_pod_status_does() {
    let run_id = RunId::from_uuid(Uuid::from_u128(1));
    let sidecars = [("postgres", "img/pg")];
    let mut events = Loop::start(sidecar_pod(run_id, &sidecars, json!([])));
    events.event(kube_event(
        "Failed",
        "Failed to pull image \"img/pg\": not found",
        "postgres",
    ));
    sleep(Duration::from_secs(1)).await;
    let waits = json!([waiting("postgres", "ImagePullBackOff", "back-off")]);
    events.apply(&sidecar_pod(run_id, &sidecars, waits));
    let expected = gone(run_id, "sidecar postgres: image pull failed: img/pg");
    assert_eq!(events.collect().await, [(Duration::ZERO, expected)]);
}

#[test]
fn the_field_path_tells_two_sidecars_with_the_same_image_apart() {
    let run_id = RunId::from_uuid(Uuid::from_u128(1));
    let pod = sidecar_pod(run_id, &[("pg-a", "img/pg"), ("pg-b", "img/pg")], json!([]));
    let event = kube_event("Failed", "Failed to pull image \"img/pg\": no", "pg-b");
    let expected = "sidecar pg-b: image pull failed: img/pg";
    assert_eq!(
        map_image_pull_event(&event, Some(&pod)),
        Some(gone(run_id, expected))
    );
}
