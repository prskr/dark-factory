//! Tests of the build pod outcomes: success with digest, builder failure, missing digest,
//! deadline, a deleted pod, a missing push Secret.

use df_core::{BuildPodOutcome, ImageBuildId};
use k8s_openapi::api::core::v1::{
    ContainerState, ContainerStateRunning, ContainerStateTerminated, ContainerStateWaiting,
    ContainerStatus, Event, ObjectReference, PodStatus,
};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::{ObjectMeta, Time};

use super::*;

const DIGEST: &str = "sha256:9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";

fn terminated_state(code: i32, message: &str, reason: &str) -> ContainerState {
    ContainerState {
        terminated: Some(ContainerStateTerminated {
            exit_code: code,
            message: Some(message.into()),
            reason: Some(reason.into()),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn status(name: &str, state: impl Into<Option<ContainerState>>) -> ContainerStatus {
    ContainerStatus {
        name: name.into(),
        state: state.into(),
        ..Default::default()
    }
}

fn pod(init: Vec<ContainerStatus>, containers: Vec<ContainerStatus>) -> Pod {
    Pod {
        status: Some(PodStatus {
            init_container_statuses: Some(init),
            container_statuses: Some(containers),
            ..Default::default()
        }),
        ..Default::default()
    }
}

#[test]
fn a_pusher_with_exit_code_0_and_a_digest_succeeds() {
    let message = format!("registry.example.org/df/df:ab12-5@{DIGEST}\n");
    let pod = pod(
        vec![status("builder", terminated_state(0, "", "Completed"))],
        vec![status("pusher", terminated_state(0, &message, "Completed"))],
    );

    assert_eq!(
        pod_outcome(&pod),
        Some(BuildPodOutcome::Succeeded {
            digest: DIGEST.into()
        })
    );
}

#[test]
fn a_failed_builder_fails_the_build_and_names_the_exit_code() {
    let pod = pod(
        vec![status("builder", terminated_state(1, "", "Error"))],
        vec![status("pusher", None)],
    );

    assert_eq!(
        pod_outcome(&pod),
        Some(BuildPodOutcome::Failed {
            reason: "The builder failed with exit code 1.".into()
        })
    );
}

#[test]
fn a_killed_builder_names_the_reason() {
    let pod = pod(
        vec![status("builder", terminated_state(137, "", "OOMKilled"))],
        vec![],
    );

    assert_eq!(
        pod_outcome(&pod),
        Some(BuildPodOutcome::Failed {
            reason: "The builder failed with exit code 137 (OOMKilled).".into()
        })
    );
}

#[test]
fn a_pusher_without_a_valid_digest_fails_the_build() {
    for message in ["", "registry.example.org/df/df:ab12-5", "x@sha256:abc"] {
        let pod = pod(
            vec![status("builder", terminated_state(0, "", "Completed"))],
            vec![status("pusher", terminated_state(0, message, "Completed"))],
        );

        assert_eq!(
            pod_outcome(&pod),
            Some(BuildPodOutcome::Failed {
                reason: "The pusher reported no valid digest.".into()
            }),
            "{message:?}"
        );
    }
}

#[test]
fn a_failed_pusher_fails_the_build() {
    let pod = pod(
        vec![status("builder", terminated_state(0, "", "Completed"))],
        vec![status("pusher", terminated_state(1, "", "Error"))],
    );

    assert_eq!(
        pod_outcome(&pod),
        Some(BuildPodOutcome::Failed {
            reason: "The pusher failed with exit code 1.".into()
        })
    );
}

#[test]
fn the_deadline_fails_the_build_with_its_reason() {
    let mut pod = pod(vec![], vec![]);
    pod.status.as_mut().unwrap().reason = Some("DeadlineExceeded".into());

    assert_eq!(
        pod_outcome(&pod),
        Some(BuildPodOutcome::Failed {
            reason: "deadline exceeded".into()
        })
    );
}

#[test]
fn a_deleted_pod_fails_the_build() {
    let mut pod = pod(vec![], vec![]);
    pod.metadata.deletion_timestamp = Some(Time(k8s_openapi::jiff::Timestamp::UNIX_EPOCH));

    assert!(matches!(
        pod_outcome(&pod),
        Some(BuildPodOutcome::Failed { .. })
    ));
}

#[test]
fn a_running_build_has_no_outcome() {
    let running = Some(ContainerState {
        running: Some(ContainerStateRunning::default()),
        ..Default::default()
    });
    let pod = pod(
        vec![status("builder", running)],
        vec![status("pusher", None)],
    );

    assert_eq!(pod_outcome(&pod), None);
}

#[test]
fn an_image_that_cannot_be_pulled_fails_the_build() {
    let waiting = Some(ContainerState {
        waiting: Some(ContainerStateWaiting {
            reason: Some("ImagePullBackOff".into()),
            message: Some("Back-off pulling image \"builder:1\"".into()),
        }),
        ..Default::default()
    });
    let pod = pod(vec![status("builder", waiting)], vec![]);

    assert_eq!(
        pod_outcome(&pod),
        Some(BuildPodOutcome::Failed {
            reason: "ImagePullBackOff: Back-off pulling image \"builder:1\"".into()
        })
    );
}

fn event(reason: &str, message: &str) -> Event {
    Event {
        reason: Some(reason.into()),
        message: Some(message.into()),
        involved_object: ObjectReference {
            kind: Some("Pod".into()),
            ..Default::default()
        },
        ..Default::default()
    }
}

#[test]
fn a_failed_mount_of_the_push_secret_names_the_secret_and_the_event_message() {
    let event = event(
        "FailedMount",
        "MountVolume.SetUp failed for volume \"push-secret\" : secret \"df-push\" not found",
    );

    let reason = failed_mount_reason(&event, "df-push").unwrap();

    assert!(
        reason.starts_with("The push Secret df-push cannot be mounted: "),
        "{reason}"
    );
    assert!(reason.contains("secret \"df-push\" not found"));
}

#[test]
fn a_pod_that_is_being_deleted_no_longer_counts_as_the_pod_of_its_build() {
    let id = ImageBuildId::new();
    let labelled = |deleting: bool| Pod {
        metadata: ObjectMeta {
            labels: Some([(crate::build_pod::BUILD_ID_LABEL.to_owned(), id.to_string())].into()),
            deletion_timestamp: deleting.then_some(Time(k8s_openapi::jiff::Timestamp::UNIX_EPOCH)),
            ..Default::default()
        },
        ..Default::default()
    };

    assert_eq!(live_build_ids(&[labelled(false)]), [id]);
    assert!(live_build_ids(&[labelled(true)]).is_empty());
}

#[test]
fn other_events_and_other_volumes_are_ignored() {
    assert_eq!(
        failed_mount_reason(&event("Pulled", "pulled"), "df-push"),
        None
    );
    let other = event(
        "FailedMount",
        "MountVolume.SetUp failed for volume \"context\" : configmap \"build-df-1\" not found",
    );
    assert_eq!(failed_mount_reason(&other, "df-push"), None);
}
